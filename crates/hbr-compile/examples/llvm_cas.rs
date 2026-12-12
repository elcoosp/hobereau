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
    CompileCacheCaps, CompileCacheProbeInput, CompileCacheReason, CompileCacheVerdict,
    cache_remark_counts, compile_cache_fallback_event, compile_cache_probe, emit_cache_remarks,
    parse_compile_cache_remarks,
};
use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};

/// A representative `-Rcache-compile-job` remark stream (the same shape
/// `fixtures/llvmcas/remarks.yaml` carries; inlined here so the demo is
/// hermetic). Two hits and one miss on `App.swift`, one miss on `Other.swift`.
const REMARKS: &str = "--- !<Passed>\n\
Pass:               cache-compile-job\n\
Name:               cache-hit\n\
DebugLoc:           { File: 'Sources/App/App.swift', Line: 1, Column: 1 }\n\
...\n\
--- !<Missed>\n\
Pass:               cache-compile-job\n\
Name:               cache-miss\n\
DebugLoc:           { File: 'Sources/App/Other.swift', Line: 4, Column: 1 }\n\
...\n\
--- !<Passed>\n\
Pass:               cache-compile-job\n\
Name:               cache-hit\n\
DebugLoc:           { File: 'Sources/App/App.swift', Line: 12, Column: 5 }\n\
...\n\
--- !<Missed>\n\
Pass:               cache-compile-job\n\
Name:               cache-miss\n\
DebugLoc:           { File: 'Sources/App/App.swift', Line: 30, Column: 1 }\n\
...\n";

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
    assert_eq!(counts["Sources/App/App.swift"], (2, 1));
    assert_eq!(counts["Sources/App/Other.swift"], (0, 1));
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
    println!();
    println!("HM-61 demo complete — exit 0");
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
