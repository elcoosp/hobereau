//! The `xtask` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1001`…`HBR-1005`, append-only registry `crates/hbr-diag/registry.toml`).
//!
//! The `xtask` diagnostic block is `10xx`, allocated when the crate was
//! introduced (HM-03). The v2 ROADMAP table A.5 lists no diagnostic block
//! for `xtask`; the allocation is reported in the PR drift section and the
//! registry header comment documents it.

use std::io;
use std::path::{Path, PathBuf};

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-1001`: milestone front matter is invalid.
    pub const FRONT_MATTER: u16 = 1001;
    /// `HBR-1002`: milestone dependency reference is invalid.
    pub const DEPENDENCY_REFERENCE: u16 = 1002;
    /// `HBR-1003`: milestone does not match the ROADMAP index.
    pub const INDEX_MISMATCH: u16 = 1003;
    /// `HBR-1004`: a gate command failed.
    pub const GATE_FAILED: u16 = 1004;
    /// `HBR-1005`: a repository file could not be read.
    pub const REPO_FILE: u16 = 1005;
}

/// Errors raised by the `xtask` commands. Every variant maps to a registered
/// HBR code via [`XtaskError::diagnostic`] (the §8 / A.10 convention).
#[derive(Debug, thiserror::Error)]
pub enum XtaskError {
    /// A milestone file's front matter is missing, unparsable, or incomplete.
    #[error("milestone front matter is invalid: {milestone}: {detail}")]
    FrontMatter {
        /// The milestone id or file stem (for example `HM-04`).
        milestone: String,
        /// What is wrong with the front matter.
        detail: String,
    },
    /// A milestone's `depends_on` references a missing file or a higher ID
    /// (dependencies must have lower IDs, ROADMAP section C.2).
    #[error("milestone dependency reference is invalid: {milestone} -> {dep}: {detail}")]
    DependencyReference {
        /// The milestone carrying the bad reference.
        milestone: String,
        /// The referenced dependency id.
        dep: String,
        /// Why the reference is invalid.
        detail: String,
    },
    /// A milestone disagrees with the ROADMAP B.2 index row (title, release,
    /// size, dependency set, or row order).
    #[error("milestone does not match the ROADMAP index: {milestone}: {detail}")]
    IndexMismatch {
        /// The milestone id.
        milestone: String,
        /// Which index field disagrees.
        detail: String,
    },
    /// A gate command exited non-zero (HM-03 A2: first failure stops the run).
    #[error("gate failed: {gate} exited {exit}")]
    GateFailed {
        /// The gate id (`G0`..`G7`).
        gate: &'static str,
        /// The non-zero exit status.
        exit: i32,
    },
    /// A repository file the checkers need could not be read.
    #[error("repository file unreadable: {path}")]
    RepoFile {
        /// The file that was being read.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A release-pipeline command exited non-zero (HM-32: the `cargo xtask
    /// release` steps build through the `hbr-exec` seam and a failed build,
    /// probe or clean rides this variant). Maps to the same registered code
    /// as [`XtaskError::GateFailed`] — a failed command — because HM-32's
    /// front matter allocates no diagnostic block and codes are never
    /// reused or renumbered.
    #[error("release step failed: {step} (exit {exit}): {detail}")]
    ReleaseStep {
        /// The step label (`build`, `clean`, `host-probe`).
        step: String,
        /// The command's exit status (`-1` when it never produced one).
        exit: i32,
        /// The step's stderr tail (capped) or the parse failure detail.
        detail: String,
    },
    /// A corpus-run step exited non-zero (HM-33: the `cargo xtask corpus`
    /// steps drive the real CLI build, verify and diff through the
    /// `hbr-exec` seam; a failed build, probe, verify or diff rides this
    /// variant). Maps to the same registered code as
    /// [`XtaskError::GateFailed`] — a failed command — because HM-33's
    /// front matter allocates no diagnostic block and codes are never
    /// reused or renumbered. A non-reproducible R0 attempt is never this
    /// variant: it is a verdict the caller renders.
    #[error("corpus step failed: {step} (exit {exit}): {detail}")]
    CorpusStep {
        /// The step label (`build`, `verify`, `diff`, `xcode-version`).
        step: String,
        /// The command's exit status (`-1` when it never produced one).
        exit: i32,
        /// The step's stderr tail (capped) or the parse failure detail.
        detail: String,
    },
    /// An oracle step failed (HM-39: the `cargo xtask oracle` steps drive
    /// the real `xcodebuild -showBuildSettings -json` capture and the
    /// model resolution through the `hbr-exec` seam; a failed probe,
    /// capture, stamp extraction or resolution rides this variant). Maps
    /// to the same registered code as [`XtaskError::GateFailed`] — a
    /// failed command — following the HM-32/HM-33 infra precedent: HM-39's
    /// front matter names the HBR-04xx block, but the model range
    /// `HBR-0409..0419` is exhausted and `0420..0499` belongs to
    /// `hbr-pbxproj`, so no new code is appended; the append-only registry
    /// stays untouched and the allocation question rides the PR drift
    /// section. A parity regression is never this variant: it is a
    /// verdict the caller renders.
    #[error("oracle step failed: {step} (exit {exit}): {detail}")]
    OracleStep {
        /// The step label (`xcode-version`, `capture`, `resolve`).
        step: String,
        /// The command's exit status (`-1` when it never produced one).
        exit: i32,
        /// The step's stderr tail (capped) or the parse failure detail.
        detail: String,
    },
    /// A bench step failed (HM-65: the `cargo xtask bench` commands and
    /// the docs-check claims validation). Maps to the same registered
    /// code as [`XtaskError::GateFailed`] — a failed command —
    /// following the HM-32/HM-33/HM-39 infra precedent: the xtask block
    /// owns only `HBR-1001..1005` (hbr-exec continues the range), so no
    /// new code is appended; the precise `HBR-27xx` diagnostic is the
    /// `hbr-bench` error folded into `detail`, and the allocation
    /// question rides the PR drift section. A regressed gate verdict is
    /// never this variant: it is a report the caller renders.
    #[error("bench step failed: {step} (exit {exit}): {detail}")]
    BenchStep {
        /// The step label (`claims`, `scenarios`, `gate`).
        step: String,
        /// The command's exit status (`-1` when it never produced one).
        exit: i32,
        /// The folded `hbr-bench` diagnostic detail.
        detail: String,
    },
    /// A docs-site step failed (HM-117: the `cargo xtask docs-site`
    /// steps — a stale generated page, a broken or unpinned link, a
    /// failing shell snippet). Maps to the same registered code as
    /// [`XtaskError::GateFailed`] — a failed command — following the
    /// HM-32/HM-33/HM-39/HM-65 infra precedent: HM-117's front matter
    /// allocates no diagnostic block (`none`) and codes are never
    /// reused, so no new code is appended; the allocation question rides
    /// the PR drift section.
    #[error("docs-site step failed: {step}: {detail}")]
    DocsSiteStep {
        /// The step label (`generate`, `check`, `links`, `snippets`).
        step: String,
        /// The failing page/snippet detail (path, link target or tail).
        detail: String,
    },
    /// A fuzz-program check failed (HM-118: the `cargo xtask fuzz-check`
    /// steps — a manifest that does not parse, a detected parser crate
    /// without a fuzz target, missing target assets, a declared limits
    /// test that does not quote the A2 pin, or a seed corpus that is
    /// missing, empty or not minimized; `replay` covers an unknown target
    /// or an unreadable seed). Maps to the same registered code as
    /// [`XtaskError::GateFailed`] — a failed check — following the
    /// HM-32/HM-33/HM-39/HM-65/HM-117 infra precedent: HM-118's front
    /// matter allocates no diagnostic block (`none`) and codes are never
    /// reused, so no new code is appended; the allocation question rides
    /// the PR drift section.
    #[error("fuzz check failed: {check}: {detail}")]
    Fuzz {
        /// The failing check (`manifest`, `coverage`, `target-assets`,
        /// `limits-test`, `corpora`, `replay`).
        check: String,
        /// What failed, with the offending target or crate named.
        detail: String,
    },
    /// A security-audit check failed (HM-123: the `cargo xtask
    /// security-check` repository checks — the threat-model matrix
    /// (`threat-model-schema`, `matrix`, `surfaces`), the supply-chain
    /// coverage (`vet`) and the release-artifact supply check
    /// (`release`)). Maps to the same registered code as
    /// [`XtaskError::GateFailed`] — a failed check — following the
    /// HM-32/HM-33/HM-39/HM-65/HM-117 infra precedent: HM-123's front
    /// matter allocates no diagnostic block (`none`) and codes are never
    /// reused or renumbered, so no new code is appended.
    #[error("security check failed: {check}: {detail}")]
    Security {
        /// The failing check (`threat-model-schema`, `matrix`,
        /// `surfaces`, `vet`, `release`).
        check: String,
        /// What failed, with the offending entry point, dependency or
        /// artifact named.
        detail: String,
    },
    /// An api-snapshot check failed (HM-125: the `cargo xtask api-gate`
    /// checks — a missing public-API snapshot, a stale snapshot (the
    /// current public API drifted from the checked-in
    /// `docs/api-snapshots/` listing), a refused `api-snapshot`
    /// regeneration, or a failing `cargo semver-checks` run). Maps to the
    /// same registered code as [`XtaskError::GateFailed`] — a failed
    /// check — following the HM-32/HM-33/HM-65/HM-117/HM-118/HM-123 infra
    /// precedent: HM-125's front matter allocates the `HBR-09xx` block to
    /// `hbr-cli`, the xtask `10xx` range is exhausted (`HBR-1006..`
    /// continues with `hbr-exec`) and codes are never reused or
    /// renumbered, so no new code is appended; the allocation question
    /// rides the PR drift section.
    #[error("api check failed: {check}: {detail}")]
    Api {
        /// The failing check (`api-gate`, `api-snapshot`).
        check: String,
        /// What failed, with the drifted crate and items named.
        detail: String,
    },
    /// A GA checklist check failed (HM-126: the `cargo xtask ga-check`
    /// checks — a gate missing from or misspelled in `docs/ga.toml`, an
    /// unmet gate (no verification record), an unfilled compat matrix,
    /// an unrunnable live check, a stale `docs/known-gaps.md` render, or
    /// a registry entry without its HBR code or workaround). Maps to the
    /// same registered code as [`XtaskError::GateFailed`] — a failed
    /// check — following the HM-32/HM-33/HM-65/HM-117/HM-118/HM-123/
    /// HM-125 infra precedent (no new code is appended; codes are never
    /// reused or renumbered).
    #[error("ga check failed: {check}: {detail}")]
    Ga {
        /// The failing check (`gates`, `compat`, `claims`, `schemas`,
        /// `audit`, `links`, `known-gaps`, `upgrade`).
        check: String,
        /// What failed, with the offending gate, entry or artifact named.
        detail: String,
    },
    /// A canary infra step failed (HM-127): a capture or baseline file is
    /// unreadable, the SDK-inventory probe returned nothing usable, or
    /// the report could not be written. Maps to the same registered code
    /// as [`XtaskError::GateFailed`] — a failed check — following the
    /// HM-32/HM-33/HM-65/HM-117/HM-118/HM-123/HM-125/HM-126 infra
    /// precedent (no new code is appended; codes are never reused or
    /// renumbered). Drift itself is never an error: the canary lane is
    /// report only, human triage.
    #[error("canary check failed: {check}: {detail}")]
    Canary {
        /// The failing step (`inputs`, `sdk-inventory`, `post`).
        check: String,
        /// What failed, with the offending path or probe named.
        detail: String,
    },
    /// An annual-cycle check failed (HM-128): the playbook inventory does
    /// not parse, a listed data file is missing or unreadable, its
    /// `sdk-stamp` marker is absent or unparsable, the stamp is older
    /// than the SDK version in use, or the corpus manifest does not
    /// validate. Maps to the same registered code as
    /// [`XtaskError::GateFailed`] — a failed check — following the
    /// HM-32/HM-33/HM-65/HM-117/HM-118/HM-123/HM-125/HM-126/HM-127 infra
    /// precedent: HM-128's front matter allocates no diagnostic block
    /// (`none`) and codes are never reused or renumbered, so no new code
    /// is appended; the allocation question rides the PR drift section.
    #[error("annual-cycle check failed: {check}: {detail}")]
    Wwdc {
        /// The failing check (`inventory`, `sdk-in-use`, `stale`).
        check: String,
        /// What failed, with the offending file or probe named.
        detail: String,
    },
}

/// The [`XtaskError::BenchStep`] diagnostic parts (HM-65), factored out
/// so the big `diagnostic` match stays under the line-count lint.
fn bench_step_parts(
    step: &str,
    exit: i32,
    detail: &str,
) -> (u16, String, &'static str, Vec<(&'static str, String)>) {
    (
        codes::GATE_FAILED,
        format!("bench step failed: {step} (exit {exit}): {detail}"),
        "inspect the folded hbr-bench diagnostic in the context; a missing \
         measurement runner or baseline refuses honestly (exit 2) and a \
         regressed verdict is a report — re-run the step where the pinned \
         runner lives and record the row first",
        vec![
            ("step", step.to_owned()),
            ("exit", exit.to_string()),
            ("detail", detail.to_owned()),
        ],
    )
}

impl XtaskError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry): `HBR-1001` front matter,
    /// `HBR-1002` dependency reference, `HBR-1003` index mismatch,
    /// `HBR-1004` gate failed (also the release-step, corpus-step,
    /// oracle-step, bench-step, docs-site-step, fuzz, security and api
    /// failures — HM-32, HM-33, HM-39, HM-65, HM-117, HM-118, HM-123 and
    /// HM-125 allocate no xtask diagnostic code of their own),
    /// `HBR-1005` repository file.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, context): (u16, String, &str, Vec<(&str, String)>) =
            match self {
                XtaskError::FrontMatter { milestone, detail } => (
                    codes::FRONT_MATTER,
                    format!("milestone front matter is invalid: {milestone}: {detail}"),
                    "fix the milestone file's YAML front matter; every field from ROADMAP \
                     section C.10 must be present and parsable",
                    vec![("milestone", milestone.clone()), ("detail", detail.clone())],
                ),
                XtaskError::DependencyReference {
                    milestone,
                    dep,
                    detail,
                } => (
                    codes::DEPENDENCY_REFERENCE,
                    format!(
                        "milestone dependency reference is invalid: {milestone} -> {dep}: {detail}"
                    ),
                    "reference an existing lower-ID milestone file in depends_on; IDs are \
                     execution order so dependencies always have lower IDs",
                    vec![
                        ("milestone", milestone.clone()),
                        ("dep", dep.clone()),
                        ("detail", detail.clone()),
                    ],
                ),
                XtaskError::IndexMismatch { milestone, detail } => (
                    codes::INDEX_MISMATCH,
                    format!("milestone does not match the ROADMAP index: {milestone}: {detail}"),
                    "reconcile the milestone front matter with its ROADMAP section B.2 row; \
                     the plan changes only through a docs milestone",
                    vec![("milestone", milestone.clone()), ("detail", detail.clone())],
                ),
                XtaskError::GateFailed { gate, exit } => (
                    codes::GATE_FAILED,
                    format!("gate failed: {gate} exited {exit}"),
                    "fix the reported gate failure and re-run cargo xtask gates; never merge \
                     red",
                    vec![("gate", (*gate).to_owned()), ("exit", exit.to_string())],
                ),
                XtaskError::RepoFile { path, source } => (
                    codes::REPO_FILE,
                    format!("repository file unreadable: {}", path.display()),
                    "run the command from a clean checkout of the repository",
                    vec![
                        ("path", path.display().to_string()),
                        ("source", source.to_string()),
                    ],
                ),
                XtaskError::ReleaseStep { step, exit, detail } => (
                    codes::GATE_FAILED,
                    format!("release step failed: {step} (exit {exit}): {detail}"),
                    "inspect the step's stderr in the diagnostic context; release builds are \
                     --locked so a lockfile drift fails fast, and re-run the failing step alone \
                     before the whole pipeline",
                    vec![
                        ("step", step.clone()),
                        ("exit", exit.to_string()),
                        ("detail", detail.clone()),
                    ],
                ),
                XtaskError::CorpusStep { step, exit, detail } => (
                    codes::GATE_FAILED,
                    format!("corpus step failed: {step} (exit {exit}): {detail}"),
                    "inspect the step's stderr in the diagnostic context; the corpus runs only \
                     on macOS CI (HM-33 A1), so re-run cargo xtask corpus run on a macOS runner \
                     and check the pinned manifest first",
                    vec![
                        ("step", step.clone()),
                        ("exit", exit.to_string()),
                        ("detail", detail.clone()),
                    ],
                ),
                XtaskError::OracleStep { step, exit, detail } => (
                    codes::GATE_FAILED,
                    format!("oracle step failed: {step} (exit {exit}): {detail}"),
                    "inspect the step's stderr in the diagnostic context; the capture needs \
                     the real xcodebuild, so re-run cargo xtask oracle refresh on a macOS \
                     runner and check the tuple manifest first",
                    vec![
                        ("step", step.clone()),
                        ("exit", exit.to_string()),
                        ("detail", detail.clone()),
                    ],
                ),
                XtaskError::BenchStep { step, exit, detail } => {
                    bench_step_parts(step, *exit, detail)
                }
                XtaskError::DocsSiteStep { step, detail } => (
                    codes::GATE_FAILED,
                    format!("docs-site step failed: {step}: {detail}"),
                    "fix the reported docs-site issue — regenerate stale pages with \
                     `cargo xtask docs-site generate`, pin the external link in \
                     docs/site/external-links.toml or repair the failing snippet, and \
                     re-run cargo xtask docs-site check",
                    vec![("step", step.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Fuzz { check, detail } => (
                    codes::GATE_FAILED,
                    format!("fuzz check failed: {check}: {detail}"),
                    "fix the reported fuzz-program issue — add the missing fuzz \
                     target (with its limits test quoting the HM-118 A2 pin and a \
                     minimized seed corpus), remove the stale manifest entry, or \
                     repair the declared asset, and re-run cargo xtask fuzz-check",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Security { check, detail } => (
                    codes::GATE_FAILED,
                    format!("security check failed: {check}: {detail}"),
                    "fix the reported audit issue — map the uncovered threat-model \
                     entry point to a real test or fuzz target, restore the lost \
                     scope surface, list the dependency in supply-chain/config.toml or \
                     audit it, or repair the release supply-chain wiring, then \
                     re-run cargo xtask security-check",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Api { check, detail } => (
                    codes::GATE_FAILED,
                    format!("api check failed: {check}: {detail}"),
                    "fix the reported api-gate issue — regenerate a stale snapshot \
                     with `cargo xtask api-snapshot` after reviewing the drift (a \
                     public-API change on a published crate is a release note), \
                     install cargo-public-api/cargo-semver-checks where the gate \
                     needs them, and re-run cargo xtask api-gate",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Ga { check, detail } => (
                    codes::GATE_FAILED,
                    format!("ga check failed: {check}: {detail}"),
                    "fix the reported ga-check issue — list the missing gate in \
                     docs/ga.toml with its verification record, fill the compat \
                     matrix, regenerate the known-gaps list with \
                     `cargo xtask ga-gaps`, or repair the failing live check the \
                     report names, then re-run cargo xtask ga-check",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Canary { check, detail } => (
                    codes::GATE_FAILED,
                    format!("canary check failed: {check}: {detail}"),
                    "fix the reported canary issue — repair the unreadable capture \
                     or baseline file, run the SDK-inventory probe where \
                     `xcodebuild -showsdks` answers, or check the report output \
                     directory is writable, then re-run the canary; drift itself \
                     is a report, never an error",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
                XtaskError::Wwdc { check, detail } => (
                    codes::GATE_FAILED,
                    format!("annual-cycle check failed: {check}: {detail}"),
                    "fix the reported annual-cycle issue — repair the playbook's \
                     cycle-files inventory, run the version probe where \
                     `xcodebuild -version` answers, validate the file's content \
                     against that SDK and raise its sdk-stamp, or fix the corpus \
                     manifest, then re-run cargo xtask wwdc-cycle",
                    vec![("check", check.clone()), ("detail", detail.clone())],
                ),
            };
        let mut diagnostic =
            Diagnostic::new(Code::new(code), message, remediation).with_context("origin", "xtask");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `xtask` results.
pub type XtaskResult<T> = Result<T, XtaskError>;

pub(crate) fn io_repo(path: &Path, source: io::Error) -> XtaskError {
    XtaskError::RepoFile {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(XtaskError, &str); 14] = [
            (
                XtaskError::FrontMatter {
                    milestone: "HM-04".to_owned(),
                    detail: "missing key".to_owned(),
                },
                "HBR-1001",
            ),
            (
                XtaskError::DependencyReference {
                    milestone: "HM-04".to_owned(),
                    dep: "HM-05".to_owned(),
                    detail: "higher id".to_owned(),
                },
                "HBR-1002",
            ),
            (
                XtaskError::IndexMismatch {
                    milestone: "HM-04".to_owned(),
                    detail: "title".to_owned(),
                },
                "HBR-1003",
            ),
            (
                XtaskError::GateFailed {
                    gate: "G1",
                    exit: 101,
                },
                "HBR-1004",
            ),
            (
                XtaskError::RepoFile {
                    path: PathBuf::from("ROADMAP.md"),
                    source: io::Error::other("x"),
                },
                "HBR-1005",
            ),
            (
                XtaskError::ReleaseStep {
                    step: "build".to_owned(),
                    exit: 101,
                    detail: "lockfile drift".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::CorpusStep {
                    step: "verify".to_owned(),
                    exit: 101,
                    detail: "verify crashed".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::OracleStep {
                    step: "capture".to_owned(),
                    exit: 101,
                    detail: "the capture output is not the settings JSON".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Fuzz {
                    check: "coverage".to_owned(),
                    detail: "parser crates without a fuzz target: hbr-demo".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Security {
                    check: "matrix".to_owned(),
                    detail: "the entry point demo maps to no test or fuzz target".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Api {
                    check: "api-gate".to_owned(),
                    detail: "public-API snapshot stale for hbr-cli".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Ga {
                    check: "gates".to_owned(),
                    detail: "the GA checklist does not list gate G7".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Canary {
                    check: "inputs".to_owned(),
                    detail: "the settings captures dir is unreadable".to_owned(),
                },
                "HBR-1004",
            ),
            (
                XtaskError::Wwdc {
                    check: "stale".to_owned(),
                    detail: "crates/hbr-dist/src/preflight_rules.toml is stamped \
                             26.2 but the SDK in use is 26.3"
                        .to_owned(),
                },
                "HBR-1004",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
            assert!(
                !error.diagnostic().remediation().is_empty(),
                "remediation present for {code}"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("xtask")
            );
        }
    }
}
