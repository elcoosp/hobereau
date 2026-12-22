//! HM-62 slice a + slice b (A4) demo: the casproxy protocol seam over the
//! real `hbr-cas` store, plus the GC and quota the proxy applies to that
//! store (HM-62 A4: "GC and quota apply"). The demo opens a proxy over a
//! temp cache, replays the recorded fixture frames (a `SetSession`, a
//! `GetValue` miss, a `PutValue`, a `GetValue` hit, a `Save`/`Load` blob
//! round-trip), then runs the proxy's mark-sweep GC over the real store,
//! then opens a second proxy under a tight byte-budget quota and shows a
//! `Save` refused with `QuotaExceeded`. No macOS toolchain is consulted;
//! the store is the real `hbr-cas` store on Linux, and the T3 real gRPC
//! server plus the real `xcodebuild` exchange are the
//! `corpus`-feature-gated seam (ADR-0024).
//!
//! Run: `cargo run -p hbr-casproxy --example casproxy`

use std::path::{Path, PathBuf};

use hbr_casproxy::{
    CasRequest, Casproxy, KeyValueRequest, PROTO_VERSION, Quota, Request, Response,
    SetSessionRequest,
};

/// A scratch cache dir for the demo (fresh per run).
fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-casproxy-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A 64-char lowercase hex placeholder action key (the fixture's shape; the
/// real key is the Xcode action fingerprint).
const KEY: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// A domain-separated blob digest the `CASDBService` keys on.
const BLOB_DIGEST: &str =
    "cas-build-cache:blob:v1:2b3c4d5e6f7081929394959697989990a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// The placeholder blob bytes the fixture carries ("OBJECT-BYTES-V1").
const BLOB_HEX: &str = "4f424a4543542d42595445532d5631";

/// The recorded fixture frames (slice a's protocol seam): a `SetSession`,
/// a `GetValue` miss, a `PutValue`, a `GetValue` hit, a `Save`/`Load` blob
/// round-trip, and an unknown-version `GetValue` the proxy rejects.
fn recorded_scenario() -> Vec<(&'static str, Request)> {
    vec![
        (
            "SetSession",
            Request::SetSession(SetSessionRequest {
                invocation_id: "01a269c47b2d00000e18".to_owned(),
            }),
        ),
        (
            "GetValue (miss)",
            Request::GetValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: KEY.to_owned(),
                value_digest: None,
            }),
        ),
        (
            "PutValue",
            Request::PutValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: KEY.to_owned(),
                value_digest: Some(format!(
                    "cas-build-cache:object:v1:{}",
                    "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0"
                )),
            }),
        ),
        (
            "GetValue (hit)",
            Request::GetValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: KEY.to_owned(),
                value_digest: None,
            }),
        ),
        (
            "Save (blob)",
            Request::Save(CasRequest {
                version: PROTO_VERSION.to_owned(),
                digest: BLOB_DIGEST.to_owned(),
                blob_hex: Some(BLOB_HEX.to_owned()),
                references: Vec::new(),
            }),
        ),
        (
            "Load (blob hit)",
            Request::Load(CasRequest {
                version: PROTO_VERSION.to_owned(),
                digest: BLOB_DIGEST.to_owned(),
                blob_hex: None,
                references: Vec::new(),
            }),
        ),
        (
            "GetValue (unknown version)",
            Request::GetValue(KeyValueRequest {
                version: "v9".to_owned(),
                key: KEY.to_owned(),
                value_digest: None,
            }),
        ),
    ]
}

/// Prints one recorded frame's response (the slice a protocol seam).
fn print_response(label: &str, response: Result<Response, hbr_casproxy::CasproxyError>) {
    print!("- {label}: ");
    match response {
        Ok(Response::SetSession(r)) => println!("ok={}", r.ok),
        Ok(Response::GetValue(r)) => {
            println!("found={} value_digest={:?}", r.found, r.value_digest);
        }
        Ok(Response::PutValue(r)) => println!("stored={}", r.stored),
        Ok(Response::Get(r)) => println!("found={} blob_hex={:?}", r.found, r.blob_hex),
        Ok(Response::Put(r)) => println!("stored={}", r.stored),
        Err(error) => println!("REJECTED: {}", error.diagnostic().message()),
    }
}

/// HM-62 A4 — GC applies: the proxy's mark-sweep runs over the real
/// content store, keeping every blob an action-cache manifest marks and
/// sweeping the rest. Prints the sweep report and the store totals.
fn gc_demo(proxy: &Casproxy) {
    let gc = proxy.gc().expect("gc runs over the real store");
    println!(
        "- gc: removed_blobs={} removed_meta={} kept_blobs={}",
        gc.removed_blobs, gc.removed_meta, gc.kept_blobs
    );
    let stats = proxy.cas_store().stats().expect("store stats");
    println!("- store stats: blobs={} bytes={}", stats.blobs, stats.bytes);
}

/// HM-62 A4 — quota applies: a second proxy over the same store under a
/// tight byte budget refuses a `Save` that would push the store over the
/// ceiling (after reclaiming via gc), surfacing `QuotaExceeded`.
fn quota_demo(dir: &Path) {
    let budget =
        Casproxy::open_with_quota(dir, Quota::bytes(32)).expect("open proxy with a 32-byte quota");
    let over_hex = "ab".repeat(128); // 128 bytes — well over the 32-byte ceiling
    let over_save = Request::Save(CasRequest {
        version: PROTO_VERSION.to_owned(),
        digest: BLOB_DIGEST.to_owned(),
        blob_hex: Some(over_hex),
        references: Vec::new(),
    });
    print!("- Save over a 32-byte quota: ");
    match budget.handle(&over_save) {
        Ok(_) => println!("UNEXPECTEDLY stored"),
        Err(error) => println!("REFUSED: {}", error.diagnostic().message()),
    }
}

/// The daemon slice — ADR-0024 §"Decision" 3: "The proxy is a local
/// Unix-socket gRPC server, the shape Tuist and Bitrise both use." Binds
/// the real tonic server over a real Unix domain socket and drives it
/// with the real tonic client: a blob saved through the wire loads back
/// byte-identical (the real `xcodebuild` exchange itself is the T3 macOS
/// lane, C.7).
fn daemon_demo(dir: &Path) {
    let socket = dir.join("demo.sock");
    let server = hbr_casproxy::LlvmCacheServer::bind(&socket, dir).expect("bind the daemon");
    let client = hbr_casproxy::LlvmCacheClient::connect(&socket).expect("connect over the socket");
    let blob = b"daemon-demo-blob-v1".to_vec();
    let saved = client.save_blob(blob.clone()).expect("Save over the wire");
    let hbr_casproxy::cas::cas_save_response::Contents::CasId(id) =
        saved.contents.expect("Save assigns the id")
    else {
        unreachable!("the save contents are the assigned id");
    };
    let loaded = client
        .load(id.id.clone(), false)
        .expect("Load over the wire");
    let served_bytes = match loaded.contents {
        Some(hbr_casproxy::cas::cas_load_response::Contents::Data(data)) => {
            match data.blob.map(|blob| blob.contents) {
                Some(Some(hbr_casproxy::cas::cas_bytes::Contents::Data(bytes))) => Some(bytes),
                _ => None,
            }
        }
        _ => None,
    };
    println!(
        "- daemon round-trip over {}: saved {} bytes, loaded byte-identical: {}",
        socket.display(),
        blob.len(),
        served_bytes.as_deref() == Some(blob.as_slice()),
    );
    drop(client);
    drop(server);
}

fn main() {
    let dir = cache_dir();
    let proxy = Casproxy::open(&dir).expect("open proxy over real hbr-cas store");
    println!(
        "hbr-casproxy slice a + b (A4) + daemon demo — the protocol seam, GC, quota and the Unix-socket gRPC daemon over the real hbr-cas store\n"
    );
    for (label, request) in recorded_scenario() {
        print_response(label, proxy.handle(&request));
    }
    gc_demo(&proxy);
    quota_demo(&dir);
    daemon_demo(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\ndemo complete: the proxy answered every recorded frame shape, rejected the unknown version, ran GC over the real store, refused the over-quota Save with a typed diagnostic, and served the blob round-trip through the real Unix-socket gRPC daemon."
    );
}
