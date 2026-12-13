//! File-granular incremental Swift — the delegate decision layer (HM-46).
//!
//! The policy setting is `compile.swift.incremental` with the two
//! documented values `driver` and `primary-files`
//! (milestones/HM-46.md scope: "Setting compile.swift.incremental = driver
//! | primary-files"). Per the spike ADR
//! (`docs/adr/0020-s11-swiftdeps-incremental.md`) hobereau **delegates**
//! the per-file cascade to swift-driver: the module's single driver
//! invocation gains `-incremental`, the per-source `.swiftdeps` files the
//! output file map already names become declared outputs captured into the
//! CAS payload, and hobereau verifies only the prior state's **container
//! stamp** — the `DEPS` magic — because the container format is, per
//! swift's own `docs/Driver.md`, "fragile and opaque; it is not guaranteed
//! to remain stable across compiler versions", and "Currently Swift does
//! not provide any way to report tasks to be compiled out to some other
//! build system". Everything beyond the stamp — version records, the
//! graph, the cascade — belongs to swift-driver.
//!
//! The recorded real container the T2 suites flow through the precheck,
//! the argv and the capture is `fixtures/swiftdeps/main.swiftdeps` (see
//! its PROVENANCE.md for the source and the tool version stamp).

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{CompileError, CompileResult};

/// The `.swiftdeps` container magic: the recorded real containers (and
/// swift-driver's own test fixtures) begin with these bytes. hobereau
/// reads the stamp and nothing beyond it (ADR-0020).
const SWIFTDEPS_MAGIC: &[u8; 4] = b"DEPS";

/// The `compile.swift.incremental` policy (HM-46 scope). `Off` is the
/// default: the synthesis, the key and the payload are exactly the
/// pre-HM-46 ones, so no golden or key churns when the setting is absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwiftIncremental {
    /// The setting is absent (or set to nothing): no incremental
    /// compilation, no state capture.
    #[default]
    Off,
    /// Delegate the per-file cascade to swift-driver: `-incremental` on
    /// the module's single driver invocation, a hermetic state dir (the
    /// output-file-map's `.swiftdeps` paths under `build/<module>/`), the
    /// state captured to the CAS after each build. The shipped mode
    /// (ADR-0020).
    Driver,
    /// Orchestrate `swift-frontend -primary-file` jobs from parsed
    /// `.swiftdeps`. REFUSED at plan time with `HBR-0624`: ADR-0020
    /// closed the scope (fragile/opaque container, no task-report API,
    /// host paths embedded in the graph). The value parses — the setting's
    /// documented surface names it — but planning refuses it (P2: never
    /// silently accepted, never silently downgraded).
    PrimaryFiles,
}

impl SwiftIncremental {
    /// The canonical config value (`driver | primary-files`; `Off` has no
    /// config spelling — it is the absence of the key).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            SwiftIncremental::Off => "off",
            SwiftIncremental::Driver => "driver",
            SwiftIncremental::PrimaryFiles => "primary-files",
        }
    }

    /// Parses the config value. Unknown values fail closed with
    /// `HBR-0627` naming the documented set.
    ///
    /// # Errors
    ///
    /// [`CompileError::IncrementalModeUnknown`] for anything but
    /// `driver` / `primary-files`.
    pub fn parse(text: &str) -> CompileResult<Self> {
        match text {
            "driver" => Ok(SwiftIncremental::Driver),
            "primary-files" => Ok(SwiftIncremental::PrimaryFiles),
            other => Err(CompileError::IncrementalModeUnknown {
                detail: other.to_owned(),
            }),
        }
    }
}

/// What the module's driver job gets for this build (the decision
/// [`incremental_decision`] returns).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SwiftIncrementalDecision {
    /// Policy off: the pre-HM-46 job, no state capture, no journal entry.
    Off,
    /// Delegate: `-incremental` rides the argv and the per-source
    /// `.swiftdeps` state files are declared outputs (captured to the CAS
    /// payload).
    Delegate,
    /// The full module rebuild without `-incremental`, with the registry
    /// code and the rendered reason to journal through
    /// `Event::Fallback` (HM-46 A3; the ADR-0020 whole-module
    /// incompatibility journals `HBR-0626` the same way).
    Fallback {
        /// The registered code (`HBR-0625` / `HBR-0626`).
        code: &'static str,
        /// The human-readable reason (names the unreadable container or
        /// the incompatibility).
        reason: String,
    },
}

/// The per-source `.swiftdeps` state paths for one module, in the source
/// order given (the output file map's `swiftdeps` entries:
/// `build/<module>/<stem>.swiftdeps` — the same layout
/// [`crate::filemap::output_file_map`] renders). These are the hermetic
/// state dir's files: repo-relative, a pure function of the source list.
#[must_use]
pub fn swiftdeps_paths(module_name: &str, sources: &[String]) -> Vec<String> {
    swiftdeps_paths_in(&format!("build/{module_name}"), sources)
}

/// The prefix-aware `.swiftdeps` paths (HM-71 A2): the same layout under
/// `module_dir` (`build/<platform>/<module>`), matching the per-platform
/// output-file map the planner renders.
#[must_use]
pub fn swiftdeps_paths_in(module_dir: &str, sources: &[String]) -> Vec<String> {
    sources
        .iter()
        .map(|source| {
            let stem = source.trim_end_matches(".swift");
            format!("{module_dir}/{stem}.swiftdeps")
        })
        .collect()
}

/// Verifies the `.swiftdeps` container stamp: the bytes must carry the
/// `DEPS` magic. hobereau reads nothing beyond the stamp (ADR-0020) — the
/// graph itself stays swift-driver's property.
///
/// # Errors
///
/// [`CompileError::IncrementalStateUnreadable`] (`HBR-0625`) when the
/// bytes are too short or carry a foreign magic.
pub fn check_swiftdeps_stamp(bytes: &[u8]) -> CompileResult<()> {
    if bytes.len() < SWIFTDEPS_MAGIC.len() || &bytes[..SWIFTDEPS_MAGIC.len()] != SWIFTDEPS_MAGIC {
        return Err(CompileError::IncrementalStateUnreadable {
            detail: format!(
                "the container does not carry the DEPS stamp ({} bytes)",
                bytes.len()
            ),
        });
    }
    Ok(())
}

/// Decides what the module's driver job gets under the policy.
///
/// - [`SwiftIncremental::Off`] → [`SwiftIncrementalDecision::Off`].
/// - [`SwiftIncremental::PrimaryFiles`] → `Err` (`HBR-0624`, the ADR-0020
///   refusal).
/// - [`SwiftIncremental::Driver`] under a whole-module compilation mode →
///   fallback (`HBR-0626`): swift's `docs/Driver.md` — "Incremental builds
///   don't mix with whole-module builds" — so the job plans without the
///   flag and journals the reason instead of emitting a pair the driver
///   would ignore.
/// - [`SwiftIncremental::Driver`] otherwise: every PRIOR state file that
///   exists must read back as a `DEPS` container; the first failure
///   → fallback (`HBR-0625`, the reason names the file — HM-46 A3's
///   "A dependency-graph read failure falls back to a full module rebuild
///   and journals the reason"). An empty state dir is a cold start, not a
///   failure: the driver cold-starts its own state.
///
/// # Errors
///
/// [`CompileError::IncrementalPrimaryFilesUnsupported`] for the refused
/// mode.
pub(crate) fn incremental_decision(
    incremental: SwiftIncremental,
    settings: &BTreeMap<String, String>,
    root: &Path,
    module_name: &str,
    sources: &[String],
) -> CompileResult<SwiftIncrementalDecision> {
    match incremental {
        SwiftIncremental::Off => Ok(SwiftIncrementalDecision::Off),
        SwiftIncremental::PrimaryFiles => Err(CompileError::IncrementalPrimaryFilesUnsupported {
            detail: "the .swiftdeps container is fragile and opaque and swift-driver owns \
                         the cascade (ADR-0020, spike S11)"
                .to_owned(),
        }),
        SwiftIncremental::Driver => {
            // The whole-module incompatibility (ADR-0020; swift
            // docs/Driver.md). The mode check mirrors the catalog's
            // `SWIFT_COMPILATION_MODE` read (`-wmo` site).
            if settings.get("SWIFT_COMPILATION_MODE").map(String::as_str) == Some("wholemodule") {
                return Ok(SwiftIncrementalDecision::Fallback {
                    code: "HBR-0626",
                    reason: "incremental builds do not mix with whole-module builds; the \
                             module rebuilds whole (HBR-0626)"
                        .to_owned(),
                });
            }
            for path in swiftdeps_paths(module_name, sources) {
                let full = root.join(&path);
                let Ok(bytes) = std::fs::read(&full) else {
                    // Absent prior state is a cold start — the driver
                    // writes its own first state; not a read failure.
                    continue;
                };
                if let Err(error) = check_swiftdeps_stamp(&bytes) {
                    return Ok(SwiftIncrementalDecision::Fallback {
                        code: "HBR-0625",
                        reason: format!("{path}: {error}"),
                    });
                }
            }
            Ok(SwiftIncrementalDecision::Delegate)
        }
    }
}
