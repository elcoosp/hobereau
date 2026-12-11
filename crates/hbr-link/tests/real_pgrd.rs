//! The REAL pgrd resident-daemon ratchet (HM-59 T3, ADR-0022): locates a
//! resident `pgrd` daemon via the `HBR_PGRD` env var (the Unix socket path)
//! and runs the handshake + warm relink against the real daemon — the
//! cross-host conformance lane for the independent codec. macOS only; the
//! socket transport compiles on Linux (the `real-pgrd` feature under
//! `--all-features`) but the tests skip when no daemon is reachable, so the
//! Linux CI gate never requires a real `pgrd`.
//!
//! Recorded-truth stamps (the target the real capture must match): peregrine
//! commit `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, banner
//! `pgr (Peregrine) 0.22.0`, `PROTO_VERSION = 83`, binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`.

#![cfg(feature = "real-pgrd")]

use std::path::PathBuf;

use hbr_link::{PGRD_PROTO_VERSION, PeregrinePin, PgrdClient, SocketTransport};

/// Locates the resident `pgrd` Unix socket via `HBR_PGRD` (the socket path).
fn locate_pgrd() -> Option<PathBuf> {
    std::env::var_os("HBR_PGRD")
        .map(PathBuf::from)
        .filter(|path| path.exists())
}

/// The pinned contract the real daemon must match.
fn pin() -> PeregrinePin {
    PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: Some(
            "9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06".to_owned(),
        ),
    }
}

/// HM-59 A1 (T3 real): the real `pgrd` daemon's `HELLO_ACK` proto matches
/// the pinned contract (`PROTO_VERSION = 83`), or the client refuses.
#[test]
fn the_real_pgrd_handshake_matches_the_pinned_proto() {
    let Some(socket) = locate_pgrd() else {
        eprintln!("skip: HBR_PGRD is not set or the socket is missing");
        return;
    };
    let mut transport = SocketTransport::connect(&socket).expect("the real pgrd socket opens");
    let handshake = PgrdClient::new(&pin())
        .consult(&mut transport)
        .expect("the real pgrd handshake completes");
    assert_eq!(
        handshake.proto, PGRD_PROTO_VERSION,
        "the real pgrd proto matches the pin"
    );
}

/// HM-59 A2/A3 (T3 real): the real `pgrd` warm relink produces a
/// byte-identical image and never writes a partial output. The full
/// `LinkConfig` v1–v83 tail a real link exercises is the deferred
/// conformance surface (ADR-0022) — this pin is `#[ignore]`d until a real
/// capture widens the contracted subset.
#[test]
#[ignore = "the real-pgrd warm relink needs the full v1-v83 LinkConfig tail (ADR-0022 follow-up)"]
fn the_real_pgrd_warm_relink_is_byte_identical_to_the_one_shot() {
    let Some(socket) = locate_pgrd() else {
        eprintln!("skip: HBR_PGRD is not set or the socket is missing");
        return;
    };
    let _transport = SocketTransport::connect(&socket).expect("the real pgrd socket opens");
    // ADR-0022 follow-up: widen the contracted LinkConfig to the full
    // v1–v83 tail a real link exercises, then drive the warm relink and
    // assert byte-identity against the one-shot link.
}
