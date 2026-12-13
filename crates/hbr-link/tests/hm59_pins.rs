//! HM-59 acceptance pins (`milestones/HM-59.md`): the independent `pgrd`
//! frame codec's recorded-frame conformance and the A1 version-gate
//! refusal. Slice a pins the codec conformance + A1; slices b/c add A2/A3
//! and A4.
//!
//! The recorded frames live under `fixtures/pgrd/` (stamped
//! `pgr 0.22.0` / `wire v83`); the conformance test encodes each contracted
//! frame and asserts the hex matches the recorded file, rewriting them
//! under `HBR_UPDATE_GOLDENS=1` (the established golden rule, §C.3).

#![cfg(test)]

use std::path::PathBuf;

use hbr_link::{
    PGRD_PROTO_VERSION, PeregrinePin, PgrdArchiveEntry, PgrdClient, PgrdDylib, PgrdFiletype,
    PgrdFrame, PgrdIcf, PgrdImage, PgrdImageBody, PgrdInputEntry, PgrdLinkConfig, PgrdLinkRequest,
    PgrdSymbolPattern, PgrdTag, PgrdTile, PgrdUndefinedPolicy, ResidentOutcome, ScriptedTransport,
    VecBlobSource, content_hash, peregrine_pin_drift_check,
};

/// The `fixtures/pgrd` directory off the workspace root.
fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/pgrd")
        .canonicalize()
        .expect("the fixtures/pgrd directory exists")
}

/// Encodes `frame` to lowercase hex (the recorded-frame form).
fn frame_hex(frame: &PgrdFrame) -> String {
    hex_bytes(&frame.encode())
}

/// Lowercase hex of a byte slice.
fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The canonical contracted config the recorded frames carry.
fn sample_config() -> PgrdLinkConfig {
    PgrdLinkConfig {
        ident: "build/bin/app".to_owned(),
        filetype: PgrdFiletype::Execute,
        entry_symbol: "_main".to_owned(),
        platform: 1,
        minos: 0x10000,
        sdk: 0x10000,
        dynamic_linker: 1,
        fixup_chains: 1,
        adhoc: 0,
        flat_namespace: 0,
        undefined_policy: PgrdUndefinedPolicy::Error,
        rpaths: vec!["@executable_path/Frameworks".to_owned()],
        source_version: Some(1),
        install_name: None,
        current_version: 0,
        compatibility_version: 0,
        exported_only: Some(vec![PgrdSymbolPattern::Exact("_main".to_owned())]),
        unexported: Vec::new(),
        dead_strippable: 0,
        dead_strip: 1,
        load_symbols: Vec::new(),
        icf: PgrdIcf::Safe,
        dylibs: vec![PgrdDylib {
            install_name: "@rpath/Lib.dylib".to_owned(),
            current_version: 1,
            compatibility_version: 1,
            exports: Vec::new(),
            weak: 0,
            reexport: 0,
            lazy: 0,
            upward: 0,
            needed: 1,
            hidden: 0,
        }],
        ..PgrdLinkConfig::default()
    }
}

/// The image reply's report/advisory tails, all absent/empty (the
/// minimal reply a plain relink receives; the recorded fixtures pin the
/// absent shapes).
fn empty_image_tails() -> PgrdImage {
    PgrdImage {
        entryoff: 0,
        fixup_slots: 0,
        hits: 0,
        misses: 0,
        patch: None,
        record: None,
        audit: None,
        body: PgrdImageBody::Cold { bytes: Vec::new() },
        time_report: None,
        trace_json: None,
        verify_report: None,
        provenance: None,
        map_text: None,
        policy_warnings: Vec::new(),
        multiply_warnings: Vec::new(),
        commons_warnings: Vec::new(),
        duplicate_warnings: Vec::new(),
        loaded_objects: Vec::new(),
        unused_dylibs: Vec::new(),
        statistics: None,
        references: Vec::new(),
    }
}

/// The canonical contracted request the recorded `LINK` frame carries.
fn sample_request() -> PgrdLinkRequest {
    PgrdLinkRequest {
        config: sample_config(),
        force_load: Vec::new(),
        inputs: vec![PgrdInputEntry {
            name: "obj/foo.o".to_owned(),
            hash: content_hash(b"hello"),
        }],
        archives: vec![PgrdArchiveEntry {
            name: "lib/libA.a".to_owned(),
            all_load: 1,
            hash: content_hash(b"archive"),
        }],
        record: None,
        record_resolution: 0,
        prev_output: None,
        audit: 0,
        tiles: 0,
        time: 0,
        trace: 0,
        verify: 0,
        verify_checks: None,
        why_export: Vec::new(),
        why_load: 0,
        map: 0,
        why_live: Vec::new(),
    }
}

/// The canonical contracted frames the codec must reproduce byte-for-byte
/// (the recorded frames under `fixtures/pgrd/`).
fn canonical_frames() -> Vec<(&'static str, PgrdFrame)> {
    let hello_hash = content_hash(b"hello");
    vec![
        (
            "hello",
            PgrdFrame::Hello {
                proto: PGRD_PROTO_VERSION,
            },
        ),
        (
            "hello_ack",
            PgrdFrame::HelloAck {
                proto: PGRD_PROTO_VERSION,
                version: "pgr (Peregrine) 0.22.0".to_owned(),
            },
        ),
        ("link", PgrdFrame::Link(Box::new(sample_request()))),
        ("need", PgrdFrame::Need(vec![hello_hash])),
        (
            "blob",
            PgrdFrame::Blob {
                hash: hello_hash,
                len: 5,
                bytes: b"hello".to_vec(),
            },
        ),
        ("image_cold", PgrdFrame::Image(Box::new(cold_image()))),
        ("image_warm", PgrdFrame::Image(Box::new(warm_image()))),
        ("error", PgrdFrame::Error("boom".to_owned())),
        ("shutdown", PgrdFrame::Shutdown),
        ("bye", PgrdFrame::Bye),
    ]
}

/// The canonical cold `IMAGE` frame.
fn cold_image() -> PgrdImage {
    PgrdImage {
        entryoff: 0x1000,
        fixup_slots: 0,
        hits: 1,
        misses: 0,
        patch: None,
        record: None,
        audit: None,
        body: PgrdImageBody::Cold {
            bytes: b"hello".to_vec(),
        },
        ..empty_image_tails()
    }
}

/// The canonical warm `IMAGE` frame.
fn warm_image() -> PgrdImage {
    PgrdImage {
        entryoff: 0x1000,
        fixup_slots: 0,
        hits: 2,
        misses: 1,
        patch: None,
        record: None,
        audit: None,
        body: PgrdImageBody::Warm {
            final_size: 5,
            tiles: vec![PgrdTile {
                offset: 0,
                bytes: b"hello".to_vec(),
            }],
            image_hash: content_hash(b"hello"),
        },
        ..empty_image_tails()
    }
}

/// Asserts (or rewrites) each canonical frame's hex against the recorded
/// fixture file. Under `HBR_UPDATE_GOLDENS=1` the fixtures are rewritten;
/// otherwise the encoded hex must match the recorded bytes byte-for-byte.
#[test]
fn recorded_frames_match_the_contract_codec() {
    let dir = fixtures_dir();
    let update = std::env::var_os("HBR_UPDATE_GOLDENS").is_some();
    for (name, frame) in canonical_frames() {
        let path = dir.join(format!("{name}.hex"));
        let encoded = frame_hex(&frame);
        // The decoded frame must round-trip to the same value (the codec
        // is its own inverse over the contracted surface).
        let decoded = PgrdFrame::decode(&frame.encode()).expect("decodes");
        assert_eq!(decoded, frame, "the {name} frame round-trips");
        if update {
            std::fs::write(&path, format!("{encoded}\n")).expect("fixture writable");
        } else {
            let recorded = std::fs::read_to_string(&path)
                .unwrap_or_else(|_| {
                    panic!(
                        "the {name} fixture is missing; run with HBR_UPDATE_GOLDENS=1 to record it"
                    )
                })
                .trim()
                .to_owned();
            assert_eq!(
                encoded, recorded,
                "the {name} frame matches the recorded bytes"
            );
        }
    }
}

/// The nine tags round-trip through their wire `u32` (the stable outer
/// skeleton the independent codec speaks).
#[test]
fn the_nine_tags_round_trip_through_their_wire_u32() {
    let tags = [
        PgrdTag::Hello,
        PgrdTag::HelloAck,
        PgrdTag::Link,
        PgrdTag::Need,
        PgrdTag::Blob,
        PgrdTag::Image,
        PgrdTag::Error,
        PgrdTag::Shutdown,
        PgrdTag::Bye,
    ];
    for tag in tags {
        assert_eq!(PgrdTag::from_u32(tag.as_u32()), Some(tag));
    }
    assert_eq!(PgrdTag::from_u32(99), None);
}

// A1: "The client refuses to speak when PROTO_VERSION mismatches the
// pinned peregrine tag and falls back to one-shot linking with a
// journaled reason." (milestones/HM-59.md)
//
// The refusal half: the client sends HELLO with the pinned proto, reads
// HELLO_ACK, and refuses when the daemon's proto does not match —
// `HBR-0729`, the fallback signal. The success half: a matching proto
// completes the handshake. The fallback-to-one-shot wiring (the journaled
// `Event::Fallback` reason through `LinkSession`) lands in slice c with
// the `-resident` option; this pin quotes the line verbatim and proves the
// gate the fallback rides.
#[test]
fn a1_the_client_refuses_to_speak_on_proto_mismatch() {
    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);

    // A daemon announcing a foreign proto (82, below the pinned 83).
    let mut foreign = ScriptedTransport::new().with_inbound(vec![PgrdFrame::HelloAck {
        proto: 82,
        version: "pgr (Peregrine) 0.21.0".to_owned(),
    }]);
    let refusal = client
        .consult(&mut foreign)
        .expect_err("a proto mismatch refuses");
    let diagnostic = refusal.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0729");
    assert!(
        diagnostic
            .message()
            .contains("proto mismatched the pinned contract"),
        "the refusal carries the fallback reason: {}",
        diagnostic.message()
    );
    // The client wrote HELLO with the pinned proto before refusing.
    assert_eq!(
        foreign.outbound(),
        &[PgrdFrame::Hello {
            proto: PGRD_PROTO_VERSION
        }]
    );

    // A daemon announcing the pinned proto completes the handshake.
    let mut matching = ScriptedTransport::new().with_inbound(vec![PgrdFrame::HelloAck {
        proto: PGRD_PROTO_VERSION,
        version: "pgr (Peregrine) 0.22.0".to_owned(),
    }]);
    let handshake = client.consult(&mut matching).expect("a match speaks");
    assert_eq!(handshake.proto, PGRD_PROTO_VERSION);
    assert_eq!(handshake.version, "pgr (Peregrine) 0.22.0");
}

/// A daemon that closes the connection before `HELLO_ACK` is the A3 fault
/// at the handshake: the client surfaces `HBR-0733` (the daemon crash),
/// never a partial exchange.
#[test]
fn a_crashed_daemon_before_hello_ack_is_the_daemon_crash_fault() {
    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);
    let mut crashed = ScriptedTransport::new().crash();
    let error = client.consult(&mut crashed).expect_err("a crash refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0733");
}

// A2: "Warm relink output is byte-identical to the one-shot link (verify
// mode; T2 via recorded frames, T3 real)." (milestones/HM-59.md)
//
// T2 via recorded frames: the scripted daemon serves the canonical
// handshake, the `NEED` for the input's content hash, and a warm `IMAGE`
// whose tiles reconstruct the one-shot image and whose `image_hash` is the
// one-shot digest. The client hash-verifies the reassembled image and
// writes it through atomic rename; the warm output digest equals the
// one-shot digest (byte-identity). The T3 real-pgrd half is the
// feature-gated `real-pgrd` test (not-run in this sandbox).
#[test]
fn a2_warm_relink_output_is_byte_identical_to_the_one_shot_link() {
    let root = scratch("a2-byte-identity");
    let output = root.join("build/bin/app");
    std::fs::create_dir_all(output.parent().expect("parent")).expect("output dir");

    // The one-shot image and its digest (the byte-identity oracle).
    let image_bytes = b"hello".to_vec();
    let one_shot_digest = content_hash(&image_bytes);
    let input_hash = content_hash(&image_bytes);

    // The blob source carries the input by its content hash; the previous
    // output bytes are the warm reassembly's base (the tiles patch them).
    let blobs = VecBlobSource::new().insert(image_bytes.clone());

    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);
    let mut daemon = ScriptedTransport::new().with_inbound(vec![
        PgrdFrame::HelloAck {
            proto: PGRD_PROTO_VERSION,
            version: "pgr (Peregrine) 0.22.0".to_owned(),
        },
        PgrdFrame::Need(vec![input_hash]),
        PgrdFrame::Image(Box::new(PgrdImage {
            entryoff: 0x1000,
            fixup_slots: 0,
            hits: 1,
            misses: 0,
            patch: None,
            record: None,
            audit: None,
            body: PgrdImageBody::Warm {
                final_size: 5,
                tiles: vec![PgrdTile {
                    offset: 0,
                    bytes: b"hello".to_vec(),
                }],
                image_hash: one_shot_digest,
            },
            ..empty_image_tails()
        })),
    ]);
    let request = warm_request(one_shot_digest, input_hash);
    let outcome = client
        .relink(&mut daemon, &request, &output, &blobs, Some(&image_bytes))
        .expect("warm relink");
    assert_eq!(
        outcome.digest, one_shot_digest,
        "the warm digest matches the one-shot"
    );

    // The written output's digest equals the one-shot digest (byte-identity).
    let written = std::fs::read(&output).expect("output written");
    assert_eq!(content_hash(&written), one_shot_digest);
    assert_eq!(written, b"hello");
    // The client wrote HELLO, LINK, and the BLOB for the requested hash.
    assert_eq!(
        daemon.outbound()[0],
        PgrdFrame::Hello {
            proto: PGRD_PROTO_VERSION
        }
    );
    assert!(matches!(daemon.outbound()[1], PgrdFrame::Link(_)));
    assert!(matches!(daemon.outbound()[2], PgrdFrame::Blob { .. }));
    let _ = std::fs::remove_dir_all(&root);
}

// A3: "The client never writes a partial output: a daemon crash mid-relink
// leaves the previous output intact (fault injection)." (milestones/HM-59.md)
//
// Fault injection: the scripted daemon completes the handshake, accepts
// `LINK`, then closes (offers no `NEED`/`IMAGE`). The client surfaces
// `HBR-0733`, writes nothing to the output path, and leaves the previous
// output intact — no `.pgrd-tmp` orphan remains.
#[test]
fn a3_a_daemon_crash_mid_relink_leaves_the_previous_output_intact() {
    let root = scratch("a3-no-partial");
    let output = root.join("build/bin/app");
    std::fs::create_dir_all(output.parent().expect("parent")).expect("output dir");
    // The previous output is intact across the crash.
    std::fs::write(&output, b"previous").expect("previous output");

    let blobs = VecBlobSource::new().insert(b"hello".to_vec());
    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);
    // The daemon accepts the handshake, then closes after LINK.
    let mut daemon = ScriptedTransport::new().with_inbound(vec![PgrdFrame::HelloAck {
        proto: PGRD_PROTO_VERSION,
        version: "pgr (Peregrine) 0.22.0".to_owned(),
    }]);
    let request = warm_request(content_hash(b"hello"), content_hash(b"hello"));
    let error = client
        .relink(&mut daemon, &request, &output, &blobs, None)
        .expect_err("a crash mid-relink refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0733");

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

/// A warm-relink request: `tiles` set, `prev_output` the one-shot digest,
/// one input at `input_hash`.
fn warm_request(prev_output: [u8; 32], input_hash: [u8; 32]) -> PgrdLinkRequest {
    let mut request = sample_request();
    request.tiles = 1;
    request.prev_output = Some(prev_output);
    request.inputs = vec![PgrdInputEntry {
        name: "obj/foo.o".to_owned(),
        hash: input_hash,
    }];
    request
}

/// A scratch directory under the temp root for a test (cleaned by the test).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-hm59-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

// A4: "A peregrine.lock mismatch with the installed pgr yields a doctor
// warning with a fix." (milestones/HM-59.md)
//
// The doctor peregrine check probes `pgr --version`; when the probed
// release token drifts from the `peregrine.lock` pin, the doctor surfaces
// the `HBR-0712` warning with a remediation (the fix). A matching probe or
// an unpinned repo yields no warning.
#[test]
fn a4_a_peregrine_lock_mismatch_yields_a_doctor_warning_with_a_fix() {
    let root = scratch("a4-doctor-drift");

    // A pinned repo whose pin drifts from the probed version.
    std::fs::write(root.join("peregrine.lock"), "0.22.0\nproto_version = 83\n")
        .expect("pin writable");
    let drift =
        peregrine_pin_drift_check(&root, "pgr (Peregrine) 0.21.0").expect("a mismatch drifts");
    assert_eq!(drift.code().to_string(), "HBR-0712");
    let remediation = drift.remediation();
    assert!(
        !remediation.is_empty(),
        "the drift warning carries a fix (remediation)"
    );
    assert!(
        remediation.contains("install the release pinned in peregrine.lock"),
        "the fix names the action: {remediation}"
    );

    // A matching probe yields no warning.
    assert!(peregrine_pin_drift_check(&root, "pgr (Peregrine) 0.22.0").is_none());

    // An unpinned repo yields no warning (the pin is the unpinned default).
    let unpinned = scratch("a4-doctor-unpinned");
    assert!(peregrine_pin_drift_check(&unpinned, "pgr (Peregrine) 0.21.0").is_none());

    // An unparseable probe line yields no warning (not a doctor failure).
    assert!(peregrine_pin_drift_check(&root, "ld64-64.2").is_none());

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&unpinned);
}

/// The resident-or-fallback API completes A1: a proto mismatch returns a
/// `Fallback` outcome whose `reason` is the journaled `HBR-0729` message,
/// and a successful warm relink returns a `Linked` outcome.
#[test]
fn resident_or_fallback_returns_the_journaled_reason_on_refusal() {
    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);

    // A proto mismatch → Fallback with the journaled reason (A1).
    let mut foreign = ScriptedTransport::new().with_inbound(vec![PgrdFrame::HelloAck {
        proto: 82,
        version: "pgr (Peregrine) 0.21.0".to_owned(),
    }]);
    let request = warm_request(content_hash(b"hello"), content_hash(b"hello"));
    let blobs = VecBlobSource::new().insert(b"hello".to_vec());
    let outcome = client.resident_or_fallback(
        &mut foreign,
        &request,
        std::path::Path::new("/tmp/hm59-resident-refusal-output"),
        &blobs,
        None,
    );
    match outcome {
        ResidentOutcome::Fallback { reason } => {
            assert!(
                reason.contains("proto mismatched the pinned contract"),
                "the fallback reason is the typed refusal: {reason}"
            );
        }
        ResidentOutcome::Linked(_) => panic!("a proto mismatch must fall back, not link"),
    }

    // A successful warm relink → Linked (the A2 flow).
    let root = scratch("resident-linked");
    let output = root.join("build/bin/app");
    std::fs::create_dir_all(output.parent().expect("parent")).expect("output dir");
    let image = b"hello".to_vec();
    let digest = content_hash(&image);
    let mut matching = ScriptedTransport::new().with_inbound(vec![
        PgrdFrame::HelloAck {
            proto: PGRD_PROTO_VERSION,
            version: "pgr (Peregrine) 0.22.0".to_owned(),
        },
        PgrdFrame::Need(vec![digest]),
        PgrdFrame::Image(Box::new(PgrdImage {
            entryoff: 0x1000,
            fixup_slots: 0,
            hits: 1,
            misses: 0,
            patch: None,
            record: None,
            audit: None,
            body: PgrdImageBody::Warm {
                final_size: 5,
                tiles: vec![PgrdTile {
                    offset: 0,
                    bytes: image.clone(),
                }],
                image_hash: digest,
            },
            ..empty_image_tails()
        })),
    ]);
    let blobs = VecBlobSource::new().insert(image.clone());
    let linked =
        client.resident_or_fallback(&mut matching, &request, &output, &blobs, Some(&image));
    assert!(
        matches!(linked, ResidentOutcome::Linked(ref outcome) if outcome.digest == digest),
        "a matching warm relink links"
    );
    let _ = std::fs::remove_dir_all(&root);
}
