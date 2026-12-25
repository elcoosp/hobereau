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

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_compile::{
    CacheRemark, CacheRemarkKind, CacheVerifyVerdict, CompileCacheCaps, CompileCacheFreshFn,
    CompileCacheLookupOutcome, CompileCacheOutput, CompileCacheProbeInput, CompileCacheReason,
    CompileCacheVerdict, CompileCacheVerifyPolicy, CompileError, DirCompileCacheOutput,
    cache_remark_counts, compile_cache_fallback_event, compile_cache_lookup,
    compile_cache_mismatch_event, compile_cache_probe, default_probe, emit_cache_remarks,
    parse_compile_cache_remarks, should_sample_verify, verify_cache_hit,
};
use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};
use hbr_fixtures::FakeDriver;

/// The path to the real `-Rcache-compile-job` miss recording
/// (`fixtures/llvmcas/remarks_miss.txt`, see its PROVENANCE.md): a fresh
/// compile of two files misses the LLVM CAS once per input file.
fn remarks_miss_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/llvmcas/remarks_miss.txt")
}

/// The path to the real `-Rcache-compile-job` hit recording
/// (`fixtures/llvmcas/remarks_hit.txt`, see its PROVENANCE.md): the same two
/// files recompiled replay each object from the LLVM CAS.
fn remarks_hit_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/llvmcas/remarks_hit.txt")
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
/// file." — the parse half: the real `-Rcache-compile-job` recordings parse
/// into per-file hit/miss counts. The miss run names each input file
/// (`alpha.swift`/`beta.swift`, once each); the hit run names each replayed
/// output file (`alpha.o`/`beta.o`, once each) and drops the
/// `<cached-diagnostics>` pseudo-output.
#[test]
fn a3_remarks_fixture_parses_to_per_file_hit_and_miss_counts() {
    let miss_text = std::fs::read_to_string(remarks_miss_fixture()).expect("miss fixture reads");
    let miss = parse_compile_cache_remarks(&miss_text).expect("miss remarks parse");
    let miss_counts = cache_remark_counts(&miss);
    assert_eq!(miss_counts["/__repo__/Sources/app/alpha.swift"], (0, 1));
    assert_eq!(miss_counts["/__repo__/Sources/app/beta.swift"], (0, 1));

    let hit_text = std::fs::read_to_string(remarks_hit_fixture()).expect("hit fixture reads");
    let hit = parse_compile_cache_remarks(&hit_text).expect("hit remarks parse");
    let hit_counts = cache_remark_counts(&hit);
    assert_eq!(hit_counts["alpha.o"], (1, 0));
    assert_eq!(hit_counts["beta.o"], (1, 0));
    assert!(
        !hit_counts.contains_key("<cached-diagnostics>"),
        "the cached-diagnostics pseudo-output is not a file: {hit_counts:?}"
    );
}

/// A3: "Hit and miss counts parsed from compiler remarks are journaled per
/// file." — the e2e half: the parsed remarks emit through a real
/// `hbr_events::Journal` as `Event::CacheHit`/`Event::CacheMiss` (tier
/// `local`), one per file, read back with `JournalReader`. The journal is
/// the real seam; the per-file counts reconstruct from the events.
#[test]
fn a3_hit_and_miss_counts_are_journaled_per_file() {
    let miss_text = std::fs::read_to_string(remarks_miss_fixture()).expect("miss fixture reads");
    let miss = parse_compile_cache_remarks(&miss_text).expect("miss remarks parse");
    let hit_text = std::fs::read_to_string(remarks_hit_fixture()).expect("hit fixture reads");
    let hit = parse_compile_cache_remarks(&hit_text).expect("hit remarks parse");
    let dir = journal_dir("a3-journal");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");
    emit_cache_remarks(&journal, "act-compile-app", &miss);
    emit_cache_remarks(&journal, "act-compile-app", &hit);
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
    assert_eq!(misses["/__repo__/Sources/app/alpha.swift"], 1);
    assert_eq!(misses["/__repo__/Sources/app/beta.swift"], 1);
    assert_eq!(hits["alpha.o"], 1);
    assert_eq!(hits["beta.o"], 1);
    assert!(!hits.contains_key("/__repo__/Sources/app/alpha.swift"));
    assert!(!misses.contains_key("alpha.o"));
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
    let text = "<unknown>:0: remark: cache miss for input file: key 'llvmcas://abc'\n";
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
fn a3_other_remarks_are_ignored() {
    let text = "<unknown>:0: remark: eagerly specialized function 'shared'\n<unknown>:0: warning: unused variable 'x'\n";
    let remarks = parse_compile_cache_remarks(text).expect("remarks parse");
    assert_eq!(remarks, Vec::<CacheRemark>::new());
}

/// A regression guard: the `CacheRemark` parsing round-trips a hand-built
/// stream so the parser contract is pinned independently of the fixture.
#[test]
fn a3_parse_round_trips_a_hand_built_hit_and_miss_stream() {
    let text = "<unknown>:0: remark: replay output file 'a.o': key 'llvmcas://aa'\n\
<unknown>:0: remark: cache miss for input file 'b.swift': key 'llvmcas://bb'\n\
<unknown>:0: remark: cache hit for input file 'c.swift': key 'llvmcas://cc'\n\
<unknown>:0: remark: replay output file '<cached-diagnostics>': key 'llvmcas://dd'\n";
    let remarks = parse_compile_cache_remarks(text).expect("remarks parse");
    assert_eq!(
        remarks,
        vec![
            CacheRemark {
                file: "a.o".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
            CacheRemark {
                file: "b.swift".to_owned(),
                kind: CacheRemarkKind::Miss,
            },
            CacheRemark {
                file: "c.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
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
    exec::put(&root, "Sources/App/App.swift", "print(\"hi\")\n");
    let _config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let _ctx = exec::exec_ctx(&root);
}

// ===========================================================================
// A2 — "A cache hit's outputs are byte-identical to a fresh compile
// (sampled verify)."
//
// The cache write/read is plumbed through the action via the real
// `DirCompileCacheOutput` store (filesystem I/O through `hbr-fs::write_atomic`)
// and the injectable `CompileCacheFreshFn` fresh-compile closure (the real
// `ToolDriver` on macOS, a fake here — the ADR-0023 §2 "real noun, T2
// evidence" posture). The mismatch `Event::Fallback` lowers through a REAL
// `hbr_events::Journal` and is read back with `JournalReader`.
// ===========================================================================

/// A fresh compile-cache store rooted at a scratch `<cache>/llvmcas/<fp>`
/// (the layout [`hbr_compile::cas_path`] produces). The path is distinct
/// from [`journal_dir`] so the journal's `remove_dir_all` never wipes the
/// store's outputs dir.
fn cache_output(label: &str) -> DirCompileCacheOutput {
    let cas_path = std::env::temp_dir()
        .join(format!(
            "hbr-compile-hm61-a2-store-{label}-{}",
            std::process::id()
        ))
        .join("llvmcas")
        .join("compile-test-toolchain");
    let _ = std::fs::remove_dir_all(cas_path.parent().unwrap_or(&cas_path));
    DirCompileCacheOutput::new(&cas_path).expect("the compile-cache output store opens")
}

/// A 64-char hex compile-cache key (a BLAKE3 digest hex the compiler CAS
/// would derive; hobereau passes it through opaquely).
const HEX_KEY: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// A fresh-compile closure returning `bytes` (the fake `ToolDriver` edge).
fn fresh_returning(bytes: &'static [u8]) -> CompileCacheFreshFn {
    Arc::new(move || Ok(bytes.to_vec()))
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the verified half: a hit whose cached bytes equal a
/// fresh compile is `Verified`, the cached bytes are used, and NO
/// `Event::Fallback` is journaled. The cache write/read runs through the
/// real `DirCompileCacheOutput` store; the verify runs through the real
/// `compile_cache_lookup` plumbed through the action.
#[test]
fn a2_verified_hit_uses_the_cached_bytes_and_journals_no_fallback() {
    let output = cache_output("verified");
    // Seed the store with a cached compile output (a prior compile wrote it).
    output
        .write(HEX_KEY, b"object-bytes-v1")
        .expect("the cached output is written");

    let dir = journal_dir("a2-verified");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");

    // Policy `all` — sample every hit. The fresh compile returns the SAME
    // bytes as the cached output, so the verify is `Verified`.
    let outcome = compile_cache_lookup(
        &output,
        &journal,
        &CompileCacheVerifyPolicy::all(),
        "act-compile-app",
        HEX_KEY,
        &fresh_returning(b"object-bytes-v1"),
    )
    .expect("the lookup resolves");
    drop(journal);

    assert_eq!(
        outcome,
        CompileCacheLookupOutcome::Hit {
            bytes: b"object-bytes-v1".to_vec(),
            sampled: true,
            verified: true,
        },
        "a verified hit uses the cached bytes"
    );

    // No Fallback is journaled — the cached output was byte-identical.
    let entries = JournalReader::read_all(&journal_path(&dir, &build_id)).expect("journal reads");
    let fallbacks = entries
        .iter()
        .filter(|e| matches!(e.event, Event::Fallback { .. }))
        .count();
    assert_eq!(fallbacks, 0, "no fallback is journaled for a verified hit");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the mismatch half: a hit whose cached bytes DIVERGE
/// from a fresh compile lowers to a journaled `Event::Fallback` (backend
/// `llvm-cas`, lowercase-verb reason, no absolute paths), the fresh bytes
/// overwrite the cached blob (read back through the real store), and the
/// fresh bytes are the outcome.
#[test]
fn a2_mismatch_lowers_to_a_journalled_fallback_and_overwrites_the_blob() {
    let output = cache_output("mismatch");
    output
        .write(HEX_KEY, b"stale-object-bytes")
        .expect("the cached output is written");

    let dir = journal_dir("a2-mismatch");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");

    // The fresh compile returns DIFFERENT bytes — a sampled mismatch.
    let outcome = compile_cache_lookup(
        &output,
        &journal,
        &CompileCacheVerifyPolicy::all(),
        "act-compile-app",
        HEX_KEY,
        &fresh_returning(b"fresh-object-bytes"),
    )
    .expect("the lookup resolves");
    drop(journal);

    assert_eq!(
        outcome,
        CompileCacheLookupOutcome::Hit {
            bytes: b"fresh-object-bytes".to_vec(),
            sampled: true,
            verified: false,
        },
        "a mismatch uses the fresh bytes"
    );

    // The fresh bytes overwrote the cached blob — read it back through the
    // real store.
    assert_eq!(
        output.read(HEX_KEY).expect("the store reads"),
        Some(b"fresh-object-bytes".to_vec()),
        "the mismatched blob is overwritten with the fresh bytes"
    );

    // The mismatch lowered to a journaled `Event::Fallback` — read it back.
    let entries = JournalReader::read_all(&journal_path(&dir, &build_id)).expect("journal reads");
    let fallback = entries
        .iter()
        .map(|e| &e.event)
        .find_map(|e| match e {
            Event::Fallback {
                action_id,
                backend,
                reason,
            } => Some((action_id.clone(), backend.clone(), reason.clone())),
            _ => None,
        })
        .expect("exactly one mismatch fallback is journaled");
    assert_eq!(fallback.0, "act-compile-app");
    assert_eq!(fallback.1, "llvm-cas");
    let first = fallback.2.chars().next().expect("non-empty reason");
    assert!(
        first.is_lowercase(),
        "the mismatch reason starts with a lowercase verb (§8): {}",
        fallback.2
    );
    assert!(
        !fallback.2.contains('/'),
        "no absolute paths in the mismatch reason (§8): {}",
        fallback.2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the not-sampled half: under the honest default-off
/// policy a hit is trusted without re-compiling (the FENCE: a compile-cache
/// hit short-circuits the frontend invocation), so the fresh-compile closure
/// is never called and the cached bytes are the outcome.
#[test]
fn a2_a_not_sampled_hit_short_circuits_the_fresh_compile() {
    let output = cache_output("not-sampled");
    output
        .write(HEX_KEY, b"object-bytes-v1")
        .expect("the cached output is written");

    let dir = journal_dir("a2-not-sampled");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");

    // A fresh-compile closure that would FAIL if called — the not-sampled
    // path must short-circuit before invoking it.
    let never_called: CompileCacheFreshFn = Arc::new(|| {
        Err(CompileError::CompileCacheOutputIo {
            detail: "the fresh-compile closure was called on a not-sampled hit".to_owned(),
        })
    });

    let outcome = compile_cache_lookup(
        &output,
        &journal,
        &CompileCacheVerifyPolicy::off(),
        "act-compile-app",
        HEX_KEY,
        &never_called,
    )
    .expect("the lookup resolves");
    drop(journal);

    assert_eq!(
        outcome,
        CompileCacheLookupOutcome::Hit {
            bytes: b"object-bytes-v1".to_vec(),
            sampled: false,
            verified: false,
        },
        "a not-sampled hit uses the cached bytes without re-compiling"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the miss half: when the store holds no key, the
/// fresh compile runs and its bytes are written through the real store (read
/// back), surfacing as `Miss`.
#[test]
fn a2_a_miss_writes_the_fresh_compile_output_through_the_real_store() {
    let output = cache_output("miss");
    // The store is empty — no prior compile wrote this key.
    assert_eq!(
        output.read(HEX_KEY).expect("the store reads"),
        None,
        "the store starts empty for the key"
    );

    let dir = journal_dir("a2-miss");
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");

    let outcome = compile_cache_lookup(
        &output,
        &journal,
        &CompileCacheVerifyPolicy::all(),
        "act-compile-app",
        HEX_KEY,
        &fresh_returning(b"fresh-object-bytes"),
    )
    .expect("the lookup resolves");
    drop(journal);

    assert_eq!(
        outcome,
        CompileCacheLookupOutcome::Miss {
            bytes: b"fresh-object-bytes".to_vec(),
        },
        "a miss runs the fresh compile and returns its bytes"
    );
    // The fresh bytes were written through the real store — read them back.
    assert_eq!(
        output.read(HEX_KEY).expect("the store reads"),
        Some(b"fresh-object-bytes".to_vec()),
        "the fresh compile output is cached for the next hit"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the sampling is DETERMINISTIC by key hash (no
/// wall-clock, no RNG — §C.3): `off` samples nothing, `all` samples
/// everything, and a `rate(50)` policy samples a stable subset (the same key
/// answers the same way every call, and the subset is neither empty nor
/// universal).
#[test]
fn a2_sampling_is_deterministic_by_key_hash() {
    // off → no key is ever sampled.
    for key in [
        HEX_KEY,
        "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0",
    ] {
        assert!(
            !should_sample_verify(&CompileCacheVerifyPolicy::off(), key),
            "the off policy samples no key"
        );
    }
    // all → every key is sampled.
    for key in [
        HEX_KEY,
        "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0",
    ] {
        assert!(
            should_sample_verify(&CompileCacheVerifyPolicy::all(), key),
            "the all policy samples every key"
        );
    }
    // rate(50) → deterministic per key, and a real subset (neither empty nor
    // universal) over a handful of keys.
    let policy = CompileCacheVerifyPolicy::rate(50);
    let keys = [
        "00", "11", "22", "33", "44", "55", "66", "77", "88", "99", "aa", "bb", "cc", "dd", "ee",
        "ff",
    ];
    let sampled: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| should_sample_verify(&policy, k))
        .collect();
    assert!(
        !sampled.is_empty() && sampled.len() < keys.len(),
        "rate(50) samples a real subset, got {}/{}",
        sampled.len(),
        keys.len()
    );
    // Determinism: the same key answers the same way across calls.
    for key in keys {
        let a = should_sample_verify(&policy, key);
        let b = should_sample_verify(&policy, key);
        assert_eq!(a, b, "sampling is deterministic for key {key}");
    }
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the byte-identical compare itself: [`verify_cache_hit`]
/// returns `Verified` for equal bytes and `Mismatch` for any divergence.
#[test]
fn a2_verify_cache_hit_is_byte_identical() {
    assert_eq!(
        verify_cache_hit(b"bytes", b"bytes"),
        CacheVerifyVerdict::Verified,
        "equal bytes are verified"
    );
    assert_eq!(
        verify_cache_hit(b"bytes", b"bytes-different"),
        CacheVerifyVerdict::Mismatch,
        "diverging bytes are a mismatch"
    );
    assert_eq!(
        verify_cache_hit(b"bytes", b"bytes\0"),
        CacheVerifyVerdict::Mismatch,
        "a single trailing byte diverges"
    );
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the store fails closed on a non-hex compile-cache
/// key (`HBR-0631`), so a malformed or path-traversal key can never read or
/// write an arbitrary file under the cache.
#[test]
fn a2_a_non_hex_compile_cache_key_fails_closed_hbr_0631() {
    let output = cache_output("non-hex");
    for bad in ["not-hex", "..", "..%2fetc", "a/b", ""] {
        let err = output.write(bad, b"x").unwrap_err();
        assert!(
            matches!(err, CompileError::CompileCacheOutputIo { .. }),
            "a non-hex key fails closed: {bad}"
        );
        assert_eq!(err.diagnostic().code().to_string(), "HBR-0631", "for {bad}");
    }
}

/// A2: "A cache hit's outputs are byte-identical to a fresh compile
/// (sampled verify)." — the mismatch event carries the `llvm-cas` backend and
/// a lowercase-verb, no-absolute-path reason (§8), mirroring the A1 fallback.
#[test]
fn a2_mismatch_event_carries_the_llvm_cas_backend_and_reason() {
    let event = compile_cache_mismatch_event("act-1", HEX_KEY);
    match event {
        Event::Fallback {
            action_id,
            backend,
            reason,
        } => {
            assert_eq!(action_id, "act-1");
            assert_eq!(backend, "llvm-cas");
            let first = reason.chars().next().expect("non-empty");
            assert!(first.is_lowercase(), "lowercase verb first: {reason}");
            assert!(!reason.contains('/'), "no absolute paths: {reason}");
            assert!(
                reason.contains(HEX_KEY),
                "the reason names the divergent key"
            );
        }
        other => panic!("expected Fallback, got {other:?}"),
    }
}

// ===========================================================================
// A4 — the real-toolchain tier (T3)
// ===========================================================================

/// The single-file source both checkout roots compile: a declaration only,
/// so no imports are needed and the compile job is exactly the unit the
/// compile-cache path keys.
// Corpus-gated with its only consumer (the A4 T3 pin): the featureless
// G7 1.90 check would see the constant as dead.
#[cfg(feature = "corpus")]
const A4_SOURCE: &str = "func shared() {}\n";

/// A4, quoted verbatim from `milestones/HM-61.md`:
///
/// > "Two checkout roots share cache hits for the same sources (T3)."
///
/// Real toolchain tier (`#[cfg(feature = "corpus")] #[ignore]` per
/// ARCHITECTURE A.12, never a session gate): the REAL compiler driver
/// (`swiftc`, through the REAL `hbr_exec::RealDriver`, the `ToolDriver`
/// seam) compiles the identical source twice — once from checkout root A,
/// once from checkout root B — with the flags ADR-0023 settles for the
/// compile-cache tier (`-cache-compile-job`, `-cas-path`/`<cache>/llvmcas/
/// <fp>`, `-explicit-module-build`, the `-Rcache-compile-job` remark
/// stream) over ONE shared CAS directory, each root mapped to a fixed
/// `/__repo__` anchor by the driver's `-scanner-prefix-map` (ADR-0019) so
/// the per-file cache key cannot embed the checkout path. The compiler's
/// own remarks are the oracle: run A records a MISS for the source (a fresh
/// CAS holds nothing), run B records a HIT (a replayed object) for the same
/// sources compiled from the other checkout root — the cross-root share the
/// pin demands, grounded in the non-empty CAS the run materialized. A
/// toolchain without the CAS flags fails loudly (unknown argument / no
/// remarks), which is the honest T3 signal spike S1 deferred to this seam —
/// never a skip, never a fake.
///
/// The ADR-0023 explicit-modules requirement is real: the driver runs
/// with `-explicit-module-build` and the caching frontend refuses a
/// `-cache-compile-job` without the explicit-module include tree
/// (`error_caching_no_cas_fs`), so the CAS flags ride the argv exactly as
/// the explicit-module planner emits them, and the per-file key derives
/// from the source content plus the mapped path, never the checkout root.
///
/// The real remark stream is the compiler's diagnostic form (`remark:
/// cache miss for input file '<path>'` / `remark: replay output file
/// '<path>'`), parsed by [`parse_compile_cache_remarks`] — see
/// `fixtures/llvmcas/PROVENANCE.md` for the primary recording.
///
/// NOT-RUN on Linux: `swiftc` with the LLVM CAS flags is the macOS/Xcode
/// tier (C.7); the pinned macOS corpus job
/// (`.github/workflows/macos.yml` T3 tier) enables `hbr-compile/corpus`,
/// so the lane reaches this test.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host swiftc with the LLVM CAS flags; run with --ignored"]
fn a4_real_two_checkout_roots_share_cas_cache_hits() {
    // The trait must be in scope for `driver.run` inside this cfg-gated
    // function (a file-level import would be dead on the Linux T2 build).
    use hbr_exec::ToolDriver as _;

    // The compiler driver the lane's macOS tier provides (`swiftc` is on
    // PATH on the macOS runner; it is the real producer of the
    // `-cache-compile-job` compile job); `HBR_SWIFTC` overrides for a host
    // with a non-Xcode toolchain (the canary pattern).
    let tool = std::env::var("HBR_SWIFTC").unwrap_or_else(|_| "swiftc".to_owned());

    let root_a = common::scratch("hm61-a4-root-a");
    let root_b = common::scratch("hm61-a4-root-b");
    exec::put(&root_a, "Sources/app/main.swift", A4_SOURCE);
    exec::put(&root_b, "Sources/app/main.swift", A4_SOURCE);

    // ONE shared CAS across the two checkout roots: `cas_path` is the
    // fingerprint-scoped directory the compiler consults, so only the
    // toolchain identity separates the roots, never the checkout path.
    let cache_root = common::scratch("hm61-a4-cas");
    let cas = hbr_compile::cas_path(&cache_root, "compile-test-toolchain");
    std::fs::create_dir_all(&cas).expect("the shared CAS dir is creatable");
    let cas_str = cas.to_str().expect("the CAS path is UTF-8").to_owned();

    let driver = Arc::new(hbr_exec::RealDriver::new());
    // The §6-scrubbed whitelist (the same policy the compile actions use):
    // the child sees PATH/DEVELOPER_DIR/TMPDIR, never the session's env.
    let raw: BTreeMap<String, String> = std::env::vars().collect();
    let env = hbr_exec::EnvPolicy::from_env(&raw, &cache_root).scrub();

    // One real compile per checkout root; returns the per-file cache
    // remarks the compiler emitted for the job.
    let compile = |root: &Path| -> Vec<CacheRemark> {
        let obj_dir = root.join("build");
        std::fs::create_dir_all(&obj_dir).expect("the object dir is creatable");
        let source = root.join("Sources/app/main.swift");
        let obj = obj_dir.join("main.o");
        let source_str = source.to_str().expect("the source path is UTF-8");
        let obj_str = obj.to_str().expect("the object path is UTF-8");
        let prefix_map = format!("{}=/__repo__", root.display());
        let req = hbr_exec::ToolRequest::new(
            &[
                tool.as_str(),
                "-explicit-module-build",
                "-cache-compile-job",
                "-cas-path",
                cas_str.as_str(),
                "-scanner-prefix-map",
                prefix_map.as_str(),
                "-Xfrontend",
                "-Rcache-compile-job",
                "-emit-object",
                "-parse-as-library",
                source_str,
                "-o",
                obj_str,
            ],
            root,
            "compile",
        )
        .with_env(env.clone())
        .with_timeout(std::time::Duration::from_secs(300));
        let resp = driver.run(&req).expect("the real swiftc invocation spawns");
        assert_eq!(
            resp.exit,
            0,
            "the real swiftc compile succeeds (the T3 toolchain \
             carries the ADR-0023 CAS flags): exit {}, stderr:\n{}",
            resp.exit,
            String::from_utf8_lossy(&resp.stderr)
        );
        assert!(
            obj.exists(),
            "the compile wrote the object file: {}",
            obj.display()
        );
        let stderr = String::from_utf8_lossy(&resp.stderr).into_owned();
        parse_compile_cache_remarks(&stderr)
            .expect("the -Rcache-compile-job remark stream parses (HBR-0630 fail-closed)")
    };

    let first = compile(&root_a);
    assert!(
        first
            .iter()
            .any(|remark| remark.kind == CacheRemarkKind::Miss
                && remark.file.ends_with("main.swift")),
        "run A (checkout root A) records a MISS for the source (a fresh CAS \
         holds nothing) — no cache remark means the toolchain did not run \
         the cache-compile-job pass: {first:?}"
    );
    let cas_entries = std::fs::read_dir(&cas)
        .expect("the shared CAS dir exists")
        .count();
    assert!(
        cas_entries > 0,
        "the compile job materialized entries in the shared CAS"
    );

    let second = compile(&root_b);
    assert!(
        second
            .iter()
            .any(|remark| remark.kind == CacheRemarkKind::Hit && remark.file.ends_with("main.o")),
        "run B (checkout root B) records a HIT (a replayed object) for the \
         same sources — the cross-root share A4 demands, with only the \
         scanner prefix map separating the roots: {second:?}"
    );

    let object_a = std::fs::read(root_a.join("build/main.o")).expect("root A object reads");
    let object_b = std::fs::read(root_b.join("build/main.o")).expect("root B object reads");
    assert_eq!(
        object_a, object_b,
        "the replayed object from checkout root B is byte-identical to root A's fresh object (R0)"
    );
}
