//! The compiler-level compile-cache seam (HM-61: "Use the compilers' own
//! CAS-based compile caching for file-granular hits inside module-granular
//! actions"). The spike `docs/adr/0023-llvm-cas-compile-caching.md` (S1)
//! names the decision this module implements: caching rides the explicit
//! module graph (HM-42), the capability probe gates on toolchain support
//! AND explicit modules, and the action cache (HM-10) stays authoritative —
//! a compile-cache hit short-circuits the frontend invocation, not the
//! action.
//!
//! Three acceptance pins land here. **A1** — the capability probe
//! ([`compile_cache_probe`]): a pure decision over the typed toolchain
//! capability ([`CompileCacheCaps`]) and the plan's `explicit_modules` flag;
//! it returns [`CompileCacheVerdict::Enable`] only when the toolchain
//! supports `-cache-compile-job`/`-cas-path` AND explicit modules are on,
//! otherwise [`CompileCacheVerdict::Disable`] carries the
//! [`CompileCacheReason`] that lowers to a journaled `Event::Fallback`
//! (backend `llvm-cas`, lowercase-verb reason, no absolute paths — §8).
//! **A2** — the sampled byte-identical verify ([`compile_cache_verify`] +
//! [`compile_cache_lookup`]): a cache hit's outputs are byte-identical to a
//! fresh compile, verified on a sampled fraction of hits. The cache
//! write/read is plumbed through the action via the [`CompileCacheOutput`]
//! store seam (the real [`DirCompileCacheOutput`] persists one file per key
//! under `<cas_path>/outputs/<key>` through `hbr-fs::write_atomic`, the real
//! atomic-write seam); the fresh compile rides an injectable
//! [`CompileCacheFreshFn`] closure (the real `ToolDriver` invocation on
//! macOS, a fake on Linux — the ADR-0023 §2 "real noun, T2 evidence"
//! posture). Sampling is DETERMINISTIC by key hash
//! ([`should_sample_verify`], `hbr-fs::Digest::of_bytes` — no wall-clock, no
//! RNG, §C.3); a sampled mismatch lowers to a journaled `Event::Fallback`
//! (backend `llvm-cas`) and the fresh bytes overwrite the cached blob.
//! **A3** — the remark parser ([`parse_compile_cache_remarks`]): the
//! `-Rcache-compile-job` remark stream (LLVM `--- !<Passed>`/`--- !<Missed>`
//! records over `Pass: cache-compile-job` with a `DebugLoc: { File: ... }`)
//! parses into per-file [`CacheRemark`] hit/miss verdicts that
//! [`emit_cache_remarks`] journals as the existing `Event::CacheHit`/
//! `Event::CacheMiss` (tier `local`), one per file.
//!
//! The toolchain-capability consultation is an injectable probe closure
//! ([`CompileCacheProbeFn`]), the pattern `hbr-fs::VolumeCache`/`ProbeFn`
//! established (HM-05): the real probe consults the toolchain (the deferred
//! T3 `corpus`-feature-gated seam); tests inject a closure returning known
//! caps. [`default_probe`] is honest default-off — without a real
//! toolchain consultation hobereau never claims support it did not verify.
//!
//! Out of scope this slice (FENCE, T3): the cross-root sharing trace (A4,
//! macOS-only T3).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_events::{CacheTier, Event, EventSink};
use hbr_fs::{Digest, write_atomic};

use crate::error::{CompileError, CompileResult};

/// The typed toolchain capability for compile caching (mirrors
/// `hbr-fs::VolumeCaps`): whether the pinned toolchain accepts the
/// `-cache-compile-job`/`-cas-path`/`-cas-plugin-path` flags the spike
/// ADR-0023 names. The capability is *consulted*, never assumed —
/// [`default_probe`] returns `supported: false` until a real toolchain
/// probe (the T3 seam) confirms otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompileCacheCaps {
    /// Whether the toolchain accepts the compile-cache flags.
    pub supported: bool,
}

/// The injectable toolchain-capability probe (mirrors `hbr-fs::ProbeFn`):
/// given the toolchain fingerprint, returns the [`CompileCacheCaps`] the
/// decision consumes. The real probe consults the toolchain (the deferred T3
/// `corpus`-feature-gated seam); tests inject a closure returning known
/// caps. Keeping this a production-crate `Arc<dyn Fn>` (not a
/// `hbr-fixtures` type) preserves the §5.4 rule that no production crate
/// depends on the test-support crate for the seam.
pub type CompileCacheProbeFn = Arc<dyn Fn(&str) -> CompileCacheCaps + Send + Sync>;

/// The honest default probe: returns [`CompileCacheCaps::unsupported`]
/// (`supported: false`). Without a real toolchain consultation hobereau
/// never claims compile-cache support it did not verify — the probe is the
/// gate, and the default is off until the T3 real probe overrides it.
#[must_use]
pub fn default_probe() -> CompileCacheProbeFn {
    Arc::new(|_toolchain_fingerprint| CompileCacheCaps::unsupported())
}

impl CompileCacheCaps {
    /// `supported: false` — the honest default-off capability.
    #[must_use]
    pub const fn unsupported() -> Self {
        Self { supported: false }
    }

    /// `supported: true` — the capability a real toolchain probe (or an
    /// injected T2 closure) returns when the flags are accepted.
    #[must_use]
    pub const fn supported() -> Self {
        Self { supported: true }
    }
}

/// The on-disk LLVM CAS path for a toolchain: `<cache>/llvmcas/<fp>` — the
/// layout ROADMAP §"Global cache layout" and `docs/ARCHITECTURE.md` already
/// name. The toolchain fingerprint namespaces the CAS so two toolchains
/// never share cache entries (the spike ADR-0023 §1).
#[must_use]
pub fn cas_path(cache_root: &Path, toolchain_fingerprint: &str) -> PathBuf {
    cache_root.join("llvmcas").join(toolchain_fingerprint)
}

/// The inputs to the compile-cache capability decision (HM-61 A1): the
/// toolchain capability ([`CompileCacheCaps`]), whether the plan built the
/// explicit module graph (`explicit_modules`, the HM-42 seam A1 gates on),
/// the cache root and the toolchain fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileCacheProbeInput<'a> {
    /// The toolchain capability (from the [`CompileCacheProbeFn`]
    /// consultation).
    pub caps: CompileCacheCaps,
    /// Whether the compile plan built the explicit module graph (HM-42).
    /// Caching rides the scanned, content-keyed module inputs — implicit
    /// modules cannot be keyed, so the probe refuses when this is off.
    pub explicit_modules: bool,
    /// The cache root (`<cache>`); the CAS sits under
    /// `<cache>/llvmcas/<fp>`.
    pub cache_root: &'a Path,
    /// The toolchain fingerprint that namespaces the CAS.
    pub toolchain_fingerprint: &'a str,
}

/// The verdict of the compile-cache capability probe (HM-61 A1). The probe
/// is a pure function of [`CompileCacheProbeInput`] — no wall-clock, no
/// filesystem probing (the caller supplies the capability from the real
/// toolchain probe or an injected closure).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileCacheVerdict {
    /// Caching is enabled: the toolchain supports the flags AND explicit
    /// modules are on. The CAS path is the `<cache>/llvmcas/<fp>` directory
    /// the frontend writes into.
    Enable {
        /// The on-disk LLVM CAS path (`<cache>/llvmcas/<fp>`).
        cas_path: PathBuf,
        /// The toolchain fingerprint that namespaces the CAS.
        toolchain_fingerprint: String,
    },
    /// Caching is disabled; `reason` is the journaled `Event::Fallback`
    /// reason (HM-61 A1: "otherwise a journaled reason explains why not.").
    Disable {
        /// Why caching was refused (toolchain unsupported, or explicit
        /// modules off).
        reason: CompileCacheReason,
    },
}

/// Why the compile-cache probe disabled caching (HM-61 A1). The reason is
/// journaled as the `Event::Fallback` `reason` string (lowercase verb first,
/// no absolute paths — §8 convention, mirroring HM-60's `FastPathReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileCacheReason {
    /// The toolchain does not accept the compile-cache flags (the probe
    /// returned `supported: false`).
    ToolchainUnsupported,
    /// Explicit modules are off (caching rides the scanned module graph;
    /// implicit modules cannot be content-keyed).
    ExplicitModulesOff,
}

impl CompileCacheReason {
    /// The journaled `Event::Fallback` reason string (HM-61 A1).
    #[must_use]
    pub fn as_reason(self) -> &'static str {
        match self {
            CompileCacheReason::ToolchainUnsupported => {
                "toolchain lacks compile-cache support: the pinned toolchain does not accept the \
                 cache-compile-job flags, compiling without the compiler CAS"
            }
            CompileCacheReason::ExplicitModulesOff => {
                "explicit modules are off: compile caching rides the scanned module graph, \
                 compiling without the compiler CAS"
            }
        }
    }
}

/// Decides whether compiler-level compile caching is enabled (HM-61 A1).
/// The decision is a pure function of the inputs: caching is enabled when
/// the toolchain supports the flags (`caps.supported`) AND explicit modules
/// are on; otherwise the verdict carries the disable reason (the
/// toolchain-unsupported reason takes precedence — a missing capability is
/// the root cause, not the explicit-modules setting).
///
/// # Errors
///
/// Never (the decision is total); the verdict carries both outcomes.
#[must_use]
pub fn compile_cache_probe(input: &CompileCacheProbeInput<'_>) -> CompileCacheVerdict {
    if !input.caps.supported {
        return CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ToolchainUnsupported,
        };
    }
    if !input.explicit_modules {
        return CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ExplicitModulesOff,
        };
    }
    CompileCacheVerdict::Enable {
        cas_path: cas_path(input.cache_root, input.toolchain_fingerprint),
        toolchain_fingerprint: input.toolchain_fingerprint.to_owned(),
    }
}

/// Lowers a disable reason to the journaled `Event::Fallback` (HM-61 A1:
/// "a journaled reason explains why not."). The `backend` is `llvm-cas` and
/// the `reason` is [`CompileCacheReason::as_reason`] — lowercase verb first,
/// no absolute paths (§8).
#[must_use]
pub fn compile_cache_fallback_event(action_id: &str, reason: CompileCacheReason) -> Event {
    Event::Fallback {
        action_id: action_id.to_owned(),
        backend: "llvm-cas".to_owned(),
        reason: reason.as_reason().to_owned(),
    }
}

/// Turns a probe verdict into the CAS path when caching is required (HM-61
/// A1). The normal disable path is the *soft* `Event::Fallback` reason
/// ([`compile_cache_fallback_event`]); this helper is the *hard* refusal
/// when the pipeline demands caching (`--compile-cache required`) and the
/// probe says `Disable` — surfacing as `HBR-0629` so the doctor can report
/// it (mirroring HM-60's split: `HBR-0628` hard refusal vs. `FastPathReason`
/// soft fallback).
///
/// # Errors
///
/// [`CompileError::CompileCacheUnavailable`] (`HBR-0629`) when the verdict
/// is `Disable`.
pub fn require_compile_cache(verdict: CompileCacheVerdict) -> CompileResult<PathBuf> {
    match verdict {
        CompileCacheVerdict::Enable { cas_path, .. } => Ok(cas_path),
        CompileCacheVerdict::Disable { reason } => Err(CompileError::CompileCacheUnavailable {
            reason: reason.as_reason().to_owned(),
        }),
    }
}

/// The per-file compile-cache verdict parsed from a `-Rcache-compile-job`
/// remark (HM-61 A3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheRemarkKind {
    /// The file's compile hit the compiler CAS (a `--- !<Passed>` record).
    Hit,
    /// The file's compile missed the compiler CAS (a `--- !<Missed>`
    /// record).
    Miss,
}

/// One per-file compile-cache remark (HM-61 A3): the file the remark is
/// about and whether its compile hit or missed the compiler CAS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheRemark {
    /// The repo-relative file the remark is about (the `DebugLoc` `File`).
    pub file: String,
    /// Whether the file's compile hit or missed the compiler CAS.
    pub kind: CacheRemarkKind,
}

/// The marker that opens a remark document (LLVM remark YAML: `--- !<Passed>`
/// for a hit, `--- !<Missed>` for a miss).
const REMARK_DOC_PREFIX: &str = "--- !<";

/// Parses the `-Rcache-compile-job` remark stream (HM-61 A3) into per-file
/// [`CacheRemark`] hit/miss verdicts. The stream is the LLVM remark YAML the
/// frontend emits: one document per remark, opened by `--- !<Passed>` (a
/// hit) or `--- !<Missed>` (a miss), with a `Pass: cache-compile-job` line
/// and a `DebugLoc: { File: '<path>', ... }` carrying the file. Records
/// whose `Pass` is not `cache-compile-job` are ignored (other remarks are
/// not compile-cache events); a `cache-compile-job` record without a `File`
/// is malformed and fails closed (`HBR-0630`) — hobereau never silently
/// drops a per-file hit/miss.
///
/// # Errors
///
/// [`CompileError::CompileCacheRemarkInvalid`] (`HBR-0630`) when a
/// `cache-compile-job` remark record carries no `File` in its `DebugLoc`.
pub fn parse_compile_cache_remarks(text: &str) -> CompileResult<Vec<CacheRemark>> {
    let mut remarks = Vec::new();
    for record in remark_records(text) {
        let Some(kind) = record.kind else {
            continue;
        };
        if record.pass.as_deref() != Some("cache-compile-job") {
            continue;
        }
        let Some(file) = record.file else {
            return Err(CompileError::CompileCacheRemarkInvalid {
                detail: "a cache-compile-job remark record carries no File in its DebugLoc"
                    .to_owned(),
            });
        };
        remarks.push(CacheRemark { file, kind });
    }
    Ok(remarks)
}

/// The counts of hit and miss remarks per file (HM-61 A3), sorted by file
/// for a stable journal. Each file maps to `(hit_count, miss_count)`.
#[must_use]
pub fn cache_remark_counts(remarks: &[CacheRemark]) -> BTreeMap<String, (u32, u32)> {
    let mut counts: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for remark in remarks {
        let entry = counts.entry(remark.file.clone()).or_insert((0, 0));
        match remark.kind {
            CacheRemarkKind::Hit => entry.0 += 1,
            CacheRemarkKind::Miss => entry.1 += 1,
        }
    }
    counts
}

/// Journals the per-file compile-cache hit/miss verdicts (HM-61 A3) as the
/// existing `Event::CacheHit`/`Event::CacheMiss` — one event per remark, the
/// `key` carrying the file and the tier `local` (the LLVM CAS is the local
/// on-disk CAS under `<cache>/llvmcas/<fp>`). The remarks are journaled in
/// the sorted file order [`cache_remark_counts`] produces stability for, so
/// two runs of the same compile emit identical event sequences.
pub fn emit_cache_remarks(sink: &dyn EventSink, action_id: &str, remarks: &[CacheRemark]) {
    let mut sorted: Vec<&CacheRemark> = remarks.iter().collect();
    sorted.sort_by(|a, b| {
        a.file.cmp(&b.file).then_with(|| match (a.kind, b.kind) {
            (CacheRemarkKind::Hit, CacheRemarkKind::Miss) => std::cmp::Ordering::Less,
            (CacheRemarkKind::Miss, CacheRemarkKind::Hit) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        })
    });
    for remark in sorted {
        let event = match remark.kind {
            CacheRemarkKind::Hit => Event::CacheHit {
                action_id: action_id.to_owned(),
                key: remark.file.clone(),
                tier: CacheTier::Local,
                // The remark stream carries no recorded cost history.
                cost_ms: None,
            },
            CacheRemarkKind::Miss => Event::CacheMiss {
                action_id: action_id.to_owned(),
                key: remark.file.clone(),
                tier: CacheTier::Local,
            },
        };
        sink.emit(event);
    }
}

/// One parsed remark document (the lines between two `--- !<...>` markers),
/// with the kind (`Passed`/`Missed`), the `Pass:` value and the `File:`
/// extracted from the `DebugLoc`.
struct RemarkRecord {
    kind: Option<CacheRemarkKind>,
    pass: Option<String>,
    file: Option<String>,
}

/// Splits the remark stream into [`RemarkRecord`]s (one per `--- !<...>`
/// document).
fn remark_records(text: &str) -> Vec<RemarkRecord> {
    let mut records = Vec::new();
    let mut current = RemarkRecord {
        kind: None,
        pass: None,
        file: None,
    };
    let mut in_record = false;
    for line in text.lines() {
        if let Some(rest) = line.trim_start().strip_prefix(REMARK_DOC_PREFIX) {
            if in_record {
                records.push(current);
                current = RemarkRecord {
                    kind: None,
                    pass: None,
                    file: None,
                };
            }
            in_record = true;
            let tag = rest.trim_end_matches('>');
            current.kind = match tag {
                "Passed" => Some(CacheRemarkKind::Hit),
                "Missed" => Some(CacheRemarkKind::Miss),
                _ => None,
            };
            continue;
        }
        if !in_record {
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(value) = trimmed.strip_prefix("Pass:") {
            current.pass = Some(value.trim().to_owned());
        } else if let Some(file) = parse_debug_loc_file(trimmed) {
            current.file = Some(file);
        }
    }
    if in_record {
        records.push(current);
    }
    records
}

/// Extracts the `File: '<path>'` value from a `DebugLoc: { File: '...',
/// ... }` line, if present.
fn parse_debug_loc_file(line: &str) -> Option<String> {
    let debug_loc = line.strip_prefix("DebugLoc:")?;
    let brace_open = debug_loc.find('{')?;
    let body = &debug_loc[brace_open + 1..];
    let file_kv = body.split(',').find_map(|kv| {
        let kv = kv.trim();
        kv.strip_prefix("File:").map(str::trim)
    })?;
    let value = file_kv.trim().trim_matches('\'');
    if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

// ===========================================================================
// A2 — sampled byte-identical verify ("A cache hit's outputs are
// byte-identical to a fresh compile (sampled verify)."). The cache
// write/read is plumbed through the action: the [`CompileCacheOutput`]
// store seam reads cached compile outputs and writes fresh ones; the
// [`CompileCacheFreshFn`] closure is the fresh-compile edge (the real
// `ToolDriver` on macOS, a fake on Linux); [`compile_cache_lookup`] ties
// them together with a deterministic sampling policy and a journaled
// `Event::Fallback` on a sampled mismatch.
// ===========================================================================

/// The compile-cache output store (HM-61 A2): the seam the action reads
/// cached compile outputs from and writes fresh outputs to. Keyed by the
/// compile-cache key — an opaque content hex the compiler CAS derives and
/// hobereau passes through (never inspecting the compiler CAS internals).
/// The action cache (HM-10 `ActionCache`) stays authoritative (FENCE): this
/// store is the compiler-CAS output edge, a separate store from the action
/// cache, so a compile-cache hit short-circuits the frontend invocation,
/// not the action.
///
/// The real impl [`DirCompileCacheOutput`] persists one file per key under
/// `<cas_path>/outputs/<key>` through `hbr-fs::write_atomic` (the real
/// atomic-write seam, HM-05); a fake in-memory impl is the T2 evidence
/// (defined in tests, not the production crate — the ADR-0023 §2 "real noun,
/// T2 evidence" posture).
pub trait CompileCacheOutput: Send + Sync {
    /// Reads the cached compile output bytes for `key`, or `None` when the
    /// key is not in the store (a compile-cache miss).
    ///
    /// # Errors
    ///
    /// [`CompileError::CompileCacheOutputIo`] (`HBR-0631`) when the store
    /// cannot be read.
    fn read(&self, key: &str) -> CompileResult<Option<Vec<u8>>>;

    /// Writes the compile output `bytes` for `key`, overwriting any prior
    /// bytes (the sampled-verify mismatch path overwrites a divergent cached
    /// blob with the fresh bytes).
    ///
    /// # Errors
    ///
    /// [`CompileError::CompileCacheOutputIo`] (`HBR-0631`) when the store
    /// cannot be written.
    fn write(&self, key: &str, bytes: &[u8]) -> CompileResult<()>;
}

/// The on-disk compile-cache output store (HM-61 A2): one file per key under
/// `<cas_path>/outputs/<key>`, written through `hbr-fs::write_atomic` (the
/// real atomic-write seam). The key must be a hex digest (filesystem-safe and
/// path-traversal-proof — a non-hex key fails closed `HBR-0631`).
#[derive(Debug, Clone)]
pub struct DirCompileCacheOutput {
    root: PathBuf,
}

impl DirCompileCacheOutput {
    /// Opens the store rooted at `<cas_path>/outputs`, creating the
    /// directory if needed. `cas_path` is the `<cache>/llvmcas/<fp>` path
    /// [`cas_path`] produces.
    ///
    /// # Errors
    ///
    /// [`CompileError::CompileCacheOutputIo`] (`HBR-0631`) when the
    /// directory cannot be created.
    pub fn new(cas_path: &Path) -> CompileResult<Self> {
        let root = cas_path.join("outputs");
        fs::create_dir_all(&root).map_err(|err| CompileError::CompileCacheOutputIo {
            detail: format!("could not create the compile-cache output store: {err}"),
        })?;
        Ok(Self { root })
    }

    /// The store root (`<cas_path>/outputs`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The file path for `key` (`<root>/<key>`), validating the key is a hex
    /// digest so a malicious or malformed key can never traverse the path
    /// (`..`/`/` are rejected).
    fn path(&self, key: &str) -> CompileResult<PathBuf> {
        if !key.bytes().all(|b| b.is_ascii_hexdigit()) || key.is_empty() {
            return Err(CompileError::CompileCacheOutputIo {
                detail: "compile-cache key is not a non-empty hex digest".to_owned(),
            });
        }
        Ok(self.root.join(key))
    }
}

impl CompileCacheOutput for DirCompileCacheOutput {
    fn read(&self, key: &str) -> CompileResult<Option<Vec<u8>>> {
        let path = self.path(key)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(CompileError::CompileCacheOutputIo {
                detail: format!("could not read the compile-cache output: {err}"),
            }),
        }
    }

    fn write(&self, key: &str, bytes: &[u8]) -> CompileResult<()> {
        let path = self.path(key)?;
        write_atomic(&path, bytes).map_err(|err| CompileError::CompileCacheOutputIo {
            detail: format!("could not write the compile-cache output: {err}"),
        })
    }
}

/// The sampled-verify policy (HM-61 A2): what fraction of cache hits to
/// re-compile fresh and byte-compare against the cached output. Sampling is
/// DETERMINISTIC by key hash ([`should_sample_verify`] — `hbr-fs::Digest`'s
/// BLAKE3 over the key, no wall-clock, no RNG, §C.3), so the same key always
/// samples the same way across runs and checkout roots (R0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompileCacheVerifyPolicy {
    /// The percent of cache hits to sample-verify (`0..=100`).
    sample_rate_percent: u8,
}

impl CompileCacheVerifyPolicy {
    /// `0%` — sample no hits (the honest default-off; the action trusts the
    /// compiler CAS without re-compiling).
    #[must_use]
    pub const fn off() -> Self {
        Self {
            sample_rate_percent: 0,
        }
    }

    /// `100%` — sample every hit (the canary / verification mode).
    #[must_use]
    pub const fn all() -> Self {
        Self {
            sample_rate_percent: 100,
        }
    }

    /// `percent`% — clamped to `0..=100`.
    #[must_use]
    pub const fn rate(percent: u8) -> Self {
        Self {
            sample_rate_percent: if percent > 100 { 100 } else { percent },
        }
    }

    /// The configured percent (`0..=100`).
    #[must_use]
    pub const fn sample_rate_percent(self) -> u8 {
        self.sample_rate_percent
    }
}

impl Default for CompileCacheVerifyPolicy {
    fn default() -> Self {
        Self::off()
    }
}

/// Decides whether a cache hit for `key` is sample-verified under `policy`
/// (HM-61 A2). The decision is DETERMINISTIC: the key is hashed with
/// `hbr-fs::Digest::of_bytes` (BLAKE3) and the first byte maps to `0..=99`;
/// the hit is sampled when that value is `< sample_rate_percent`. No
/// wall-clock, no RNG (§C.3) — the same key samples identically across runs
/// and checkout roots (R0), and `0%`/`100%` short-circuit without hashing.
#[must_use]
pub fn should_sample_verify(policy: &CompileCacheVerifyPolicy, key: &str) -> bool {
    if policy.sample_rate_percent() == 0 {
        return false;
    }
    if policy.sample_rate_percent() >= 100 {
        return true;
    }
    let bucket = u16::from(Digest::of_bytes(key.as_bytes()).as_bytes()[0]) % 100;
    bucket < u16::from(policy.sample_rate_percent())
}

/// The verdict of a sampled byte-identical verify (HM-61 A2): the cached
/// output bytes either matched a fresh compile or diverged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheVerifyVerdict {
    /// The cached bytes are byte-identical to a fresh compile.
    Verified,
    /// The cached bytes diverged from a fresh compile (a cache integrity
    /// failure; the fresh bytes replace the cached blob).
    Mismatch,
}

/// Compares the cached output bytes to a fresh compile's output bytes
/// (HM-61 A2) and returns the byte-identical verdict. The comparison is
/// exact (byte-for-byte); a single differing byte is a mismatch.
#[must_use]
pub fn verify_cache_hit(cached: &[u8], fresh: &[u8]) -> CacheVerifyVerdict {
    if cached == fresh {
        CacheVerifyVerdict::Verified
    } else {
        CacheVerifyVerdict::Mismatch
    }
}

/// Lowers a sampled-verify mismatch to the journaled `Event::Fallback`
/// (HM-61 A2): the cache served an output that diverged from a fresh
/// compile, so hobereau recompiles and overwrites the cached blob. The
/// `backend` is `llvm-cas` and the `reason` is the lowercase-verb,
/// no-absolute-path string (§8), mirroring [`compile_cache_fallback_event`].
#[must_use]
pub fn compile_cache_mismatch_event(action_id: &str, key: &str) -> Event {
    Event::Fallback {
        action_id: action_id.to_owned(),
        backend: "llvm-cas".to_owned(),
        reason: format!(
            "sampled verify mismatch: the cached compile output for {key} diverged from a fresh \
             compile, recompiling and overwriting the cached blob"
        ),
    }
}

/// The injectable fresh-compile closure (HM-61 A2): the real `ToolDriver`
/// invocation that re-compiles a file fresh (macOS, the T3 seam); tests
/// inject a closure returning known bytes. A production-crate `Arc<dyn Fn>`
/// (not a `hbr-fixtures` type) preserves the §5.4 rule that no production
/// crate depends on the test-support crate for the seam — the same posture
/// as [`CompileCacheProbeFn`].
pub type CompileCacheFreshFn = Arc<dyn Fn() -> CompileResult<Vec<u8>> + Send + Sync>;

/// The outcome of a sampled byte-identical verify (HM-61 A2): whether the
/// hit was sampled, and (if so) whether the cached bytes matched a fresh
/// compile. The `bytes` field is the output the action should use — the
/// cached bytes when not sampled or verified, the fresh bytes on a mismatch.
///
/// Derives `PartialEq` (not `Eq`): the `Mismatch` arm carries an [`Event`],
/// whose `ResourceSample` arm holds `f64` (not `Eq`).
#[derive(Clone, Debug, PartialEq)]
pub enum CompileCacheVerifyOutcome {
    /// The hit was not sampled (the policy rate skipped it); use the cached
    /// bytes.
    NotSampled {
        /// The cached output bytes (trusted without re-compiling).
        bytes: Vec<u8>,
    },
    /// The hit was sampled and the cached bytes are byte-identical to a
    /// fresh compile; use the cached bytes.
    Verified {
        /// The cached output bytes (verified against a fresh compile).
        bytes: Vec<u8>,
    },
    /// The hit was sampled and the cached bytes diverged from a fresh
    /// compile; use the fresh bytes and journal the [`Event::Fallback`].
    Mismatch {
        /// The fresh output bytes (the cache blob is overwritten with these).
        bytes: Vec<u8>,
        /// The journaled `Event::Fallback` for the mismatch.
        event: Event,
    },
}

/// Runs the sampled byte-identical verify for one cache hit (HM-61 A2). The
/// cached bytes are compared to a fresh compile (the `fresh_fn` edge) on a
/// sampled basis ([`should_sample_verify`]); a non-sampled hit returns the
/// cached bytes without re-compiling (the FENCE: a compile-cache hit
/// short-circuits the frontend invocation), and a sampled hit either verifies
/// or returns the fresh bytes plus the journaled mismatch event.
///
/// # Errors
///
/// Propagates the `fresh_fn` error when the fresh compile fails (the
/// existing `HBR-0606` tool-failed path; no new diagnostic).
pub fn compile_cache_verify(
    policy: &CompileCacheVerifyPolicy,
    action_id: &str,
    key: &str,
    cached_bytes: Vec<u8>,
    fresh_fn: &CompileCacheFreshFn,
) -> CompileResult<CompileCacheVerifyOutcome> {
    if !should_sample_verify(policy, key) {
        return Ok(CompileCacheVerifyOutcome::NotSampled {
            bytes: cached_bytes,
        });
    }
    let fresh = fresh_fn()?;
    if verify_cache_hit(&cached_bytes, &fresh) == CacheVerifyVerdict::Verified {
        Ok(CompileCacheVerifyOutcome::Verified {
            bytes: cached_bytes,
        })
    } else {
        Ok(CompileCacheVerifyOutcome::Mismatch {
            bytes: fresh,
            event: compile_cache_mismatch_event(action_id, key),
        })
    }
}

/// The outcome of a compile-cache lookup plumbed through the action (HM-61
/// A2): a hit (the store held the key) carrying the sampled-verify verdict,
/// or a miss (the store did not) carrying the fresh-compile bytes the action
/// just wrote. The `bytes` field is the output the action should use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileCacheLookupOutcome {
    /// The store held the key (a compile-cache hit). `sampled` and
    /// `verified` record the sampled-verify verdict; `bytes` is the output
    /// to use.
    Hit {
        /// The output bytes to use (cached when not sampled or verified,
        /// fresh on a mismatch).
        bytes: Vec<u8>,
        /// Whether the hit was sample-verified.
        sampled: bool,
        /// When `sampled`, whether the cached bytes matched a fresh compile.
        verified: bool,
    },
    /// The store did not hold the key (a compile-cache miss); the fresh
    /// compile ran and its bytes were written to the store.
    Miss {
        /// The fresh output bytes (now cached).
        bytes: Vec<u8>,
    },
}

/// The compile-cache lookup plumbed through the action (HM-61 A2): the entry
/// point the action's compile path calls. It reads the cached output from
/// `output` (the cache write/read seam); on a hit it sample-verifies via
/// [`compile_cache_verify`] (re-compiling fresh only when sampled — the FENCE
/// short-circuits the frontend otherwise), and on a sampled mismatch it
/// journals the `Event::Fallback` through `sink` and overwrites the cached
/// blob with the fresh bytes; on a miss it runs the fresh compile and writes
/// the bytes to the store.
///
/// This ties the real seams together: the [`CompileCacheOutput`] store
/// (filesystem I/O via `hbr-fs::write_atomic`), the [`CompileCacheFreshFn`]
/// fresh-compile edge (the real `ToolDriver` on macOS), the
/// [`CompileCacheVerifyPolicy`] sampling decision, and the [`EventSink`]
/// journal (the mismatch `Event::Fallback`).
///
/// # Errors
///
/// [`CompileError::CompileCacheOutputIo`] (`HBR-0631`) when the store cannot
/// be read or written; propagates the `fresh_fn` error when the fresh
/// compile fails (`HBR-0606`).
pub fn compile_cache_lookup(
    output: &dyn CompileCacheOutput,
    sink: &dyn EventSink,
    policy: &CompileCacheVerifyPolicy,
    action_id: &str,
    key: &str,
    fresh_fn: &CompileCacheFreshFn,
) -> CompileResult<CompileCacheLookupOutcome> {
    if let Some(cached) = output.read(key)? {
        let outcome = compile_cache_verify(policy, action_id, key, cached, fresh_fn)?;
        match outcome {
            CompileCacheVerifyOutcome::NotSampled { bytes } => Ok(CompileCacheLookupOutcome::Hit {
                bytes,
                sampled: false,
                verified: false,
            }),
            CompileCacheVerifyOutcome::Verified { bytes } => Ok(CompileCacheLookupOutcome::Hit {
                bytes,
                sampled: true,
                verified: true,
            }),
            CompileCacheVerifyOutcome::Mismatch { bytes, event } => {
                sink.emit(event);
                output.write(key, &bytes)?;
                Ok(CompileCacheLookupOutcome::Hit {
                    bytes,
                    sampled: true,
                    verified: false,
                })
            }
        }
    } else {
        let bytes = fresh_fn()?;
        output.write(key, &bytes)?;
        Ok(CompileCacheLookupOutcome::Miss { bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_probe_is_unsupported() {
        let probe = default_probe();
        assert_eq!(probe("any-fp"), CompileCacheCaps::unsupported());
    }

    #[test]
    fn cas_path_is_cache_root_llvmcas_toolchain_fingerprint() {
        let path = cas_path(Path::new("/tmp/cache"), "toolchain-fp-abc");
        assert_eq!(path, PathBuf::from("/tmp/cache/llvmcas/toolchain-fp-abc"));
    }

    #[test]
    fn probe_enables_when_supported_and_explicit_modules_on() {
        let input = CompileCacheProbeInput {
            caps: CompileCacheCaps::supported(),
            explicit_modules: true,
            cache_root: Path::new("/tmp/cache"),
            toolchain_fingerprint: "fp",
        };
        let verdict = compile_cache_probe(&input);
        assert_eq!(
            verdict,
            CompileCacheVerdict::Enable {
                cas_path: PathBuf::from("/tmp/cache/llvmcas/fp"),
                toolchain_fingerprint: "fp".to_owned(),
            }
        );
    }

    #[test]
    fn probe_disables_when_toolchain_unsupported() {
        let input = CompileCacheProbeInput {
            caps: CompileCacheCaps::unsupported(),
            explicit_modules: true,
            cache_root: Path::new("/tmp/cache"),
            toolchain_fingerprint: "fp",
        };
        assert_eq!(
            compile_cache_probe(&input),
            CompileCacheVerdict::Disable {
                reason: CompileCacheReason::ToolchainUnsupported,
            }
        );
    }

    #[test]
    fn probe_disables_when_explicit_modules_off() {
        let input = CompileCacheProbeInput {
            caps: CompileCacheCaps::supported(),
            explicit_modules: false,
            cache_root: Path::new("/tmp/cache"),
            toolchain_fingerprint: "fp",
        };
        assert_eq!(
            compile_cache_probe(&input),
            CompileCacheVerdict::Disable {
                reason: CompileCacheReason::ExplicitModulesOff,
            }
        );
    }

    #[test]
    fn probe_disables_with_toolchain_reason_when_both_fail() {
        let input = CompileCacheProbeInput {
            caps: CompileCacheCaps::unsupported(),
            explicit_modules: false,
            cache_root: Path::new("/tmp/cache"),
            toolchain_fingerprint: "fp",
        };
        assert_eq!(
            compile_cache_probe(&input),
            CompileCacheVerdict::Disable {
                reason: CompileCacheReason::ToolchainUnsupported,
            }
        );
    }

    #[test]
    fn reason_strings_start_with_a_lowercase_verb_and_carry_no_paths() {
        for reason in [
            CompileCacheReason::ToolchainUnsupported,
            CompileCacheReason::ExplicitModulesOff,
        ] {
            let text = reason.as_reason();
            let first = text.chars().next().expect("non-empty");
            assert!(
                first.is_lowercase(),
                "the fallback reason starts with a lowercase verb (§8): {text}"
            );
            assert!(
                !text.contains('/'),
                "no absolute paths in the reason (§8): {text}"
            );
        }
    }

    #[test]
    fn fallback_event_carries_the_llvm_cas_backend_and_reason() {
        let event = compile_cache_fallback_event("act-1", CompileCacheReason::ExplicitModulesOff);
        match event {
            Event::Fallback {
                action_id,
                backend,
                reason,
            } => {
                assert_eq!(action_id, "act-1");
                assert_eq!(backend, "llvm-cas");
                assert_eq!(reason, CompileCacheReason::ExplicitModulesOff.as_reason());
            }
            other => panic!("expected Fallback, got {other:?}"),
        }
    }

    #[test]
    fn require_compile_cache_returns_the_cas_path_when_enabled() {
        let verdict = CompileCacheVerdict::Enable {
            cas_path: PathBuf::from("/tmp/cache/llvmcas/fp"),
            toolchain_fingerprint: "fp".to_owned(),
        };
        assert_eq!(
            require_compile_cache(verdict).unwrap(),
            PathBuf::from("/tmp/cache/llvmcas/fp")
        );
    }

    #[test]
    fn require_compile_cache_fails_closed_when_disabled() {
        let verdict = CompileCacheVerdict::Disable {
            reason: CompileCacheReason::ToolchainUnsupported,
        };
        let err = require_compile_cache(verdict).unwrap_err();
        assert!(matches!(err, CompileError::CompileCacheUnavailable { .. }));
        assert_eq!(err.diagnostic().code().to_string(), "HBR-0629");
    }

    #[test]
    fn parse_remarks_extracts_per_file_hit_and_miss() {
        let text = "--- !<Passed>\nPass:               cache-compile-job\nName:               cache-hit\nDebugLoc:           { File: 'Sources/App/App.swift', Line: 1, Column: 1 }\n...\n--- !<Missed>\nPass:               cache-compile-job\nName:               cache-miss\nDebugLoc:           { File: 'Sources/App/Other.swift', Line: 4, Column: 1 }\n...\n";
        let remarks = parse_compile_cache_remarks(text).unwrap();
        assert_eq!(
            remarks,
            vec![
                CacheRemark {
                    file: "Sources/App/App.swift".to_owned(),
                    kind: CacheRemarkKind::Hit,
                },
                CacheRemark {
                    file: "Sources/App/Other.swift".to_owned(),
                    kind: CacheRemarkKind::Miss,
                },
            ]
        );
    }

    #[test]
    fn parse_remarks_ignores_other_passes() {
        let text = "--- !<Passed>\nPass:               sil-inliner\nName:               inlined\nDebugLoc:           { File: 'Sources/App/App.swift', Line: 1, Column: 1 }\n...\n";
        let remarks = parse_compile_cache_remarks(text).unwrap();
        assert_eq!(remarks, Vec::<CacheRemark>::new());
    }

    #[test]
    fn parse_remarks_fails_closed_when_a_cache_remark_has_no_file() {
        let text = "--- !<Missed>\nPass:               cache-compile-job\nName:               cache-miss\n...\n";
        let err = parse_compile_cache_remarks(text).unwrap_err();
        assert!(matches!(
            err,
            CompileError::CompileCacheRemarkInvalid { .. }
        ));
        assert_eq!(err.diagnostic().code().to_string(), "HBR-0630");
    }

    #[test]
    fn cache_remark_counts_aggregate_per_file() {
        let remarks = vec![
            CacheRemark {
                file: "a.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
            CacheRemark {
                file: "a.swift".to_owned(),
                kind: CacheRemarkKind::Miss,
            },
            CacheRemark {
                file: "b.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
        ];
        let counts = cache_remark_counts(&remarks);
        assert_eq!(counts["a.swift"], (1, 1));
        assert_eq!(counts["b.swift"], (1, 0));
    }

    #[test]
    fn emit_cache_remarks_emits_one_event_per_remark_sorted_by_file() {
        struct RecordSink {
            events: std::sync::Mutex<Vec<Event>>,
        }
        impl EventSink for RecordSink {
            fn emit(&self, event: Event) {
                self.events.lock().unwrap().push(event);
            }
        }
        let sink = RecordSink {
            events: std::sync::Mutex::new(Vec::new()),
        };
        let remarks = vec![
            CacheRemark {
                file: "b.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
            CacheRemark {
                file: "a.swift".to_owned(),
                kind: CacheRemarkKind::Miss,
            },
            CacheRemark {
                file: "a.swift".to_owned(),
                kind: CacheRemarkKind::Hit,
            },
        ];
        emit_cache_remarks(&sink, "act-1", &remarks);
        let events = sink.events.lock().unwrap();
        let files: Vec<(&String, &str)> = events
            .iter()
            .map(|e| match e {
                Event::CacheHit { key, .. } => (key, "hit"),
                Event::CacheMiss { key, .. } => (key, "miss"),
                other => panic!("unexpected event {other:?}"),
            })
            .collect();
        assert_eq!(
            files,
            vec![
                (&"a.swift".to_owned(), "hit"),
                (&"a.swift".to_owned(), "miss"),
                (&"b.swift".to_owned(), "hit"),
            ]
        );
    }

    #[test]
    fn verify_policy_off_all_rate_clamp_and_default() {
        assert_eq!(CompileCacheVerifyPolicy::off().sample_rate_percent(), 0);
        assert_eq!(CompileCacheVerifyPolicy::all().sample_rate_percent(), 100);
        assert_eq!(CompileCacheVerifyPolicy::rate(50).sample_rate_percent(), 50);
        assert_eq!(
            CompileCacheVerifyPolicy::rate(255).sample_rate_percent(),
            100,
            "rate clamps to 100"
        );
        assert_eq!(
            CompileCacheVerifyPolicy::default().sample_rate_percent(),
            0,
            "the default is honest default-off"
        );
    }

    #[test]
    fn dir_compile_cache_output_creates_the_outputs_root() {
        let dir =
            std::env::temp_dir().join(format!("hbr-compile-cache-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cas_path = dir.join("llvmcas").join("fp");
        let output = DirCompileCacheOutput::new(&cas_path).expect("the store opens");
        assert_eq!(output.root(), cas_path.join("outputs"));
        assert!(output.root().is_dir(), "the outputs root is created");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compile_cache_verify_not_sampled_returns_the_cached_bytes_without_fresh() {
        // The fresh closure would fail if called — the not-sampled path must
        // never invoke it.
        let fresh: CompileCacheFreshFn = Arc::new(|| {
            Err(CompileError::CompileCacheOutputIo {
                detail: "fresh called on a not-sampled hit".to_owned(),
            })
        });
        let outcome = compile_cache_verify(
            &CompileCacheVerifyPolicy::off(),
            "act-1",
            "ab",
            b"cached".to_vec(),
            &fresh,
        )
        .expect("the verify resolves");
        assert_eq!(
            outcome,
            CompileCacheVerifyOutcome::NotSampled {
                bytes: b"cached".to_vec(),
            }
        );
    }
}
