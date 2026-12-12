//! HM-61 acceptance pins (`milestones/HM-61.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pins (milestones/HM-61.md):
//!
//! - **A1** "Capability probe enables caching only when the toolchain
//!   supports it and explicit modules are on; otherwise a journaled reason
//!   explains why not."
//! - **A3** "Hit and miss counts parsed from compiler remarks are
//!   journaled per file."
//!
//! The probe (`crates/hbr-compile/src/compile_cache.rs`) is the decision
//! noun the whole feature gates on; the remark parser turns the
//! `-Rcache-compile-job` stream into per-file `Event::CacheHit`/
//! `Event::CacheMiss`. The e2e tests lower the verdict / the remarks
//! through a REAL `hbr_events::Journal` and read the entries back with
//! `JournalReader` — the journal is the real seam, not a recording sink.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_compile::{
    CacheRemark, CacheRemarkKind, CompileCacheCaps, CompileCacheProbeInput, CompileCacheReason,
    CompileCacheVerdict, CompileError, cache_remark_counts, compile_cache_fallback_event,
    compile_cache_probe, default_probe, emit_cache_remarks, parse_compile_cache_remarks,
};
use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};
use hbr_fixtures::FakeDriver;

/// The path to the representative `-Rcache-compile-job` remark fixture
/// (`fixtures/llvmcas/remarks.yaml`, see its PROVENANCE.md).
fn remarks_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/llvmcas/remarks.yaml")
}

/// A scratch cache dir for the e2e journal tests (fresh per test).
fn journal_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-compile-hm61-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The journal file path `Journal::open` writes
/// (`<cache>/journals/<build_id>.ndjson`).
fn journal_path(dir: &Path, build_id: &BuildId) -> PathBuf {
    dir.join("journals")
        .join(format!("{}.ndjson", build_id.as_str()))
}

// ===========================================================================
// A1 — "Capability probe enables caching only when the toolchain supports
// it and explicit modules are on; otherwise a journaled reason explains
// why not."
// ===========================================================================

/// A1: "Capability probe enables caching only when the toolchain supports
/// it and explicit modules are on; otherwise a journaled reason explains
/// why not." — the enable half: a supported toolchain with explicit modules
/// on yields `Enable` carrying the `<cache>/llvmcas/<fp>` CAS path.
#[test]
fn a1_probe_enables_when_toolchain_supports_and_explicit_modules_on() {
    let cache = Path::new("/tmp/hm61-cache");
    let input = CompileCacheProbeInput {
        caps: CompileCacheCaps::supported(),
        explicit_modules: true,
        cache_root: cache,
        toolchain_fingerprint: "toolchain-fp-abc",
    };
    let verdict = compile_cache_probe(&input);
    assert_eq!(
        verdict,
        CompileCacheVerdict::Enable {
            cas_path: cache.join("llvmcas").join("toolchain-fp-abc"),
            toolchain_fingerprint: "toolchain-fp-abc".to_owned(),
        }
    );
}

/// A1: "Capability probe enables caching only when the toolchain supports
/// it and explicit modules are on; otherwise a journaled reason explains
/// why not." — the disable half (toolchain unsupported): the probe refuses
/// with the `ToolchainUnsupported` reason, the journaled reason's text.
#[test]
fn a1_probe_disables_with_a_reason_when_the_toolchain_is_unsupported() {
    let input = CompileCacheProbeInput {
        caps: CompileCacheCaps::unsupported(),
        explicit_modules: true,
        cache_root: Path::new("/tmp/hm61-cache"),
        toolchain_fingerprint: "fp",
    };
    assert_eq!(
        compile_cache_probe(&input),
        CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ToolchainUnsupported,
        }
    );
}

/// A1: "Capability probe enables caching only when the toolchain supports
/// it and explicit modules are on; otherwise a journaled reason explains
/// why not." — the disable half (explicit modules off): even a supported
/// toolchain refuses when the explicit module graph is off, with the
/// `ExplicitModulesOff` reason.
#[test]
fn a1_probe_disables_with_a_reason_when_explicit_modules_are_off() {
    let input = CompileCacheProbeInput {
        caps: CompileCacheCaps::supported(),
        explicit_modules: false,
        cache_root: Path::new("/tmp/hm61-cache"),
        toolchain_fingerprint: "fp",
    };
    assert_eq!(
        compile_cache_probe(&input),
        CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ExplicitModulesOff,
        }
    );
}

/// A1: "otherwise a journaled reason explains why not." — the e2e half: a
/// `Disable` verdict's reason lowers to a real `Event::Fallback` written to
/// a real `hbr_events::Journal` and read back with `JournalReader` (the
/// journal is the real seam; `backend` is `llvm-cas`, the reason is the
/// lowercase-verb, no-absolute-path string).
#[test]
fn a1_disable_verdict_lowers_to_a_journalled_fallback_event() {
    let dir = journal_dir("a1-fallback");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");
    let verdict = compile_cache_probe(&CompileCacheProbeInput {
        caps: CompileCacheCaps::unsupported(),
        explicit_modules: true,
        cache_root: Path::new("/tmp/hm61-cache"),
        toolchain_fingerprint: "fp",
    });
    let CompileCacheVerdict::Disable { reason } = verdict else {
        panic!("expected Disable, got {verdict:?}");
    };
    EventSink::emit(
        &journal,
        compile_cache_fallback_event("act-compile-app", reason),
    );
    drop(journal);
    let entries =
        JournalReader::read_all(&journal_path(&dir, &build_id)).expect("journal reads back");
    let fallbacks: Vec<&Event> = entries
        .iter()
        .map(|e| &e.event)
        .filter(|e| matches!(e, Event::Fallback { .. }))
        .collect();
    assert_eq!(fallbacks.len(), 1, "exactly one journaled fallback");
    match fallbacks[0] {
        Event::Fallback {
            action_id,
            backend,
            reason,
        } => {
            assert_eq!(action_id, "act-compile-app");
            assert_eq!(backend, "llvm-cas");
            assert_eq!(reason, CompileCacheReason::ToolchainUnsupported.as_reason());
            assert!(
                reason.chars().next().unwrap().is_lowercase(),
                "the reason starts with a lowercase verb (§8): {reason}"
            );
            assert!(!reason.contains('/'), "no absolute paths (§8): {reason}");
        }
        other => panic!("expected Fallback, got {other:?}"),
    }
}

/// A1: the default probe (no real toolchain consultation wired) is honest
/// default-off — `default_probe()` returns `CompileCacheCaps::unsupported()`
/// so the probe refuses with the toolchain-unsupported reason until a real
/// toolchain probe (the T3 `corpus` seam) overrides it. This is the
/// "simulation is gate evidence attached to a real noun" posture.
#[test]
fn a1_default_probe_is_honest_default_off() {
    let probe = default_probe();
    let caps = probe("any-toolchain-fp");
    assert_eq!(caps, CompileCacheCaps::unsupported());
    let verdict = compile_cache_probe(&CompileCacheProbeInput {
        caps,
        explicit_modules: true,
        cache_root: Path::new("/tmp/hm61-cache"),
        toolchain_fingerprint: "fp",
    });
    assert_eq!(
        verdict,
        CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ToolchainUnsupported,
        }
    );
}

// ===========================================================================
// A3 — "Hit and miss counts parsed from compiler remarks are journaled
// per file."
// ===========================================================================

/// A3: "Hit and miss counts parsed from compiler remarks are journaled per
/// file." — the parse half: the representative `-Rcache-compile-job` remark
/// fixture parses into per-file hit/miss counts (`Sources/App/App.swift`
/// carries two hits and one miss; `Sources/App/Other.swift` carries one
/// miss).
#[test]
fn a3_remarks_fixture_parses_to_per_file_hit_and_miss_counts() {
    let text = std::fs::read_to_string(remarks_fixture()).expect("fixture reads");
    let remarks = parse_compile_cache_remarks(&text).expect("remarks parse");
    let counts = cache_remark_counts(&remarks);
    assert_eq!(counts["Sources/App/App.swift"], (2, 1));
    assert_eq!(counts["Sources/App/Other.swift"], (0, 1));
}

/// A3: "Hit and miss counts parsed from compiler remarks are journaled per
/// file." — the e2e half: the parsed remarks emit through a real
/// `hbr_events::Journal` as `Event::CacheHit`/`Event::CacheMiss` (tier
/// `local`), one per file, read back with `JournalReader`. The journal is
/// the real seam; the per-file counts reconstruct from the events.
#[test]
fn a3_hit_and_miss_counts_are_journaled_per_file() {
    let text = std::fs::read_to_string(remarks_fixture()).expect("fixture reads");
    let remarks = parse_compile_cache_remarks(&text).expect("remarks parse");
    let dir = journal_dir("a3-journal");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");
    emit_cache_remarks(&journal, "act-compile-app", &remarks);
    drop(journal);
    let entries =
        JournalReader::read_all(&journal_path(&dir, &build_id)).expect("journal reads back");
    let mut hits: BTreeMap<String, u32> = BTreeMap::new();
    let mut misses: BTreeMap<String, u32> = BTreeMap::new();
    for event in entries.iter().map(|e| &e.event) {
        match event {
            Event::CacheHit { key, .. } => *hits.entry(key.clone()).or_insert(0) += 1,
            Event::CacheMiss { key, .. } => *misses.entry(key.clone()).or_insert(0) += 1,
            _ => {}
        }
    }
    assert_eq!(hits["Sources/App/App.swift"], 2);
    assert_eq!(misses["Sources/App/App.swift"], 1);
    assert_eq!(misses["Sources/App/Other.swift"], 1);
    assert!(!hits.contains_key("Sources/App/Other.swift"));
    // every journaled cache event carries the local tier (the LLVM CAS is
    // the local on-disk CAS under <cache>/llvmcas/<fp>).
    for event in entries.iter().map(|e| &e.event) {
        match event {
            Event::CacheHit { tier, .. } | Event::CacheMiss { tier, .. } => {
                assert_eq!(*tier, hbr_events::CacheTier::Local);
            }
            _ => {}
        }
    }
}

/// A3: a malformed `cache-compile-job` remark (no `File` in its `DebugLoc`)
/// fails closed as `HBR-0630` — hobereau never silently drops a per-file
/// hit/miss from the counts.
#[test]
fn a3_malformed_remark_fails_closed_as_hbr_0630() {
    let text = "--- !<Missed>\nPass:               cache-compile-job\nName:               cache-miss\n...\n";
    let err = parse_compile_cache_remarks(text).unwrap_err();
    assert!(matches!(
        err,
        CompileError::CompileCacheRemarkInvalid { .. }
    ));
    assert_eq!(err.diagnostic().code().to_string(), "HBR-0630");
}

/// A3: remarks whose `Pass` is not `cache-compile-job` are ignored — only
/// compile-cache remarks become per-file hit/miss events.
#[test]
fn a3_other_pass_remarks_are_ignored() {
    let text = "--- !<Passed>\nPass:               sil-inliner\nName:               inlined\nDebugLoc:           { File: 'Sources/App/App.swift', Line: 1, Column: 1 }\n...\n";
    let remarks = parse_compile_cache_remarks(text).expect("remarks parse");
    assert_eq!(remarks, Vec::<CacheRemark>::new());
}

/// A regression guard: the `CacheRemark` parsing round-trips a hand-built
/// stream so the parser contract is pinned independently of the fixture.
#[test]
fn a3_parse_round_trips_a_hand_built_hit_and_miss_stream() {
    let text = "--- !<Passed>\nPass: cache-compile-job\nDebugLoc: { File: 'a.swift', Line: 1, Column: 1 }\n...\n--- !<Missed>\nPass: cache-compile-job\nDebugLoc: { File: 'b.swift', Line: 2, Column: 1 }\n...\n";
    let remarks = parse_compile_cache_remarks(text).expect("remarks parse");
    assert_eq!(
        remarks,
        vec![
            CacheRemark {
                file: "a.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
            CacheRemark {
                file: "b.swift".to_owned(),
                kind: CacheRemarkKind::Miss,
            },
        ]
    );
}

// Keep the `common` helpers referenced so the shared fixture module stays
// wired (the probe is a pure decision noun, so the FakeDriver is not
// exercised by the A1/A3 pins — the T3 real-toolchain probe that rides the
// driver is the deferred `corpus` seam). The guard test touches every
// helper `common/mod.rs` exports so none read as dead code under this test
// binary.
#[test]
fn common_fixture_module_compiles_over_a_fake_driver() {
    let root = common::scratch("hm61-common");
    common::put(&root, "Sources/App/App.swift", "print(\"hi\")\n");
    let _config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let _ctx = common::exec_ctx(&root);
}
