//! The REAL pgrd resident-daemon ratchet (HM-59 T3, ADR-0022): locates a
//! resident `pgrd` daemon via the `HBR_PGRD` env var (the Unix socket path)
//! and runs the handshake + cold link + warm relink against the real daemon
//! — the cross-host conformance lane for the independent codec (the daemon
//! is Linux-runnable: the CI job builds `pgrd` from the pinned commit, the
//! `linux-real-pgr` workflow's daemon lane runs this file). The tests skip
//! explicitly when no daemon is reachable — the Linux gate never requires
//! a real `pgrd` unconditionally.
//!
//! Recorded-truth stamps (the target the real capture must match): peregrine
//! commit `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, banner
//! `pgr (Peregrine) 0.22.0`, `PROTO_VERSION = 83`, binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`.

#![cfg(feature = "real-pgrd")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{RealDriver, ToolDriver};
use hbr_link::{
    BlobSource, Linker, PGRD_PROTO_VERSION, PeregrineLinker, PeregrinePin, PgrdClient,
    PgrdLinkRequest, SocketTransport, VecBlobSource, content_hash,
};

/// Locates the resident `pgrd` Unix socket via `HBR_PGRD` (the socket path).
fn locate_pgrd() -> Option<PathBuf> {
    std::env::var_os("HBR_PGRD")
        .map(PathBuf::from)
        .filter(|path| path.exists())
}

/// Locates the real one-shot `pgr` via `HBR_PGR` (the byte-identity
/// oracle's binary).
fn locate_pgr() -> Option<PathBuf> {
    let pgr = PathBuf::from(std::env::var_os("HBR_PGR")?);
    assert!(
        pgr.exists(),
        "HBR_PGR points at a missing binary: {}",
        pgr.display()
    );
    Some(pgr)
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

/// A scratch worktree root the link runs in (temp-scoped, per test).
fn scratch(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-real-pgrd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root creatable");
    root
}

/// Stages the link environment: a real symbol-carrying input object, the
/// libSystem stub over the repo-relative search path, the output dirs
/// (the same environment the one-shot lane stages).
fn stage_link_env(root: &Path) -> Vec<u8> {
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir creatable");
    std::fs::create_dir_all(root.join("build/bin")).expect("output dir creatable");
    std::fs::create_dir_all(root.join("lib")).expect("lib dir creatable");
    let object = hbr_fixtures::macho_object_with_symbols(b"the real-pgrd link payload")
        .expect("fixture fits");
    std::fs::write(root.join("build/obj/main.o"), &object).expect("input object writable");
    std::fs::write(
        root.join("lib/libSystem.tbd"),
        hbr_fixtures::probe_libsystem_tbd(),
    )
    .expect("libSystem stub writable");
    object
}

/// The end-to-end request both lanes link: one declared input, the
/// `-l System` reference over the repo-relative search path, the
/// executable shape (the same shape the one-shot lane drives).
fn e2e_request() -> hbr_link::LinkRequest {
    hbr_link::LinkRequest {
        output_kind: hbr_link::OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![hbr_link::LinkInput {
            token: hbr_fs::PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![hbr_link::LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: vec![hbr_link::SearchPath {
            kind: hbr_link::SearchPathKind::Library,
            token: hbr_fs::PathToken::new("lib").expect("valid token"),
        }],
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/app"),
        flags: hbr_link::LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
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
    assert_eq!(
        handshake.version, "0.22.0",
        "the real pgrd banner carries the pinned release"
    );
}

// A2: "Warm relink output is byte-identical to the one-shot link (verify
// mode; T2 via recorded frames, T3 real)." (milestones/HM-59.md)
//
// T3 real: the REAL daemon links the SAME request the one-shot lane
// links — the cold resident link's image is byte-identical to the real
// one-shot `pgr` image, the warm relink (tiles + the previous output as
// the reassembly base) reproduces the same bytes, and the client's
// hash-verified write-through lands the identical file.
#[test]
fn the_real_pgrd_warm_relink_is_byte_identical_to_the_one_shot() {
    let (Some(socket), Some(pgr)) = (locate_pgrd(), locate_pgr()) else {
        eprintln!("skip: HBR_PGRD/HBR_PGR are not set — the real-pgrd lane does not run");
        return;
    };
    let root = scratch("warm-relink");
    let object = stage_link_env(&root);
    let request = e2e_request();

    // The one-shot oracle: the REAL pgr links the request; its image is
    // the byte-identity target.
    let driver = Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>;
    let linker = PeregrineLinker::new(pgr, root.clone(), driver);
    linker
        .link(&request)
        .expect("the REAL one-shot pgr links the object end-to-end");
    let one_shot = std::fs::read(root.join("build/bin/app")).expect("the one-shot image exists");
    assert_eq!(&one_shot[0..4], &[0xCF, 0xFA, 0xED, 0xFE], "a real Mach-O");

    // The daemon path lowers the SAME request (the tbd resolution rides
    // the lowering) and the resident daemon links it cold.
    let pgrd_request =
        PgrdLinkRequest::from_link_request(&request, &root).expect("the request lowers");
    let blobs: VecBlobSource = VecBlobSource::new().insert(object);
    let pinned = pin();
    let client = PgrdClient::new(&pinned);

    // The cold resident link: the full image comes back and is written
    // through atomic rename beside the one-shot output.
    let resident_output = root.join("build/bin/app-resident");
    let mut transport = SocketTransport::connect(&socket).expect("the daemon socket opens");
    client
        .relink(
            &mut transport,
            &pgrd_request,
            &resident_output,
            &blobs,
            None,
        )
        .expect("the REAL daemon links the request cold");
    let cold = std::fs::read(&resident_output).expect("the resident image written");
    assert_eq!(
        cold, one_shot,
        "A2 (T3 real): the cold resident link is byte-identical to the one-shot"
    );

    // The warm relink: the same inputs re-referenced, the previous output
    // named, the tile stream patched onto the previous bytes.
    let cold_digest = content_hash(&cold);
    let mut warm_request = pgrd_request.clone();
    warm_request.tiles = 1;
    warm_request.prev_output = Some(cold_digest);
    let mut warm_transport = SocketTransport::connect(&socket).expect("the daemon socket opens");
    let warm_output = root.join("build/bin/app-warm");
    let outcome = client
        .relink(
            &mut warm_transport,
            &warm_request,
            &warm_output,
            &blobs,
            Some(&cold),
        )
        .expect("the REAL daemon relinks warm");
    assert_eq!(
        outcome.digest, cold_digest,
        "A2 (T3 real): the warm relink digest equals the one-shot digest"
    );
    let warm = std::fs::read(&warm_output).expect("the warm image written");
    assert_eq!(
        warm, one_shot,
        "A2 (T3 real): the warm relink output is byte-identical to the one-shot"
    );

    let _ = std::fs::remove_dir_all(&root);
}

// A3: "The client never writes a partial output: a daemon crash mid-relink
// leaves the previous output intact (fault injection)." (milestones/HM-59.md)
//
// T3 real: the REAL socket closes after `LINK` — the fault adapter drops
// the UnixStream (a genuine close, the daemon sees EOF), the client
// surfaces `HBR-0733`, and the previous output at the final path is
// intact — no partial write, no temp orphan.
#[test]
fn the_real_pgrd_crash_mid_relink_leaves_the_previous_output_intact() {
    use hbr_link::{LinkError, PgrdFrame, PgrdTag, PgrdTransport};

    /// The crash fault against a REAL socket: every frame passes through
    /// until `LINK` is written; then the `UnixStream` drops (the daemon's
    /// peer closes) and every later read is the crash fault.
    struct CrashAfterLink {
        inner: Option<SocketTransport>,
    }

    impl PgrdTransport for CrashAfterLink {
        fn write_frame(&mut self, frame: &PgrdFrame) -> Result<(), LinkError> {
            let Some(transport) = self.inner.as_mut() else {
                return Err(LinkError::PgrdDaemonCrash {
                    detail: "the real socket already closed".to_owned(),
                });
            };
            let written = transport.write_frame(frame);
            if frame.tag() == PgrdTag::Link {
                // The daemon "crashes": the socket closes for real.
                self.inner = None;
            }
            written
        }

        fn read_frame(&mut self) -> Result<PgrdFrame, LinkError> {
            match self.inner.as_mut() {
                Some(transport) => transport.read_frame(),
                None => Err(LinkError::PgrdDaemonCrash {
                    detail: "the real socket closed after LINK".to_owned(),
                }),
            }
        }
    }

    let Some(socket) = locate_pgrd() else {
        eprintln!("skip: HBR_PGRD is not set or the socket is missing");
        return;
    };
    let root = scratch("crash-mid-relink");
    let object = stage_link_env(&root);
    let request = e2e_request();
    let pgrd_request =
        PgrdLinkRequest::from_link_request(&request, &root).expect("the request lowers");
    let blobs: VecBlobSource = VecBlobSource::new().insert(object);

    // The previous output is intact across the crash.
    let output = root.join("build/bin/app");
    std::fs::write(&output, b"previous").expect("previous output writable");

    let pinned = pin();
    let client = PgrdClient::new(&pinned);
    let mut faulted = CrashAfterLink {
        inner: Some(SocketTransport::connect(&socket).expect("the daemon socket opens")),
    };
    let error = client
        .relink(&mut faulted, &pgrd_request, &output, &blobs, None)
        .expect_err("a crash mid-relink refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0733",
        "the crash rides the typed daemon-crash refusal: {error:?}"
    );

    // The previous output is intact; no partial write, no temp orphan.
    assert_eq!(
        std::fs::read(&output).expect("previous intact"),
        b"previous"
    );
    assert!(
        !root.join("build/bin/app.pgrd-tmp").exists(),
        "no temp orphan remains"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// The blob source the real test drives (the input bytes by hash) — kept
/// as the named seam the exchange serves from.
#[test]
fn the_blob_source_serves_the_input_hash() {
    let bytes = b"the blob source payload".to_vec();
    let blobs = VecBlobSource::new().insert(bytes.clone());
    assert_eq!(
        BlobSource::blob(&blobs, &content_hash(&bytes)),
        Some(bytes),
        "the exchange serves the input by its content hash"
    );
}
