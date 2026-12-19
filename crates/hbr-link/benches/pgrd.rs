//! HM-59 pgrd codec benchmarks (criterion, `sample_size(10)` per §10):
//! the independent frame codec's `LINK` encode/decode and the warm-relink
//! handshake+exchange over the T2 `ScriptedTransport` (the recorded-frame
//! lane; no real `pgrd` in the sandbox).

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_link::{
    PGRD_PROTO_VERSION, PeregrinePin, PgrdClient, PgrdFiletype, PgrdFrame, PgrdIcf, PgrdImage,
    PgrdImageBody, PgrdInputEntry, PgrdLinkConfig, PgrdLinkRequest, PgrdSymbolPattern, PgrdTile,
    PgrdUndefinedPolicy, ScriptedTransport, VecBlobSource, content_hash,
};

/// A canonical contracted link request (the codec workload).
fn sample_request() -> PgrdLinkRequest {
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

fn bench_pgrd(criterion: &mut Criterion) {
    let request = sample_request();
    let link_frame = PgrdFrame::Link(Box::new(request.clone()));
    let link_bytes = link_frame.encode();
    let pin = PeregrinePin {
        version: "0.22.0".to_owned(),
        proto_version: Some(PGRD_PROTO_VERSION),
        checksum: None,
    };
    let client = PgrdClient::new(&pin);

    let mut group = criterion.benchmark_group("pgrd");
    group.sample_size(10);
    group.bench_function("link_encode", |bencher| {
        bencher.iter(|| {
            let frame = PgrdFrame::Link(Box::new(request.clone()));
            black_box(frame.encode());
        });
    });
    group.bench_function("link_decode", |bencher| {
        bencher.iter(|| {
            black_box(PgrdFrame::decode(black_box(&link_bytes)).expect("decodes"));
        });
    });
    group.bench_function("warm_relink_handshake_exchange", |bencher| {
        let digest = content_hash(b"hello");
        bencher.iter(|| {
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
                        final_size: 5,
                        tiles: vec![PgrdTile {
                            offset: 0,
                            bytes: b"hello".to_vec(),
                        }],
                        image_hash: digest,
                    },
                    ..minimal_reply_tails()
                })),
            ]);
            let blobs = VecBlobSource::new().insert(b"hello".to_vec());
            let temp =
                std::env::temp_dir().join(format!("hbr-link-bench-pgrd-{}", std::process::id()));
            let _ = client.relink(&mut daemon, &request, &temp, &blobs, Some(b"hello"));
            let _ = std::fs::remove_file(&temp);
            black_box(());
        });
    });
    group.finish();
}

criterion_group!(benches, bench_pgrd);
criterion_main!(benches);
