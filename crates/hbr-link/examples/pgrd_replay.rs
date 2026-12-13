//! HM-59 runnable demo (`examples/pgrd_replay.rs`): the independent `pgrd`
//! frame codec's warm relink + the A1 fallback ladder, exercised over the
//! T2 [`ScriptedTransport`] (fakes on Linux — no `pgrd` resident daemon in
//! the sandbox; the `real-pgrd` feature gates the T3 real-socket path).
//!
//! Run: `cargo run -p hbr-link --example pgrd_replay` (exit 0).

use std::path::PathBuf;

use hbr_link::{
    PGRD_PROTO_VERSION, PeregrinePin, PgrdClient, PgrdFiletype, PgrdFrame, PgrdIcf, PgrdImage,
    PgrdImageBody, PgrdInputEntry, PgrdLinkConfig, PgrdLinkRequest, PgrdSymbolPattern, PgrdTile,
    PgrdUndefinedPolicy, ResidentOutcome, ScriptedTransport, VecBlobSource, content_hash,
};

fn main() {
    let root = scratch_dir("pgrd_replay");
    let output = root.join("build/bin/app");
    std::fs::create_dir_all(output.parent().expect("parent")).expect("output dir");

    // The one-shot image and its digest (the byte-identity oracle, A2).
    let image: Vec<u8> = b"hello".to_vec();
    let digest = content_hash(&image);

    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);
    let blobs = VecBlobSource::new().insert(image.clone());

    // (1) A successful warm relink: the scripted daemon serves the
    // handshake, the NEED for the input's content hash, and a warm IMAGE
    // whose tiles reconstruct the one-shot image and whose image_hash is
    // the one-shot digest. The client hash-verifies and writes through
    // atomic rename — the output digest equals the one-shot digest.
    let mut daemon = ScriptedTransport::new().with_inbound(vec![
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
                final_size: u64::try_from(image.len()).unwrap_or(u64::MAX),
                tiles: vec![PgrdTile {
                    offset: 0,
                    bytes: image.clone(),
                }],
                image_hash: digest,
            },
            ..minimal_reply_tails()
        })),
    ]);
    let request = warm_request(digest);
    let outcome = client.resident_or_fallback(&mut daemon, &request, &output, &blobs, Some(&image));
    match &outcome {
        ResidentOutcome::Linked(linked) => {
            println!(
                "warm relink linked: digest {} (matches the one-shot: {})",
                hbr_link::hex(&linked.digest),
                linked.digest == digest
            );
        }
        ResidentOutcome::Fallback { reason } => {
            panic!("the warm relink should have linked: {reason}");
        }
    }
    let written = std::fs::read(&output).expect("output written");
    assert_eq!(
        content_hash(&written),
        digest,
        "byte-identity with the one-shot"
    );

    // (2) The A1 fallback ladder: a daemon announcing a foreign proto (82)
    // refuses to speak; the client returns a Fallback outcome whose reason
    // is the journaled HBR-0729 message (the session would fall back to the
    // one-shot PeregrineLinker then Ld64Linker).
    let mut foreign = ScriptedTransport::new().with_inbound(vec![PgrdFrame::HelloAck {
        proto: 82,
        version: "pgr (Peregrine) 0.21.0".to_owned(),
    }]);
    let fallback = client.resident_or_fallback(
        &mut foreign,
        &request,
        &root.join("build/bin/fallback"),
        &blobs,
        None,
    );
    match fallback {
        ResidentOutcome::Fallback { reason } => {
            println!(
                "A1 fallback: the resident daemon refused ({reason}); the session falls back to the one-shot pgr then ld64"
            );
        }
        ResidentOutcome::Linked(_) => panic!("a proto mismatch must fall back"),
    }

    let _ = std::fs::remove_dir_all(&root);
}

/// A warm-relink request over a one-input link (the demo's canned shape).
fn warm_request(prev_output: [u8; 32]) -> PgrdLinkRequest {
    PgrdLinkRequest {
        config: PgrdLinkConfig {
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
            dylibs: Vec::new(),
            ..PgrdLinkConfig::default()
        },
        force_load: Vec::new(),
        inputs: vec![PgrdInputEntry {
            name: "obj/foo.o".to_owned(),
            hash: content_hash(b"hello"),
        }],
        archives: Vec::new(),
        record: None,
        record_resolution: 0,
        prev_output: Some(prev_output),
        audit: 0,
        tiles: 1,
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

/// The image reply's report/advisory tails, all absent/empty (the
/// minimal reply a plain relink receives).
fn minimal_reply_tails() -> PgrdImage {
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

/// A scratch directory under the temp root (cleaned at the end).
fn scratch_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}
