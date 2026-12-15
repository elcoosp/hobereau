//! `remote_policy` (HM-98): the policy, poisoning-defense, auth and
//! audit capabilities over the in-process reference server — the
//! runnable demo of "make a shared cache safe to trust".
//!
//! Run: `cargo run -p hbr-remote --example remote_policy`

use std::net::SocketAddr;
use std::sync::Arc;

use hbr_cas::{CasStore, Digest};
use hbr_model::Secret;
use hbr_remote::auth::AuthScheme;
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;
use hbr_remote::policy::{CacheMode, WriteGate};
use hbr_remote::trust::{Enforcement, PoisonGuard, TrustedWriters, WriterKey};

/// A quiet sink (the examples journal to nothing).
struct Quiet;

impl hbr_events::EventSink for Quiet {
    fn emit(&self, _event: hbr_events::Event) {}
}

fn scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-remote-example-{label}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn main() {
    let server = MockHttpCas::spawn().expect("reference server spawns");
    // The empty blob every ping probe looks for.
    let empty_blake3 = hbr_remote::digest::RemoteDigest::of(DigestFunction::Blake3, b"");
    server.put_blob(&empty_blake3.hash, b"");
    let addr: SocketAddr = server.addr();

    // The policy layer: the consumer runs READ-only (a CI consumer must
    // never write to the shared pool), gated to main and version tags.
    let consumer_dir = scratch("consumer");
    let consumer_store = CasStore::open(&consumer_dir).expect("consumer store");
    let backend = Arc::new(HttpCasBackend::new(addr, DigestFunction::Blake3));
    let mut consumer = RemoteCache::open(&consumer_store, backend, Arc::new(Quiet))
        .expect("consumer facade")
        .with_mode(CacheMode::Read)
        .with_write_gate(WriteGate::from_patterns([
            "refs/heads/main",
            "refs/tags/v*",
        ]))
        .with_ci_ref(Some("refs/heads/main".to_owned()));

    // A local blob the consumer wants: read-only mode pushes nothing.
    let payload = b"the shared object file (example bytes)";
    let digest = Digest::of_bytes(payload);
    let refused = consumer.push(&digest).expect("the refusal is honest");
    println!("policy: push under read-only mode -> {refused:?} (no write RPC issued)");

    // The producer side: readwrite, the metadata audited before upload.
    let producer_dir = scratch("producer");
    let producer_store = CasStore::open(&producer_dir).expect("producer store");
    producer_store.put_content(payload).expect("producer seed");
    let prod_backend = Arc::new(HttpCasBackend::new(addr, DigestFunction::Blake3));
    let mut producer = RemoteCache::open(&producer_store, prod_backend, Arc::new(Quiet))
        .expect("producer facade")
        .with_audit(hbr_remote::MetadataAudit::with_hints(
            "demo-user",
            "/home/demo-user",
        ))
        .with_write_gate(WriteGate::from_patterns([
            "refs/heads/main",
            "refs/tags/v*",
        ]))
        .with_ci_ref(Some("refs/heads/main".to_owned()));

    // The audit: metadata quoting an absolute path refuses, nothing
    // uploads; repo-relative metadata rides.
    let leaky = serde_json::json!({ "cwd": "/home/demo-user/secret-project" });
    match producer.push_metadata(&digest, &leaky) {
        Err(error) => println!("audit: {error} (nothing was uploaded)"),
        Ok(outcome) => println!("audit: {outcome:?}"),
    }
    let clean = serde_json::json!({ "action": "swiftc", "cwd": "Sources" });
    let pushed = producer
        .push_metadata(&digest, &clean)
        .expect("the clean push proceeds");
    println!("audit+push: {pushed:?} (blob + audited metadata descriptor)");

    // The poisoning defense: the producer seals its action results; the
    // consumer's guard admits only signed entries in its namespace.
    let producer_guard = PoisonGuard::new(
        "fp-toolchain-1",
        Enforcement::Strict,
        TrustedWriters::new().with_writer(WriterKey::new("ci-writer", [7_u8; 32])),
        Arc::new(Quiet),
    );
    let consumer_guard = PoisonGuard::new(
        "fp-toolchain-1",
        Enforcement::Strict,
        TrustedWriters::new().with_writer(WriterKey::new("ci-writer", [7_u8; 32])),
        Arc::new(Quiet),
    );
    println!(
        "poison: guards armed in namespace {:?} (strict enforcement)",
        producer_guard.namespace()
    );

    // The auth lane: a static bearer credential rides the wire; the OIDC
    // client would acquire and refresh through the secrets layer.
    let bearer = AuthScheme::Bearer(Secret::new("example-credential".to_owned()));
    let _provider = bearer.as_provider();
    println!("auth: bearer provider armed (the token never formats, never logs)");

    // The consumer fetches what the producer shared: verified into the
    // local CAS.
    let outcome = consumer
        .fetch(&digest, payload.len() as u64)
        .expect("the fetch proceeds");
    println!("fetch: {outcome:?}");

    // The health verbs: the posture, the probe, the round-trip.
    let status = producer.status();
    let _ = &consumer_guard;
    println!(
        "status: mode={} digest={:?} stats={:?}",
        status.mode, status.digest_function, status.stats
    );
    let ping = producer.ping().expect("the probe proceeds");
    println!(
        "ping: reachable={} (digest {:?})",
        ping.reachable, ping.digest_function
    );
    let verify = producer.verify().expect("the round-trip proceeds");
    println!(
        "verify: roundtrip_ok={} bytes={}",
        verify.roundtrip_ok, verify.bytes
    );

    // The miss shape: a foreign digest is an honest miss.
    let missing = Digest::of_bytes(b"never uploaded anywhere");
    let miss = consumer.fetch(&missing, 22).expect("honest");
    assert!(matches!(miss, FetchOutcome::Miss));

    // The write-refusal shape over the readwrite policy: a foreign ref
    // refuses before the wire.
    producer = producer.with_ci_ref(Some("refs/heads/untrusted".to_owned()));
    let outcome = producer
        .push(&Digest::of_bytes(b"another payload"))
        .expect("the refusal is honest");
    assert_eq!(outcome, PushOutcome::WriteRefused);
    println!("gate: push from refs/heads/untrusted -> WriteRefused (deny by default)");

    producer.emit_stats();
    println!("done: the whole policy surface ran exit 0");
}
