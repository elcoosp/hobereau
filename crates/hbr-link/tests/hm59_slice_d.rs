//! HM-59 slice d (the T3 unlock, ADR-0022): the FULL v1–v83 `LinkConfig`
//! wire tail, the real IMAGE reply shape (the patch/record/audit
//! present-bytes and the v40–v64 tails), the warm-tile reassembly onto the
//! previous output, and the tbd lowering the real daemon path needs.
//!
//! The conformance hex below is authored from peregrine's wire spec —
//! `pgr-daemon/src/protocol.rs` + `pgr-daemon/src/server.rs` at the pinned
//! commit `60f1138bced2a1e8a5e8719f1513ced013d85cc5` (`PROTO_VERSION = 83`)
//! — by the independent spec encoder `scripts/pgrd_wire_spec.py`; the Rust
//! codec must reproduce it byte-for-byte (two implementations of one spec).
//! The real-daemon conformance lane is the feature-gated `real-pgrd`
//! integration test (`tests/real_pgrd.rs`).

#![cfg(test)]

use std::path::PathBuf;

use hbr_link::{
    PgrdAlias, PgrdAuditOutcome, PgrdBundleLoader, PgrdChainWordFormat, PgrdCommonsPolicy,
    PgrdCpuFamily, PgrdDylib, PgrdFiletype, PgrdFrame, PgrdIcf, PgrdImage, PgrdImageBody,
    PgrdInputEntry, PgrdLayoutSlack, PgrdLinkConfig, PgrdLinkRequest, PgrdModulePolicy,
    PgrdMultiplyDefinedPolicy, PgrdOrderEntry, PgrdPatchOutcome, PgrdReadOnlyRelocs, PgrdReference,
    PgrdSectAlign, PgrdSectionRename, PgrdSegProt, PgrdSlackAnchor, PgrdStatistics,
    PgrdSymbolPattern, PgrdTile, PgrdUmbrellaKind, PgrdUmbrellaMember, PgrdUndefinedPolicy,
    PgrdUuidSource, PgrdWeakReferenceMismatches, content_hash,
};

/// A scratch directory under the temp root for a test.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-hm59d-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The rich config: EVERY field of the v1–v83 tail set (the conformance
/// subject). The head fields carry the same values the slice-a fixtures
/// pin; the tail fields exercise every alphabet byte and every
/// count-prefixed list in peregrine's encode order. Built by the
/// head/middle/tail helpers (the split keeps each under the
/// function-size budget; the field set is identical).
fn rich_config() -> PgrdLinkConfig {
    let mut config = rich_config_head();
    rich_config_middle(&mut config);
    rich_config_tail(&mut config);
    config
}

/// The head fields (ident through the dylibs); the rest stay at their
/// defaults until the middle and tail helpers fill them.
fn rich_config_head() -> PgrdLinkConfig {
    PgrdLinkConfig {
        ident: "build/bin/app".to_owned(),
        filetype: PgrdFiletype::Dylib,
        entry_symbol: "_start".to_owned(),
        platform: 1,
        minos: 0x000D_0000,
        sdk: 0x000E_0400,
        dynamic_linker: 1,
        fixup_chains: 1,
        adhoc: 1,
        flat_namespace: 0,
        undefined_policy: PgrdUndefinedPolicy::DynamicLookup,
        rpaths: vec![
            "@executable_path/Frameworks".to_owned(),
            "@loader_path/../lib".to_owned(),
        ],
        source_version: Some(0x1122_3344_5566_7788),
        install_name: Some("@rpath/Lib.dylib".to_owned()),
        current_version: 0x0001_0203,
        compatibility_version: 0x0001_0000,
        exported_only: Some(vec![
            PgrdSymbolPattern::Exact("_start".to_owned()),
            PgrdSymbolPattern::Glob("_*".to_owned()),
        ]),
        unexported: vec![PgrdSymbolPattern::Glob("_private*".to_owned())],
        dead_strippable: 1,
        dead_strip: 1,
        load_symbols: vec![b"_extra1".to_vec(), b"_extra2".to_vec()],
        icf: PgrdIcf::All,
        layout_slack: Some(PgrdLayoutSlack {
            text_percent: 5,
            data_percent: 7,
            min_bytes: 1024,
            max_bytes: 65536,
        }),
        slack_anchor: vec![PgrdSlackAnchor {
            seg: "__TEXT".to_owned(),
            name: "__text".to_owned(),
            padded: 4096,
        }],
        dylibs: vec![
            PgrdDylib {
                install_name: "/usr/lib/libSystem.B.dylib".to_owned(),
                current_version: 0x0001_0203,
                compatibility_version: 0x0001_0000,
                exports: vec![b"_printf".to_vec(), b"_strlen".to_vec()],
                weak: 0,
                reexport: 1,
                lazy: 0,
                upward: 0,
                needed: 1,
                hidden: 0,
            },
            PgrdDylib {
                install_name: "@rpath/Weak.framework/Weak".to_owned(),
                current_version: 0,
                compatibility_version: 0,
                exports: Vec::new(),
                weak: 1,
                reexport: 0,
                lazy: 1,
                upward: 1,
                needed: 0,
                hidden: 1,
            },
        ],
        ..Default::default()
    }
}

/// The middle fields (chain word format through the header pad floor).
fn rich_config_middle(config: &mut PgrdLinkConfig) {
    config.chain_word_format = PgrdChainWordFormat::Arm64e;
    config.pagezero_vmsize = 0x1_0000_0000;
    config.init_offsets = 1;
    config.seg_prots = vec![
        PgrdSegProt {
            name: "__TEXT".to_owned(),
            maxprot: 5,
            initprot: 5,
        },
        PgrdSegProt {
            name: "__DATA".to_owned(),
            maxprot: 7,
            initprot: 3,
        },
    ];
    config.stack_size = Some(0x80_0000);
    config.image_base = Some(0x1_0000_0000);
    config.umbrella = vec![
        PgrdUmbrellaMember {
            kind: PgrdUmbrellaKind::SubUmbrella,
            name: "Sub.framework".to_owned(),
        },
        PgrdUmbrellaMember {
            kind: PgrdUmbrellaKind::SubLibrary,
            name: "Old.framework".to_owned(),
        },
    ];
    config.sub_clients = vec!["ClientA".to_owned(), "ClientB".to_owned()];
    config.dyld_envs = vec!["DYLD_PRINT_LIBRARIES=1".to_owned()];
    config.aliases = vec![PgrdAlias {
        alias: "_new".to_owned(),
        definition: "_old".to_owned(),
    }];
    config.bundle_loader = Some(PgrdBundleLoader {
        name: "build/bin/host".to_owned(),
        exports: vec!["_host_export".to_owned()],
    });
    config.dylinker = Some("/usr/lib/dyld1".to_owned());
    config.no_pie = 1;
    config.sect_aligns = vec![
        PgrdSectAlign {
            segment: "__TEXT".to_owned(),
            section: "__text".to_owned(),
            align_log2: 4,
        },
        PgrdSectAlign {
            segment: "__DATA".to_owned(),
            section: "__data".to_owned(),
            align_log2: 3,
        },
    ];
    config.header_pad = Some(4096);
}

/// The tail fields (data-in-code drop through the CPU family).
fn rich_config_tail(config: &mut PgrdLinkConfig) {
    config.data_in_code_drop = 1;
    config.function_starts_drop = 1;
    config.uuid_source = PgrdUuidSource::Random;
    config.objc_category_merging_off = 1;
    config.warn_commons = 1;
    config.no_inits = 1;
    config.dtrace = 1;
    config.module_policy = PgrdModulePolicy::SingleModule;
    config.executable = 1;
    config.warn_duplicate = 1;
    config.pie = 1;
    config.weak_reference_mismatches = PgrdWeakReferenceMismatches::NonWeak;
    config.seg1addr = Some(0x2_0000_0000);
    config.force_cpusubtype_all = 1;
    config.subsections_via_symbols = 1;
    config.interposable = 1;
    config.application_extension = 1;
    config.keep_private_externs = 1;
    config.compact_unwind_drop = 1;
    config.header_pad_max_install_names = 1;
    config.make_undefined = vec!["_undef1".to_owned(), "_undef2".to_owned()];
    config.exported_symbols_drop = 1;
    config.deduplicate_off = 1;
    config.dead_strip_dylibs = 1;
    config.objc = 1;
    config.export_dynamic = 1;
    config.branch_islands_drop = 1;
    config.init_symbol = Some("_my_init".to_owned());
    config.term_symbol = Some("_my_term".to_owned());
    config.named_uuid = Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    config.no_weak_imports = 1;
    config.allow_stack_execute = 1;
    config.no_dead_strip_inits_and_terms = 1;
    config.renames = vec![PgrdSectionRename {
        from_seg: "__TEXT".to_owned(),
        from_sect: "__old".to_owned(),
        to_seg: "__TEXT".to_owned(),
        to_sect: "__new".to_owned(),
    }];
    config.symbol_order = Some(vec![
        PgrdOrderEntry {
            object: None,
            symbol: "_first".to_owned(),
            line: 1,
        },
        PgrdOrderEntry {
            object: Some("obj/a.o".to_owned()),
            symbol: "_second".to_owned(),
            line: 42,
        },
    ]);
    config.cstring_order = Some(vec![b"alpha".to_vec(), b"beta".to_vec()]);
    config.bind_at_load = 1;
    config.keep_local_symbols = 0;
    config.strip_debug = 1;
    config.commons = PgrdCommonsPolicy::UseExtern;
    config.multiply_defined = PgrdMultiplyDefinedPolicy::Warning;
    config.fatal_warnings = 1;
    config.suppress_warnings = 1;
    config.whats_loaded = 1;
    config.warn_unused_dylibs = 1;
    config.read_only_relocs = PgrdReadOnlyRelocs::Warning;
    config.print_statistics = 1;
    config.trace_refs = 1;
    config.cpu = PgrdCpuFamily::X86_64;
}

/// A cold IMAGE reply with the v40–v64 tails (the real server shape: the
/// patch/record/audit present-bytes, the branch byte, the advisory lists,
/// the always-present references byte).
fn cold_image_full() -> PgrdImage {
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
        time_report: None,
        trace_json: None,
        verify_report: None,
        provenance: None,
        map_text: None,
        policy_warnings: vec!["unresolved _extern".to_owned()],
        multiply_warnings: Vec::new(),
        commons_warnings: vec!["common _c1".to_owned()],
        duplicate_warnings: Vec::new(),
        loaded_objects: vec!["obj/foo.o".to_owned()],
        unused_dylibs: Vec::new(),
        statistics: None,
        references: vec![PgrdReference {
            name: "_sym".to_owned(),
            from: "obj/foo.o".to_owned(),
        }],
    }
}

/// A warm IMAGE reply with the fusion tail (patch + record + audit) and
/// the full advisory tails.
fn warm_image_full() -> PgrdImage {
    PgrdImage {
        entryoff: 0x1000,
        fixup_slots: 0,
        hits: 2,
        misses: 1,
        patch: Some(PgrdPatchOutcome {
            bytes_patched: 5,
            dirty_tiles: 1,
            total_tiles: 1,
            untouched: 0,
        }),
        record: Some(b"record-bytes".to_vec()),
        audit: Some(PgrdAuditOutcome {
            identity_ok: 1,
            healed: 0,
            verify_blocking: vec!["issue one".to_owned()],
        }),
        body: PgrdImageBody::Warm {
            final_size: 5,
            tiles: vec![PgrdTile {
                offset: 0,
                bytes: b"hello".to_vec(),
            }],
            image_hash: content_hash(b"hello"),
        },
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
        statistics: Some(PgrdStatistics {
            objects: 7,
            interned: 11,
            fixup_slots: 13,
            bytes: 0x1_0000,
            wall_nanos: 987_654_321,
        }),
        references: Vec::new(),
    }
}

/// The full LINK frame the rich config rides (one input, cold).
fn rich_link_frame() -> PgrdFrame {
    PgrdFrame::Link(Box::new(PgrdLinkRequest {
        config: rich_config(),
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
    }))
}

/// The spec-authored hex for the rich LINK frame
/// (`scripts/pgrd_wire_spec.py link_rich`, the pinned-commit wire).
const RICH_LINK_HEX: &str = "ea03000003000000530000000d0000006275696c642f62696e2f61707001060000005f73746172740100000000000d0000040e000101010001020000001b0000004065786563757461626c655f706174682f4672616d65776f726b7313000000406c6f616465725f706174682f2e2e2f6c696201887766554433221101100000004072706174682f4c69622e64796c69620302010000000100010200000000060000005f737461727401020000005f2a0100000001090000005f707269766174652a010102000000070000005f657874726131070000005f657874726132020105000000070000000004000000000000000001000000000001000000060000005f5f54455854060000005f5f746578740010000000000000020000001a0000002f7573722f6c69622f6c696253797374656d2e422e64796c6962030201000000010002000000070000005f7072696e7466070000005f7374726c656e0001000001001a0000004072706174682f5765616b2e6672616d65776f726b2f5765616b0000000000000000000000000100010100010100000000010000000102000000060000005f5f544558540500000005000000060000005f5f44415441070000000300000001000080000000000001000000000100000002000000000d0000005375622e6672616d65776f726b010d0000004f6c642e6672616d65776f726b0200000007000000436c69656e744107000000436c69656e7442010000001600000044594c445f5052494e545f4c49425241524945533d3101000000040000005f6e6577040000005f6f6c64010e0000006275696c642f62696e2f686f7374010000000c0000005f686f73745f6578706f7274010e0000002f7573722f6c69622f64796c64310102000000060000005f5f54455854060000005f5f7465787404060000005f5f44415441060000005f5f64617461030100100000000000000101010101010101010101020100000000020000000101010101010102000000070000005f756e64656631070000005f756e6465663201010101010101080000005f6d795f696e697401080000005f6d795f7465726d01000102030405060708090a0b0c0d0e0f01010101000000060000005f5f54455854050000005f5f6f6c64060000005f5f54455854050000005f5f6e6577010200000000060000005f66697273740100000001070000006f626a2f612e6f070000005f7365636f6e642a000000010200000005000000616c7068610400000062657461010001020101010101010101010000000001000000090000006f626a2f666f6f2e6f2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b98240000000000000000000000000000000000000000000000";

/// The spec-authored hex for the cold IMAGE reply with the tails
/// (`scripts/pgrd_wire_spec.py image_cold_full`).
const IMAGE_COLD_FULL_HEX: &str = "960000000600000000100000000000000000000000000000010000000000000000000000050000000000000068656c6c6f00000000000100000012000000756e7265736f6c766564205f65787465726e00000000010000000a000000636f6d6d6f6e205f63310000000001000000090000006f626a2f666f6f2e6f00000000000101000000040000005f73796d090000006f626a2f666f6f2e6f";

/// The spec-authored hex for the warm IMAGE reply with the fusion tail
/// (`scripts/pgrd_wire_spec.py image_warm_full`).
const IMAGE_WARM_FULL_HEX: &str = "dc00000006000000001000000000000000000000000000000200000001000000010500000000000000010000000100000000010c0000007265636f72642d627974657301010001000000090000006973737565206f6e650105000000000000000100000000000000000000000500000068656c6c6f2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b982400000000000000000000000000000000000000000000000000000000000107000000000000000b000000000000000d000000000000000000010000000000b168de3a000000000100000000";

/// Lowercase hex of a byte slice.
fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

// A2 (the full-tail half): "Warm relink output is byte-identical to the
// one-shot link (verify mode; T2 via recorded frames, T3 real)."
// (milestones/HM-59.md)
//
// The real daemon links from the FULL config body — the v1–v83 tail a
// real link exercises — so the codec must encode it byte-for-byte
// against the spec-authored recording. The rich config sets every tail
// field; a shifted or dropped field moves every later byte.
#[test]
fn the_full_v1_v83_config_encodes_the_recorded_wire_tail() {
    let frame = rich_link_frame();
    assert_eq!(
        hex_bytes(&frame.encode()),
        RICH_LINK_HEX,
        "the full config matches the spec-authored wire bytes"
    );
    // The decode is the encode's inverse over the full tail: the rich
    // config round-trips (a dropped tail field loses its bytes).
    let decoded = PgrdFrame::decode(&frame.encode()).expect("the full frame decodes");
    assert_eq!(decoded, frame, "the full-tail frame round-trips");
}

/// The default config encodes the default tail (the head the real daemon
/// reads on every request): peregrine's `LinkConfig::default()` wire bytes
/// (the `keep_local_symbols`=1, pagezero 4 GiB, sdk 14.4 defaults).
#[test]
fn the_default_config_encodes_the_peregrine_default_tail() {
    let frame = PgrdFrame::Link(Box::new(PgrdLinkRequest {
        config: PgrdLinkConfig::default(),
        force_load: Vec::new(),
        inputs: Vec::new(),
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
    }));
    let decoded = PgrdFrame::decode(&frame.encode()).expect("the default frame decodes");
    assert_eq!(decoded, frame, "the default-tail frame round-trips");
    // The defaults peregrine's decoder validates (the same values its
    // Default impl names): the keeper defaults ride, never zeros.
    let PgrdFrame::Link(request) = decoded else {
        panic!("a LINK frame decoded");
    };
    assert_eq!(request.config.entry_symbol, "_main");
    assert_eq!(request.config.pagezero_vmsize, 0x1_0000_0000);
    assert_eq!(request.config.keep_local_symbols, 1);
    assert_eq!(request.config.uuid_source, PgrdUuidSource::Content);
    assert_eq!(request.config.cpu, PgrdCpuFamily::Arm64);
}

// A2 (the image half): "Warm relink output is byte-identical to the
// one-shot link (verify mode; T2 via recorded frames, T3 real)."
// (milestones/HM-59.md)
//
// The real daemon's IMAGE reply carries the patch/record/audit
// present-bytes and the v40–v64 tails — the self-describing subset the
// contracted codec wrote (three `u32` zero lists, a trailing-free body)
// never parsed a real reply. The codec now matches the recorded shape.
#[test]
fn the_real_image_reply_shape_encodes_the_recorded_wire() {
    let cold = PgrdFrame::Image(Box::new(cold_image_full()));
    assert_eq!(
        hex_bytes(&cold.encode()),
        IMAGE_COLD_FULL_HEX,
        "the cold IMAGE reply matches the spec-authored wire bytes"
    );
    let warm = PgrdFrame::Image(Box::new(warm_image_full()));
    assert_eq!(
        hex_bytes(&warm.encode()),
        IMAGE_WARM_FULL_HEX,
        "the warm IMAGE reply matches the spec-authored wire bytes"
    );
    // Both round-trip (the tails are the decode's too).
    let decoded_cold = PgrdFrame::decode(&cold.encode()).expect("cold decodes");
    assert_eq!(decoded_cold, cold, "the cold reply round-trips");
    let decoded_warm = PgrdFrame::decode(&warm.encode()).expect("warm decodes");
    assert_eq!(decoded_warm, warm, "the warm reply round-trips");
}

// A2: "Warm relink output is byte-identical to the one-shot link (verify
// mode; T2 via recorded frames, T3 real)." (milestones/HM-59.md)
//
// The changed-tile stream patches the PREVIOUS output (peregrine ships
// only the dirty 16 KiB tiles; an untouched relink ships nothing) — the
// reassembly base is the previous image bytes, never a zeroed buffer.
// The reassembled digest must equal the one-shot digest.
#[test]
fn warm_tiles_reassemble_onto_the_previous_output_bytes() {
    // The previous image: 32 bytes of known content (two 16-byte tiles).
    let mut previous = Vec::new();
    previous.extend_from_slice(b"AAAA_wave_one_16");
    previous.extend_from_slice(b"BBBB_wave_two_16");
    assert_eq!(previous.len(), 32);
    // The relink changes the SECOND tile only; the stream ships it alone.
    let tiles = vec![PgrdTile {
        offset: 16,
        bytes: b"CCCC_patch_16_xx".to_vec(),
    }];

    let image = PgrdImage {
        entryoff: 0,
        fixup_slots: 0,
        hits: 3,
        misses: 0,
        patch: Some(PgrdPatchOutcome {
            bytes_patched: 16,
            dirty_tiles: 1,
            total_tiles: 2,
            untouched: 0,
        }),
        record: None,
        audit: None,
        body: PgrdImageBody::Warm {
            final_size: 32,
            tiles,
            image_hash: {
                let mut expected = previous.clone();
                expected[16..32].copy_from_slice(b"CCCC_patch_16_xx");
                content_hash(&expected)
            },
        },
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
    };
    // The reassembly over the previous bytes keeps the untouched tile.
    let mut expected = previous.clone();
    expected[16..32].copy_from_slice(b"CCCC_patch_16_xx");
    let reassembled = hbr_link::reassemble_warm(&image, Some(&previous)).expect("reassembly");
    assert_eq!(
        reassembled, expected,
        "the untouched first tile rides the previous output"
    );
    assert_eq!(
        &reassembled[16..32],
        b"CCCC_patch_16_xx",
        "the changed tile patches its offset"
    );
}

/// A warm tile stream against a missing previous output refuses
/// (fail-closed): the client never reassembles an unverifiable image.
#[test]
fn a_warm_tile_stream_without_the_previous_output_refuses() {
    let image = PgrdImage {
        entryoff: 0,
        fixup_slots: 0,
        hits: 0,
        misses: 0,
        patch: None,
        record: None,
        audit: None,
        body: PgrdImageBody::Warm {
            final_size: 32,
            tiles: vec![PgrdTile {
                offset: 16,
                bytes: b"CCCC_patch_16_xx".to_vec(),
            }],
            image_hash: content_hash(b"irrelevant"),
        },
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
    };
    assert!(hbr_link::reassemble_warm(&image, None).is_err());
}

// A2 (the lowering half): "Warm relink output is byte-identical to the
// one-shot link (verify mode; T2 via recorded frames, T3 real)."
// (milestones/HM-59.md)
//
// The daemon path lowers the same request the one-shot lane links: the
// tbd reference resolves through the REAL stub the request names —
// install name, the version pair and the export surface cross the wire
// as the dylib row (the daemon resolves references from the row, never
// from a file read).
#[test]
fn the_tbd_reference_lowers_to_the_real_dylib_row() {
    let root = scratch("tbd-lowering");
    std::fs::create_dir_all(root.join("lib")).expect("lib dir");
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir");
    std::fs::write(root.join("lib/libSystem.tbd"), TBD_FIXTURE).expect("stub writable");
    std::fs::write(root.join("build/obj/main.o"), b"the object bytes").expect("input writable");
    let request = PgrdLinkRequest::from_link_request(&tbd_request(), &root)
        .expect("the tbd reference lowers");
    assert_eq!(
        request.config.dylibs.len(),
        1,
        "the tbd rides exactly one dylib row"
    );
    let dylib = &request.config.dylibs[0];
    assert_eq!(dylib.install_name, "/usr/lib/libSystem.B.dylib");
    assert_eq!(dylib.current_version, (1 << 16) | (2 << 8) | 3);
    assert_eq!(dylib.compatibility_version, 1 << 16);
    assert_eq!(
        dylib.exports,
        vec![b"_printf".to_vec(), b"_strlen".to_vec()],
        "the export surface rides verbatim"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// An unresolvable `-l` name refuses typed (the daemon path never links
/// a silently-dropped reference).
#[test]
fn an_unresolvable_library_name_refuses_typed() {
    let root = scratch("unresolved-lib");
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir");
    std::fs::write(root.join("build/obj/main.o"), b"the object bytes").expect("input writable");
    let mut request = tbd_request();
    request.libraries = vec![hbr_link::LinkLibrary::Dylib {
        name: "Missing".to_owned(),
    }];
    let error = PgrdLinkRequest::from_link_request(&request, &root)
        .expect_err("an unresolvable name refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0735",
        "the refusal is the typed pgrd_dylib_unresolved"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The tbd stub text (`hbr_fixtures::probe_libsystem_tbd`'s shape).
const TBD_FIXTURE: &str = "--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-macos ]\ninstall-name: /usr/lib/libSystem.B.dylib\ncurrent-version: 1.2.3\ncompatibility-version: 1.0.0\nexports:\n  - targets: [ arm64-macos ]\n    symbols: [ _printf, _strlen ]\n...\n";

/// The request both lanes link: one real object input and the tbd
/// reference over the repo-relative stub.
fn tbd_request() -> hbr_link::LinkRequest {
    hbr_link::LinkRequest {
        output_kind: hbr_link::OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![hbr_link::LinkInput {
            token: hbr_fs::PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![hbr_link::LinkLibrary::Tbd {
            token: hbr_fs::PathToken::new("lib/libSystem.tbd").expect("valid token"),
        }],
        search_paths: Vec::new(),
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

/// The ICF alphabet the head carries (the head enums ride the same
/// decode-refusal contract the tail alphabets pin).
#[test]
fn the_head_alphabets_round_trip_through_their_wire_bytes() {
    assert_eq!(PgrdUndefinedPolicy::Error.as_u8(), 0);
    assert_eq!(PgrdUndefinedPolicy::DynamicLookup.as_u8(), 1);
    assert_eq!(PgrdUndefinedPolicy::Warning.as_u8(), 2);
    assert_eq!(PgrdUndefinedPolicy::Suppress.as_u8(), 3);
    assert_eq!(PgrdIcf::None.as_u8(), 0);
    assert_eq!(PgrdIcf::Safe.as_u8(), 1);
    assert_eq!(PgrdIcf::All.as_u8(), 2);
    assert_eq!(PgrdSymbolPattern::Exact("a".to_owned()).kind(), 0);
    assert_eq!(PgrdSymbolPattern::Glob("b".to_owned()).kind(), 1);
    assert_eq!(PgrdFiletype::Execute.as_u8(), 0);
    assert_eq!(PgrdFiletype::Dylib.as_u8(), 1);
    assert_eq!(PgrdFiletype::Bundle.as_u8(), 2);
    assert_eq!(PgrdFiletype::Relocatable.as_u8(), 3);
}

// The compile-time import surface keeps the new alphabets in the public
// API (the tail enums are part of the contracted codec's vocabulary).
#[test]
fn the_tail_alphabets_round_trip_through_their_wire_bytes() {
    assert_eq!(PgrdChainWordFormat::Offset64.as_u8(), 0);
    assert_eq!(PgrdChainWordFormat::Arm64e.as_u8(), 1);
    assert_eq!(PgrdChainWordFormat::Format64.as_u8(), 2);
    assert_eq!(PgrdUuidSource::Content.as_u8(), 0);
    assert_eq!(PgrdUuidSource::Random.as_u8(), 1);
    assert_eq!(PgrdUuidSource::None.as_u8(), 2);
    assert_eq!(PgrdModulePolicy::MultiModule.as_u8(), 0);
    assert_eq!(PgrdModulePolicy::SingleModule.as_u8(), 1);
    assert_eq!(PgrdWeakReferenceMismatches::Error.as_u8(), 0);
    assert_eq!(PgrdWeakReferenceMismatches::Weak.as_u8(), 1);
    assert_eq!(PgrdWeakReferenceMismatches::NonWeak.as_u8(), 2);
    assert_eq!(PgrdCommonsPolicy::UseDylibs.as_u8(), 0);
    assert_eq!(PgrdCommonsPolicy::SearchDylibs.as_u8(), 1);
    assert_eq!(PgrdCommonsPolicy::UseExtern.as_u8(), 2);
    assert_eq!(PgrdCommonsPolicy::Error.as_u8(), 3);
    assert_eq!(PgrdMultiplyDefinedPolicy::Error.as_u8(), 0);
    assert_eq!(PgrdMultiplyDefinedPolicy::Warning.as_u8(), 1);
    assert_eq!(PgrdMultiplyDefinedPolicy::Suppress.as_u8(), 2);
    assert_eq!(PgrdMultiplyDefinedPolicy::DynamicLookup.as_u8(), 3);
    assert_eq!(PgrdReadOnlyRelocs::Error.as_u8(), 0);
    assert_eq!(PgrdReadOnlyRelocs::Warning.as_u8(), 1);
    assert_eq!(PgrdReadOnlyRelocs::Suppress.as_u8(), 2);
    assert_eq!(PgrdCpuFamily::Arm64.as_u8(), 0);
    assert_eq!(PgrdCpuFamily::X86_64.as_u8(), 1);
    // The wire byte is the alphabet's order; the decode refuses unknown
    // bytes (never silently defaults).
    assert_eq!(PgrdUuidSource::from_u8(2), Some(PgrdUuidSource::None));
    assert_eq!(PgrdUuidSource::from_u8(3), None);
    assert_eq!(PgrdCpuFamily::from_u8(1), Some(PgrdCpuFamily::X86_64));
    assert_eq!(PgrdCpuFamily::from_u8(2), None);
}
