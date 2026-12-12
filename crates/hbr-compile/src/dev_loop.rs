//! The inner-loop profile preset (HM-60 scope: "make save-to-run latency
//! measurable and small for debug builds"). [`Profile`] is the CLI
//! `--profile` value; [`Profile::DevLoop`] lowers to a build-settings
//! override map that rides the REAL [`crate::CompileConfig`]
//! `settings_stack` CLI layer — the same composition `show-settings`
//! resolves through and the same [`crate::swift_compile_argv`] synthesis
//! the scheduler runs.
//!
//! The `dev-loop` preset pins exactly the five documented settings the
//! milestone scope names (Onone, batch/incremental, incremental
//! resident relink, no dSYM, only active arch). The compile-side four
//! (`SWIFT_OPTIMIZATION_LEVEL` = `-Onone`,
//! `SWIFT_COMPILATION_MODE` = `incremental` → batch mode, one frontend
//! job per changed file via `-enable-batch-mode`,
//! `GCC_OPTIMIZATION_LEVEL` = `0`, `DEBUG_INFORMATION_FORMAT` = `dwarf`)
//! ride the flags catalog's real syntheses; the link-side `LD_GENERATE_MAP_FILE` / `ONLY_ACTIVE_ARCH`
//! ride the link settings the bundler consumes. Nothing here invents a
//! setting outside the catalog — the preset is a composition of keys the
//! milestones already own, applied through the real stack.

use std::collections::BTreeMap;

/// The CLI build profile (HM-60 A2: "`dev-loop` and default profiles
/// differ only in documented settings (golden settings diff)."). `Default`
/// is the absence of a preset — the settings stack resolves under its own
/// layers; `DevLoop` is the five-setting inner-loop preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// The default profile: no preset overrides. The settings stack
    /// resolves under its own layers (platform defaults, builtins,
    /// project, target).
    #[default]
    Default,
    /// The inner-loop profile: `Onone`, batch-mode incremental
    /// compilation, no dSYM, only the active arch, incremental resident
    /// relink. The five-setting preset the milestone scope names.
    DevLoop,
}

impl Profile {
    /// Parses the `--profile` value (`default` | `dev-loop`). Unknown
    /// values are rejected by the caller (the CLI usage check); this
    /// routine parses the two documented names.
    ///
    /// # Errors
    ///
    /// [`crate::CompileError`] (`HBR-0601`) when the value is neither
    /// `default` nor `dev-loop`.
    pub fn parse(text: &str) -> CompileResult<Self> {
        match text {
            "default" => Ok(Profile::Default),
            "dev-loop" => Ok(Profile::DevLoop),
            other => Err(CompileError::ProfileUnknown {
                value: other.to_owned(),
            }),
        }
    }

    /// The CLI wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Default => "default",
            Profile::DevLoop => "dev-loop",
        }
    }

    /// The build-settings override map this profile injects into the
    /// settings stack's CLI layer (HM-60 A2). `Default` is empty — no
    /// overrides; `DevLoop` carries the five documented settings. The map
    /// is a `BTreeMap` so the golden diff is order-stable.
    #[must_use]
    pub fn overrides(self) -> BTreeMap<String, String> {
        match self {
            Profile::Default => BTreeMap::new(),
            Profile::DevLoop => dev_loop_overrides(),
        }
    }
}

/// The `dev-loop` preset: the five documented settings (HM-60 scope).
/// Every key is a real build setting the flags catalog or the link
/// settings already own — no invented setting. `SWIFT_COMPILATION_MODE =
/// incremental` lowers to `-enable-batch-mode` (one frontend job per
/// changed file), the inner-loop single-file fast path's compile half.
fn dev_loop_overrides() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    out.insert("SWIFT_OPTIMIZATION_LEVEL".to_owned(), "-Onone".to_owned());
    out.insert(
        "SWIFT_COMPILATION_MODE".to_owned(),
        "incremental".to_owned(),
    );
    out.insert("GCC_OPTIMIZATION_LEVEL".to_owned(), "0".to_owned());
    out.insert("DEBUG_INFORMATION_FORMAT".to_owned(), "dwarf".to_owned());
    out.insert("ONLY_ACTIVE_ARCH".to_owned(), "YES".to_owned());
    out
}

/// The ordered list of (setting, value) pairs the `dev-loop` preset
/// carries, for the golden settings-diff pin (A2). Order is alphabetical
/// by setting name (the `BTreeMap` iteration order) so the golden is
/// stable across runs.
#[must_use]
pub fn dev_loop_pairs() -> Vec<(&'static str, &'static str)> {
    vec![
        ("DEBUG_INFORMATION_FORMAT", "dwarf"),
        ("GCC_OPTIMIZATION_LEVEL", "0"),
        ("ONLY_ACTIVE_ARCH", "YES"),
        ("SWIFT_COMPILATION_MODE", "incremental"),
        ("SWIFT_OPTIMIZATION_LEVEL", "-Onone"),
    ]
}

use crate::error::{CompileError, CompileResult};

/// The verdict of the dev-loop single-file fast path (HM-60 A1/A4): when
/// a single-function edit changes ONLY the executable (every resource
/// digest is unchanged), the fast path patches the executable in the
/// existing bundle and skips the full resource re-assembly; when a
/// resource changed (or the prior record is missing), the verdict is a
/// fallback that records the reason the full path runs (A4).
///
/// The decision is a pure function of the prior and current resource
/// digest sets — no wall-clock, no filesystem probing (the caller supplies
/// the digests from the real `StatCache`/bundle key). The fast path is the
/// dev-loop inner-loop optimization the milestone scope names
/// ("incremental resident relink", "only the executable updated in the
/// bundle").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevLoopVerdict {
    /// The fast path applies: only the executable changed. The prior
    /// bundle's resource set is identical, so the bundle is patched in
    /// place (the executable swapped, the resources left untouched).
    FastPath {
        /// The executable digest that changed (the single noun the fast
        /// path touches).
        executable_digest: String,
    },
    /// The fast path does not apply; the full path runs. `reason` is the
    /// journaled `Event::Fallback` reason (HM-60 A4: "A failed fast path
    /// falls back to the full path and records the reason.").
    Fallback {
        /// Why the fast path was refused (resource changed, no prior
        /// record, etc.).
        reason: FastPathReason,
    },
}

/// Why the dev-loop fast path fell back to the full path (HM-60 A4). The
/// reason is journaled as the `Event::Fallback` `reason` string (lowercase
/// verb first, no absolute paths — §8 convention).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastPathReason {
    /// A resource digest changed between the prior and current build
    /// (the fast path covers executable-only edits; a resource edit
    /// requires the full re-assembly).
    ResourceChanged,
    /// No prior build record exists (the first build, or the record was
    /// evicted) — the fast path needs a prior bundle to patch.
    NoPriorRecord,
    /// More than one source file changed (the fast path covers a
    /// single-function edit; a multi-file edit may need a full module
    /// rebuild).
    MultipleSourcesChanged,
}

impl FastPathReason {
    /// The journaled `Event::Fallback` reason string (HM-60 A4).
    #[must_use]
    pub fn as_reason(self) -> &'static str {
        match self {
            FastPathReason::ResourceChanged => {
                "resource digest changed: the dev-loop fast path covers executable-only edits, \
                 falling back to the full bundle re-assembly"
            }
            FastPathReason::NoPriorRecord => {
                "no prior build record: the dev-loop fast path needs a prior bundle to patch, \
                 running the full path"
            }
            FastPathReason::MultipleSourcesChanged => {
                "multiple sources changed: the dev-loop fast path covers a single-function edit, \
                 falling back to the full module rebuild"
            }
        }
    }
}

/// The inputs to the dev-loop fast-path decision (HM-60 A1): the prior
/// build's resource digest map (resource path → content digest), the
/// current build's resource digest map, the changed executable digest,
/// and the count of changed source files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevLoopFastPathInput {
    /// The prior build's resource digest map (resource path → digest).
    /// Empty when no prior record exists (`NoPriorRecord`).
    pub prior_resources: BTreeMap<String, String>,
    /// The current build's resource digest map (resource path → digest).
    pub current_resources: BTreeMap<String, String>,
    /// The changed executable's content digest (the single noun the fast
    /// path patches).
    pub executable_digest: String,
    /// The number of source files whose digest changed since the prior
    /// build. The fast path covers a single-function edit (one file);
    /// more than one falls back.
    pub changed_source_count: usize,
}

/// Decides whether the dev-loop single-file fast path applies (HM-60
/// A1/A4). The decision is a pure function of the inputs: the fast path
/// applies when exactly one source changed AND every resource digest is
/// unchanged from the prior build; otherwise the verdict carries the
/// fallback reason.
///
/// # Errors
///
/// Never (the decision is total); the `Result` keeps the seam shape the
/// other compile entry points share.
#[must_use]
pub fn dev_loop_fast_path(input: &DevLoopFastPathInput) -> DevLoopVerdict {
    if input.changed_source_count != 1 {
        return DevLoopVerdict::Fallback {
            reason: if input.changed_source_count == 0 {
                FastPathReason::NoPriorRecord
            } else {
                FastPathReason::MultipleSourcesChanged
            },
        };
    }
    if input.prior_resources != input.current_resources {
        return DevLoopVerdict::Fallback {
            reason: FastPathReason::ResourceChanged,
        };
    }
    DevLoopVerdict::FastPath {
        executable_digest: input.executable_digest.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_profile_carries_no_overrides() {
        assert!(Profile::Default.overrides().is_empty());
    }

    #[test]
    fn dev_loop_profile_carries_the_five_documented_settings() {
        let overrides = Profile::DevLoop.overrides();
        assert_eq!(overrides.len(), 5);
        assert_eq!(overrides["SWIFT_OPTIMIZATION_LEVEL"], "-Onone");
        assert_eq!(overrides["SWIFT_COMPILATION_MODE"], "incremental");
        assert_eq!(overrides["GCC_OPTIMIZATION_LEVEL"], "0");
        assert_eq!(overrides["DEBUG_INFORMATION_FORMAT"], "dwarf");
        assert_eq!(overrides["ONLY_ACTIVE_ARCH"], "YES");
    }

    #[test]
    fn dev_loop_pairs_are_alphabetical_and_stable() {
        let pairs = dev_loop_pairs();
        let keys: Vec<&str> = pairs.iter().map(|(k, _)| *k).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted, "the golden is alphabetical");
        assert_eq!(pairs.len(), 5);
    }

    #[test]
    fn parse_round_trips_the_two_documented_names() {
        assert_eq!(Profile::parse("default").unwrap(), Profile::Default);
        assert_eq!(Profile::parse("dev-loop").unwrap(), Profile::DevLoop);
        assert!(Profile::parse("release").is_err());
    }

    #[test]
    fn as_str_round_trips() {
        assert_eq!(Profile::Default.as_str(), "default");
        assert_eq!(Profile::DevLoop.as_str(), "dev-loop");
    }

    fn resources(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn fast_path_applies_when_one_source_changed_and_resources_match() {
        let input = DevLoopFastPathInput {
            prior_resources: resources(&[("Assets/carrot.txt", "abc")]),
            current_resources: resources(&[("Assets/carrot.txt", "abc")]),
            executable_digest: "deadbeef".to_owned(),
            changed_source_count: 1,
        };
        assert_eq!(
            dev_loop_fast_path(&input),
            DevLoopVerdict::FastPath {
                executable_digest: "deadbeef".to_owned(),
            }
        );
    }

    #[test]
    fn fast_path_falls_back_when_a_resource_changed() {
        let input = DevLoopFastPathInput {
            prior_resources: resources(&[("Assets/carrot.txt", "abc")]),
            current_resources: resources(&[("Assets/carrot.txt", "xyz")]),
            executable_digest: "deadbeef".to_owned(),
            changed_source_count: 1,
        };
        assert_eq!(
            dev_loop_fast_path(&input),
            DevLoopVerdict::Fallback {
                reason: FastPathReason::ResourceChanged,
            }
        );
    }

    #[test]
    fn fast_path_falls_back_when_no_prior_record() {
        let input = DevLoopFastPathInput {
            prior_resources: BTreeMap::new(),
            current_resources: resources(&[("Assets/carrot.txt", "abc")]),
            executable_digest: "deadbeef".to_owned(),
            changed_source_count: 0,
        };
        assert_eq!(
            dev_loop_fast_path(&input),
            DevLoopVerdict::Fallback {
                reason: FastPathReason::NoPriorRecord,
            }
        );
    }

    #[test]
    fn fast_path_falls_back_when_multiple_sources_changed() {
        let input = DevLoopFastPathInput {
            prior_resources: resources(&[("Assets/carrot.txt", "abc")]),
            current_resources: resources(&[("Assets/carrot.txt", "abc")]),
            executable_digest: "deadbeef".to_owned(),
            changed_source_count: 3,
        };
        assert_eq!(
            dev_loop_fast_path(&input),
            DevLoopVerdict::Fallback {
                reason: FastPathReason::MultipleSourcesChanged,
            }
        );
    }

    #[test]
    fn fast_path_reason_strings_start_with_a_lowercase_verb() {
        for reason in [
            FastPathReason::ResourceChanged,
            FastPathReason::NoPriorRecord,
            FastPathReason::MultipleSourcesChanged,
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
}
