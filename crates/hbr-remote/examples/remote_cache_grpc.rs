//! The gRPC lane demo (HM-97 slice b): the whole REAPI exchange over the
//! real tonic transport — the in-process reference server (a real tonic
//! server, the T2 stand-in for the real bazel-remote/NativeLink gRPC
//! endpoint), the live Capabilities negotiation, the compressed push and
//! the compressed fetch, journaled through the facade. Uses fakes on
//! Linux, exactly like the HTTP lane's `remote_cache_mock` example; the
//! real servers are the T3 corpus lane.

use std::sync::Arc;

use hbr_cas::{CasStore, Digest};
use hbr_events::{BuildId, Event, EventSink, Journal};
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;

/// Prints every journal event as it arrives.
struct PrintSink;

impl EventSink for PrintSink {
    fn emit(&self, event: Event) {
        match event {
            Event::CacheHit {
                ref key, ref tier, ..
            } => println!("cache hit: key={key} tier={tier}"),
            Event::CacheMiss {
                ref key, ref tier, ..
            } => println!("cache miss: key={key} tier={tier}"),
            Event::Diagnostic {
                ref code,
                ref message,
                ..
            } => println!("diagnostic: {code} {message}"),
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The reference server: a real tonic endpoint on an ephemeral port.
    let mut server = MockReapiServer::spawn().map_err(|error| error.to_string())?;
    server.advertise_digest_functions(&[DigestFunction::Blake3]);
    let backend =
        Arc::new(GrpcCasBackend::connect(server.addr(), "").map_err(|error| error.to_string())?);
    println!(
        "connected to {}; negotiated digest function: {}",
        server.addr(),
        backend.digest_function()
    );

    // Machine A holds the blob locally and pushes it (the upload rides
    // BatchUpdateBlobs with a zstd-compressed body).
    let dir_a = tempfile::tempdir()?;
    let store_a = CasStore::open(dir_a.path())?;
    let blob = b"the gRPC lane shares this artifact across machines";
    let digest = Digest::of_bytes(blob);
    store_a.put_content(blob)?;
    let sink_a = Arc::new(PrintSink);
    let mut cache_a = RemoteCache::open(&store_a, backend.clone(), sink_a)?;
    let outcome = cache_a.push(&digest).map_err(|error| error.to_string())?;
    let PushOutcome::Pushed { negotiated } = outcome else {
        return Err("the push did not cross the wire".into());
    };
    println!("pushed under the {negotiated} key");

    // Machine B (a fresh cache root) fetches through the ByteStream
    // compressed-blobs lane: verified, materialized, journaled.
    let dir_b = tempfile::tempdir()?;
    let store_b = CasStore::open(dir_b.path())?;
    let journal_dir = dir_b.path().join("journal");
    let journal = Journal::open(
        &journal_dir,
        &BuildId::parse("grpc-demo").map_err(|error| error.to_string())?,
    )?;
    let sink_b = Arc::new(PrintSink);
    let mut cache_b = RemoteCache::open(&store_b, backend, sink_b)?;
    let outcome = cache_b
        .fetch(&digest, blob.len() as u64)
        .map_err(|error| error.to_string())?;
    let FetchOutcome::RemoteHit { negotiated, size } = outcome else {
        return Err("the fetch did not materialize".into());
    };
    println!("fetched {size} bytes, negotiated {negotiated}, journaled tier=L2");
    drop(cache_b);
    drop(journal);

    // The server's journal shows the real wire verbs in order.
    println!("server journal:");
    for line in server.requests() {
        println!("  {line}");
    }
    server.refuse_connections();
    Ok(())
}
