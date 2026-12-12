//! HM-62 slice a demo: the casproxy protocol seam over the real hbr-cas
//! store. The demo opens a proxy over a temp cache, replays the recorded
//! fixture frames (a `SetSession`, a `GetValue` miss, a `PutValue`, a
//! `GetValue` hit, a `Save`/`Load` blob round-trip), and prints the
//! responses. No macOS toolchain is consulted — the store is the real
//! `hbr-cas` store on Linux (the T3 real gRPC server + the real xcodebuild
//! exchange are the `corpus`-feature-gated seam, ADR-0024).
//!
//! Run: `cargo run -p hbr-casproxy --example casproxy`

use std::path::PathBuf;

use hbr_casproxy::{
    CasRequest, Casproxy, KeyValueRequest, PROTO_VERSION, Request, Response, SetSessionRequest,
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

fn main() {
    let dir = cache_dir();
    let proxy = Casproxy::open(&dir).expect("open proxy over real hbr-cas store");

    let scenario: &[(&str, Request)] = &[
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
    ];

    println!("hbr-casproxy slice a demo — the protocol seam over the real hbr-cas store\n");
    for (label, request) in scenario {
        print!("- {label}: ");
        match proxy.handle(request) {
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
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\ndemo complete: the proxy answered every recorded frame shape and rejected the unknown version with a typed diagnostic."
    );
}
