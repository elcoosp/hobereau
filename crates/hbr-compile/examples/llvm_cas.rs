//! HM-61 demo: the compiler-level compile-cache capability probe and the
//! `-Rcache-compile-job` remark parser (`crates/hbr-compile/src/
//! compile_cache.rs`, spike ADR-0023). The probe is the decision noun the
//! whole feature gates on (A1); the remark parser turns the compiler remark
//! stream into per-file hit/miss events (A3). The demo uses fakes on Linux
//! — no real toolchain is consulted (the default probe is honest
//! default-off; the T3 real-toolchain probe rides the `corpus` feature).
//!
//! Run: `cargo run -p hbr-compile --example llvm_cas`

use std::path::{Path, PathBuf};

use hbr_compile::{
    CompileCacheCaps, CompileCacheFreshFn, CompileCacheLookupOutcome, CompileCacheOutput,
    CompileCacheProbeInput, CompileCacheReason, CompileCacheVerdict, CompileCacheVerifyPolicy,
    DirCompileCacheOutput, cache_remark_counts, compile_cache_fallback_event, compile_cache_lookup,
    compile_cache_probe, emit_cache_remarks, parse_compile_cache_remarks,
};
use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};

/// A synthetic `-Rcache-compile-job` remark stream in the real compiler
/// diagnostic shape (the same shape `fixtures/llvmcas/remarks_miss.txt` and
/// `remarks_hit.txt` record; inlined here so the demo is hermetic). Two
/// misses and two replayed outputs for `App.swift`, one miss and one
/// replayed output for `Other.swift`; the `<cached-diagnostics>`
/// pseudo-output is dropped.
const REMARKS: &str = "<unknown>:0: remark: cache miss for input file '/__repo__/Sources/App/App.swift': key 'llvmcas://aa'\n\
<unknown>:0: remark: replay output file '<cached-diagnostics>': key 'llvmcas://ab'\n\
<unknown>:0: remark: replay output file 'App.o': key 'llvmcas://ab'\n\
<unknown>:0: remark: cache miss for input file '/__repo__/Sources/App/Other.swift': key 'llvmcas://ac'\n\
<unknown>:0: remark: replay output file 'Other.o': key 'llvmcas://ad'\n\
<unknown>:0: remark: cache miss for input file '/__repo__/Sources/App/App.swift': key 'llvmcas://ae'\n\
<unknown>:0: remark: replay output file 'App.o': key 'llvmcas://af'\n";

/// The cache root the probe namespaces under (`<cache>/llvmcas/<fp>`).
const CACHE_ROOT: &str = "/tmp/hobereau-llvm-cas-demo";

fn main() {
    let cache_root = Path::new(CACHE_ROOT);
    let toolchain_fingerprint = "toolchain-fp-demo";

    println!("HM-61 — compiler-level compile caching (ADR-0023)");
    println!("cache root:        {CACHE_ROOT}");
    println!("toolchain fp:      {toolchain_fingerprint}");
    println!();

    // A1 — the capability probe. Three scenarios: supported + explicit on
    // (enable); supported but explicit off (disable, ExplicitModulesOff);
    // unsupported (disable, ToolchainUnsupported — the default-probe
    // posture when no real toolchain consultation is wired).
    let scenarios = [
        (
            "supported + explicit on",
            CompileCacheCaps::supported(),
            true,
        ),
        (
            "supported + explicit off",
            CompileCacheCaps::supported(),
            false,
        ),
        (
            "unsupported (default probe)",
            CompileCacheCaps::unsupported(),
            true,
        ),
    ];
    for (label, caps, explicit_modules) in scenarios {
        let input = CompileCacheProbeInput {
            caps,
            explicit_modules,
            cache_root,
            toolchain_fingerprint,
        };
        let verdict = compile_cache_probe(&input);
        match verdict {
            CompileCacheVerdict::Enable { cas_path, .. } => {
                println!(
                    "A1 probe [{label}]: ENABLE  cas_path={}",
                    cas_path.display()
                );
            }
            CompileCacheVerdict::Disable { reason } => {
                println!("A1 probe [{label}]: DISABLE reason={}", reason.as_reason());
            }
        }
    }
    println!();

    // A3 — parse the remark stream into per-file hit/miss counts.
    let remarks = parse_compile_cache_remarks(REMARKS).expect("remarks parse");
    let counts = cache_remark_counts(&remarks);
    println!("A3 per-file hit/miss counts (parsed from -Rcache-compile-job remarks):");
    for (file, (hits, misses)) in &counts {
        println!("  {file}: {hits} hit(s), {misses} miss(es)");
    }
    assert_eq!(counts["/__repo__/Sources/App/App.swift"], (0, 2));
    assert_eq!(counts["/__repo__/Sources/App/Other.swift"], (0, 1));
    assert_eq!(counts["App.o"], (2, 0));
    assert_eq!(counts["Other.o"], (1, 0));
    println!();

    // A1 + A3 over a REAL journal: the disable verdict's reason lowers to a
    // journaled `Event::Fallback` (backend `llvm-cas`), and the parsed
    // remarks emit as per-file `Event::CacheHit`/`Event::CacheMiss`. Both
    // are read back with `JournalReader` — the journal is the real seam.
    let dir = journal_dir();
    let build_id = BuildId::now();
    let journal = Journal::open(&dir, &build_id).expect("journal opens");
    let disable = compile_cache_probe(&CompileCacheProbeInput {
        caps: CompileCacheCaps::unsupported(),
        explicit_modules: true,
        cache_root,
        toolchain_fingerprint,
    });
    if let CompileCacheVerdict::Disable { reason } = disable {
        assert_eq!(
            reason,
            CompileCacheReason::ToolchainUnsupported,
            "the default probe disables with the toolchain-unsupported reason"
        );
        journal.emit(compile_cache_fallback_event("act-compile-app", reason));
    }
    emit_cache_remarks(&journal, "act-compile-app", &remarks);
    drop(journal);

    let path = journal_path(&dir, &build_id);
    let entries = JournalReader::read_all(&path).expect("journal reads back");
    let fallbacks = entries
        .iter()
        .map(|e| &e.event)
        .filter(|e| matches!(e, Event::Fallback { .. }))
        .count();
    let cache_events = entries
        .iter()
        .map(|e| &e.event)
        .filter(|e| matches!(e, Event::CacheHit { .. } | Event::CacheMiss { .. }))
        .count();
    println!(
        "journaled to {}: {fallbacks} Fallback (A1 reason), {cache_events} CacheHit/CacheMiss (A3 per file)",
        path.display()
    );
    assert_eq!(fallbacks, 1, "one journaled A1 fallback reason");
    assert_eq!(
        cache_events,
        remarks.len(),
        "one journaled A3 event per parsed remark"
    );

    let _ = std::fs::remove_dir_all(&dir);

    a2_sampled_verify_demo(toolchain_fingerprint);
    println!();
    println!("HM-61 demo complete — exit 0");
}

/// A2 — the sampled byte-identical verify, plumbed through the action via
/// the real `DirCompileCacheOutput` store (filesystem I/O through
/// `hbr-fs::write_atomic`) and an injectable `CompileCacheFreshFn`
/// fresh-compile closure (the real `ToolDriver` on macOS; a fake here).
/// Three scenarios over a real journal: a verified hit, a sampled mismatch
/// (Fallback journaled + the blob overwritten), and a miss.
fn a2_sampled_verify_demo(toolchain_fingerprint: &str) {
    println!();
    println!("A2 — sampled byte-identical verify (plumbed through the action):");
    let store_dir = store_dir();
    let cas_path = store_dir.join("llvmcas").join(toolchain_fingerprint);
    let output = DirCompileCacheOutput::new(&cas_path).expect("the store opens");
    let key = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    // Seed the store with a cached compile output (a prior compile wrote it).
    output
        .write(key, b"object-bytes-v1")
        .expect("the cached output is written");

    let a2_dir = journal_dir();
    let a2_build_id = BuildId::now();
    let a2_journal = Journal::open(&a2_dir, &a2_build_id).expect("journal opens");

    // Scenario 1 — a verified hit: the fresh compile returns the SAME bytes
    // as the cached output, so the verify is `Verified` (no Fallback).
    let verified = compile_cache_lookup(
        &output,
        &a2_journal,
        &CompileCacheVerifyPolicy::all(),
        "act-app-verified",
        key,
        &fresh_returning(b"object-bytes-v1"),
    )
    .expect("verified lookup resolves");
    let CompileCacheLookupOutcome::Hit {
        sampled, verified, ..
    } = verified
    else {
        panic!("expected a hit");
    };
    println!(
        "  scenario 1 (verified hit):   sampled={sampled}, verified={verified} — cached bytes byte-identical to a fresh compile"
    );
    assert!(sampled && verified, "the verified hit samples and verifies");

    // Scenario 2 — a sampled mismatch: the fresh compile returns DIFFERENT
    // bytes; the cached blob is overwritten and an `Event::Fallback` is
    // journaled.
    let mismatched = compile_cache_lookup(
        &output,
        &a2_journal,
        &CompileCacheVerifyPolicy::all(),
        "act-app-mismatch",
        key,
        &fresh_returning(b"object-bytes-v2"),
    )
    .expect("mismatch lookup resolves");
    let CompileCacheLookupOutcome::Hit {
        bytes,
        sampled,
        verified,
    } = mismatched
    else {
        panic!("expected a hit");
    };
    println!(
        "  scenario 2 (sampled mismatch): sampled={sampled}, verified={verified} — fresh bytes replace the divergent cached blob"
    );
    assert!(
        sampled && !verified,
        "the mismatch samples and does not verify"
    );
    assert_eq!(bytes, b"object-bytes-v2", "the fresh bytes are the outcome");
    assert_eq!(
        output.read(key).expect("the store reads"),
        Some(b"object-bytes-v2".to_vec()),
        "the divergent blob was overwritten"
    );

    // Scenario 3 — a miss: the store holds no key, so the fresh compile runs
    // and its bytes are written.
    let miss_key = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
    let missed = compile_cache_lookup(
        &output,
        &a2_journal,
        &CompileCacheVerifyPolicy::all(),
        "act-app-miss",
        miss_key,
        &fresh_returning(b"object-bytes-fresh"),
    )
    .expect("miss lookup resolves");
    let CompileCacheLookupOutcome::Miss { bytes } = missed else {
        panic!("expected a miss");
    };
    println!("  scenario 3 (miss):            fresh compile ran, bytes cached for the next hit");
    assert_eq!(bytes, b"object-bytes-fresh");
    assert_eq!(
        output.read(miss_key).expect("the store reads"),
        Some(b"object-bytes-fresh".to_vec()),
        "the fresh output was cached"
    );
    drop(a2_journal);

    let a2_path = journal_path(&a2_dir, &a2_build_id);
    let a2_entries = JournalReader::read_all(&a2_path).expect("journal reads back");
    let a2_fallbacks = a2_entries
        .iter()
        .filter(|e| matches!(e.event, Event::Fallback { .. }))
        .count();
    println!(
        "  journaled to {}: {a2_fallbacks} Fallback (the A2 sampled mismatch)",
        a2_path.display()
    );
    assert_eq!(
        a2_fallbacks, 1,
        "exactly the mismatch Fallback is journaled"
    );

    let _ = std::fs::remove_dir_all(&a2_dir);
    let _ = std::fs::remove_dir_all(&store_dir);
}

/// A fresh compile-cache store dir for the A2 demo.
fn store_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hobereau-llvm-cas-demo-store-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A fake fresh-compile closure returning `bytes` (the real `ToolDriver`
/// edge on macOS; a fake here — the ADR-0023 §2 "real noun, T2 evidence"
/// posture).
fn fresh_returning(bytes: &'static [u8]) -> CompileCacheFreshFn {
    std::sync::Arc::new(move || Ok(bytes.to_vec()))
}

/// A fresh journal dir for the demo.
fn journal_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hobereau-llvm-cas-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The journal file path `Journal::open` writes.
fn journal_path(dir: &Path, build_id: &BuildId) -> PathBuf {
    dir.join("journals")
        .join(format!("{}.ndjson", build_id.as_str()))
}
