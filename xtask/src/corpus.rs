//! The HM-33 pinned corpus (`cargo xtask corpus`): the manifest of pinned
//! corpus entries, the macOS-CI-only R0 run over the `SwiftPM` sample and
//! the claims-ledger stub that records every attempt.
//!
//! HM-33 A1: "The corpus runs only on macOS CI and never on session
//! gates." — enforced in code: the run probes the host through the same
//! runner seam the release pipeline uses and refuses on any non-macOS
//! host before doing entry work ([`run`] returns a refusal verdict, the
//! `corpus run` command exits with the usage code). The T3 tier runs the
//! real corpus on the nightly macOS workflow
//! (`.github/workflows/macos.yml`); session gates carry neither the
//! corpus feature nor `-- --ignored`.
//!
//! HM-33 A2: "Every corpus entry pins a commit SHA and a tool-version
//! expectation; unpinned entries fail manifest validation." — enforced by
//! [`parse_manifest`]/[`validate_entries`] over `corpus/manifest.toml`.
//!
//! HM-33 A3: "R0 on the real toolchain for the `SwiftPM` sample passes, or
//! the job reports the differing artifacts' diff." — the run drives the
//! real `hobereau verify` command over the pinned `SwiftPM` sample through
//! the [`hbr_exec`] seam; on a regression it appends a ledger row per
//! attempt (the recorded retry policy) and writes the
//! differing-artifacts report (`corpus-diff-<entry>.json`) the workflow
//! uploads.
//!
//! Every process spawn rides the [`hbr_exec`] seam (HM-07 A1): the
//! [`Runner`] alias is the one execution point — the [`hbr_exec::RealDriver`]
//! in production and on macOS CI, a scripted fake in T2 tests.
//!
//! Failure mapping (HM-33 allocates no diagnostic block, following the
//! HM-32 pattern): infrastructure failures reuse the existing `xtask`
//! codes — a failed step is [`XtaskError::CorpusStep`] (shares
//! `HBR-1004`), an unreadable or unpinned manifest is
//! [`XtaskError::FrontMatter`] (the manifest-field analogue). A
//! non-reproducible R0 attempt is never an error: it is a
//! [`CorpusVerdict`]/[`EntryVerdict`] the caller turns into an exit code.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_exec::{ToolRequest, ToolResponse};
use serde::{Deserialize, Serialize};

use crate::error::{XtaskError, XtaskResult, io_repo};
use crate::release::Runner;

/// The manifest schema this module validates (`corpus-manifest-v1`).
pub const MANIFEST_SCHEMA: &str = "corpus-manifest-v1";

/// The checked-in manifest path (the `run`/`validate` default).
pub const DEFAULT_MANIFEST: &str = "corpus/manifest.toml";

/// The claims-ledger stub path (the `run` default; the workflow uploads
/// it as the `corpus-ledger` artifact).
pub const DEFAULT_LEDGER: &str = "corpus/ledger.jsonl";

/// The recorded retry policy (the scope's "retry policy recorded" item
/// and the manifest header): one automatic retry per entry — a
/// non-reproducible attempt runs a second attempt, and every attempt
/// appends one ledger row.
pub const DEFAULT_ATTEMPTS: usize = 2;

/// The A1 refusal reason: quoted from the milestone so the code and the
/// plan cannot drift apart silently.
pub const A1_REFUSAL_REASON: &str =
    "The corpus runs only on macOS CI and never on session gates (HM-33 A1).";

/// The only entry kind HM-33 runs (unknown kinds fail validation — P2:
/// unknown input is a typed refusal, never silently skipped).
const KINDS: [&str; 1] = ["swiftpm-app"];

/// The entry sources (an unknown source fails validation the same way).
const SOURCES: [&str; 2] = ["workspace", "external"];

/// The repo-relative binary path convention of a built target (the HM-30
/// pipeline layout the sample builds into).
const BINARY_DIR: &str = "build/bin";

/// The repo-relative bundle path convention of a built target.
const BUNDLE_SUFFIX: &str = ".app";

/// The state-relative staging directory the differing-artifacts diff
/// copies the mirror artifact into (inside the entry root, `.hobereau/`
/// is hobereau's own state tree).
const DIFF_STAGING: &str = ".hobereau/tmp/corpus-diff";

/// One validated corpus entry of `corpus/manifest.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CorpusEntry {
    /// The unique stable label (`hello-macos`).
    pub id: String,
    /// The entry kind (`swiftpm-app`).
    pub kind: String,
    /// `workspace` (an in-repo fixture) or `external` (a git URL).
    pub source: String,
    /// The workspace-relative fixture path (workspace) or the https git
    /// URL (external).
    pub repo: String,
    /// The pinned 40-hex lowercase commit SHA (A2).
    pub commit: String,
    /// The entry's recorded license.
    pub license: String,
    /// The pinned tool-version expectation (A2).
    pub tool_expectation: String,
}

#[derive(Deserialize)]
struct ManifestFile {
    schema: String,
    #[serde(default)]
    entry: Vec<EntryRaw>,
}

#[derive(Deserialize)]
struct EntryRaw {
    id: String,
    kind: String,
    source: String,
    repo: String,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    tool_expectation: Option<String>,
}

/// The manifest-validation failure: the registered front-matter code with
/// the manifest path in the milestone slot (the HM-32 precedent for
/// non-milestone manifests).
fn manifest_error(detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: String::from(DEFAULT_MANIFEST),
        detail,
    }
}

/// `true` when the text is exactly 40 lowercase hex characters (the A2
/// commit-SHA pin shape).
fn is_pinned_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .chars()
            .all(|character| character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
}

/// Parses and validates the manifest text: the schema header must match
/// [`MANIFEST_SCHEMA`], and every entry must carry the full pin set
/// (A2) — a unique non-empty id, a known kind and source, a pinned
/// 40-hex commit SHA, a license and a tool-version expectation. An
/// unpinned entry fails with a diagnostic naming the entry.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable manifest, a foreign
/// schema or any unpinned entry (A2).
pub fn parse_manifest(text: &str) -> XtaskResult<Vec<CorpusEntry>> {
    let file: ManifestFile = toml::from_str(text)
        .map_err(|detail| manifest_error(format!("the manifest is not valid TOML: {detail}")))?;
    if file.schema != MANIFEST_SCHEMA {
        return Err(manifest_error(format!(
            "schema {:?} is not {:?}",
            file.schema, MANIFEST_SCHEMA
        )));
    }
    let mut entries: Vec<CorpusEntry> = Vec::with_capacity(file.entry.len());
    let mut seen: Vec<&str> = Vec::with_capacity(file.entry.len());
    for raw in &file.entry {
        if raw.id.trim().is_empty() {
            return Err(manifest_error(String::from("an entry carries no id")));
        }
        if seen.contains(&raw.id.as_str()) {
            return Err(manifest_error(format!("duplicate entry id {}", raw.id)));
        }
        seen.push(raw.id.as_str());
        if !KINDS.contains(&raw.kind.as_str()) {
            return Err(manifest_error(format!(
                "entry {} has unknown kind {:?} (known: {KINDS:?})",
                raw.id, raw.kind
            )));
        }
        if !SOURCES.contains(&raw.source.as_str()) {
            return Err(manifest_error(format!(
                "entry {} has unknown source {:?} (known: {SOURCES:?})",
                raw.id, raw.source
            )));
        }
        if raw.repo.trim().is_empty() {
            return Err(manifest_error(format!("entry {} carries no repo", raw.id)));
        }
        if raw.source == "external" && !raw.repo.starts_with("https://") {
            return Err(manifest_error(format!(
                "entry {} is external but its repo is not an https URL",
                raw.id
            )));
        }
        let Some(commit) = raw.commit.as_deref().filter(|commit| !commit.is_empty()) else {
            return Err(manifest_error(format!(
                "entry {} is unpinned: no commit SHA (A2)",
                raw.id
            )));
        };
        if !is_pinned_sha(commit) {
            return Err(manifest_error(format!(
                "entry {} is unpinned: its commit SHA is not 40 lowercase hex characters (A2)",
                raw.id
            )));
        }
        let Some(license) = raw
            .license
            .as_deref()
            .filter(|license| !license.trim().is_empty())
        else {
            return Err(manifest_error(format!(
                "entry {} carries no license",
                raw.id
            )));
        };
        let Some(expectation) = raw
            .tool_expectation
            .as_deref()
            .filter(|expectation| !expectation.trim().is_empty())
        else {
            return Err(manifest_error(format!(
                "entry {} is unpinned: no tool-version expectation (A2)",
                raw.id
            )));
        };
        entries.push(CorpusEntry {
            id: raw.id.clone(),
            kind: raw.kind.clone(),
            source: raw.source.clone(),
            repo: raw.repo.clone(),
            commit: commit.to_owned(),
            license: license.to_owned(),
            tool_expectation: expectation.to_owned(),
        });
    }
    Ok(entries)
}

/// Validates the workspace-side facts of the entries: a workspace entry's
/// `repo` must be an existing fixture directory with the kind's markers
/// (`Package.swift` and `hobereau.toml` for a `swiftpm-app`).
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] naming the entry when a workspace fixture
/// is missing or incomplete.
pub fn validate_entries(entries: &[CorpusEntry], root: &Path) -> XtaskResult<()> {
    for entry in entries {
        if entry.source != "workspace" {
            continue;
        }
        let fixture = root.join(&entry.repo);
        if !fixture.is_dir() {
            return Err(manifest_error(format!(
                "entry {} points at workspace repo {} which does not exist",
                entry.id, entry.repo
            )));
        }
        if entry.kind == "swiftpm-app"
            && (!fixture.join("Package.swift").is_file()
                || !fixture.join("hobereau.toml").is_file())
        {
            return Err(manifest_error(format!(
                "entry {} is a swiftpm-app but {} carries no Package.swift and hobereau.toml",
                entry.id, entry.repo
            )));
        }
    }
    Ok(())
}

/// Loads, parses and validates the manifest at `manifest` (or the
/// [`DEFAULT_MANIFEST`] path under `root`).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest cannot be read,
/// [`XtaskError::FrontMatter`] when it does not validate (A2).
pub fn load_manifest(root: &Path, manifest: Option<&Path>) -> XtaskResult<Vec<CorpusEntry>> {
    let path = manifest.map_or_else(|| root.join(DEFAULT_MANIFEST), Path::to_path_buf);
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let entries = parse_manifest(&text)?;
    validate_entries(&entries, root)?;
    Ok(entries)
}

/// One claims-ledger row (the HM-33 stub; HM-65 `hbr-bench` owns the real
/// ledger). The row is deterministic NDJSON — no wall clock, no absolute
/// paths (P1) — so runs are comparable and golden-pinnable: the entry, its
/// pinned commit, the probed host, the recorded Xcode version, the
/// attempt number, the R0 verdict and the differing targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerRow {
    /// The corpus entry id.
    pub entry: String,
    /// The entry's pinned commit SHA.
    pub commit: String,
    /// The probed host triple (`rustc -vV`).
    pub host: String,
    /// The recorded Xcode version (`xcodebuild -version`; the risk
    /// table's mitigation — every result carries the toolchain identity),
    /// `unavailable` when the probe found none.
    pub xcode_version: String,
    /// The 1-based attempt number (the recorded retry policy).
    pub attempt: usize,
    /// The R0 verdict of this attempt.
    pub reproducible: bool,
    /// The differing targets of this attempt (empty when reproducible).
    pub differing: Vec<String>,
    /// The claim the row records (`r0-<kind>` for HM-33's runs).
    pub claim: String,
}

/// Renders one ledger row as a single NDJSON line (embedded newlines and
/// quotes are JSON-escaped; field order is the declaration order).
#[must_use]
pub fn ledger_row_json(row: &LedgerRow) -> String {
    serde_json::to_string(row).unwrap_or_else(|_| String::from("{}"))
}

/// Appends one row to the NDJSON ledger at `path`, creating the parent
/// directory; returns the written line.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the ledger cannot be written.
pub fn append_ledger(path: &Path, row: &LedgerRow) -> XtaskResult<String> {
    let line = ledger_row_json(row);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| io_repo(parent, source))?;
    }
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|source| io_repo(path, source))?;
        writeln!(file, "{line}").map_err(|source| io_repo(path, source))?;
    }
    Ok(line)
}

/// Reads the ledger back (skipping empty lines); the rows parse in file
/// order.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the ledger cannot be read,
/// [`XtaskError::FrontMatter`] when a line is not a ledger row.
pub fn read_ledger(path: &Path) -> XtaskResult<Vec<LedgerRow>> {
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: LedgerRow = serde_json::from_str(line).map_err(|detail| {
            manifest_error(format!("ledger line {} is not a row: {detail}", index + 1))
        })?;
        rows.push(row);
    }
    Ok(rows)
}

/// One entry's run evidence: the final attempt's verdict with the raw
/// `hobereau verify` JSON embedded and, on a regression, the differing-
/// artifacts report the job uploads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryVerdict {
    /// The corpus entry id.
    pub id: String,
    /// The entry's pinned commit SHA.
    pub commit: String,
    /// The final attempt number (`1` on a first-attempt pass, `2` when
    /// the recorded retry ran).
    pub attempt: usize,
    /// The attempt budget (the recorded retry policy).
    pub attempts: usize,
    /// The final R0 verdict.
    pub reproducible: bool,
    /// The final differing targets (empty when reproducible).
    pub differing: Vec<String>,
    /// The raw `hobereau verify` verdict JSON of the final attempt.
    pub verify: serde_json::Value,
    /// The differing-artifacts report path (empty when R0 passed).
    pub diff_report: String,
}

/// The corpus-run verdict: the refusal state (A1), the per-entry evidence
/// (A3) and the ledger rows the run appended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CorpusVerdict {
    /// The command label (`corpus-run`).
    pub command: String,
    /// The probed host triple.
    pub host: String,
    /// `true` when the run refused (a non-macOS host, A1): no entry work,
    /// no ledger writes.
    pub refused: bool,
    /// The refusal reason (empty when not refused).
    pub refusal_reason: String,
    /// How many entries actually ran (0 on a refusal).
    pub entries_checked: usize,
    /// The overall R0 verdict (`false` when refused or any entry
    /// regressed).
    pub reproducible: bool,
    /// The ledger path the rows were appended to (empty on a refusal).
    pub ledger: String,
    /// Every ledger row the run appended, in order.
    pub rows: Vec<LedgerRow>,
    /// The per-entry evidence.
    pub entries: Vec<EntryVerdict>,
}

/// Runs one spawn through the seam; a non-zero exit (or a spawn failure)
/// is an [`XtaskError::CorpusStep`] carrying the stderr tail.
fn run_step(
    step: &'static str,
    argv: &[String],
    root: &Path,
    runner: Runner<'_>,
) -> XtaskResult<ToolResponse> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let request = ToolRequest {
        argv: argv.to_vec(),
        env,
        cwd: PathBuf::from(root),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: format!("corpus-{step}"),
    };
    let response = runner(&request).map_err(|diagnostic| XtaskError::CorpusStep {
        step: step.to_owned(),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    })?;
    if response.exit != 0 {
        let stderr = String::from_utf8_lossy(&response.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(200)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(XtaskError::CorpusStep {
            step: step.to_owned(),
            exit: response.exit,
            detail: tail.trim_end().to_owned(),
        });
    }
    Ok(response)
}

/// Probes and returns the host tool versions the risk table requires
/// every result to carry: the Xcode identity (`xcodebuild -version`),
/// `unavailable` when the probe finds none (honest recording).
fn record_xcode_version(root: &Path, runner: Runner<'_>) -> String {
    let argv = vec![String::from("xcodebuild"), String::from("-version")];
    match run_step("xcode-version", &argv, root, runner) {
        Ok(response) => String::from_utf8_lossy(&response.stdout).trim().to_owned(),
        Err(_) => String::from("unavailable"),
    }
}

/// Ensures the `hobereau` release binary exists (`cargo build --release
/// --locked --package hbr-cli`) and returns its absolute path.
///
/// # Errors
///
/// [`XtaskError::CorpusStep`] when the build fails.
fn ensure_cli_binary(root: &Path, runner: Runner<'_>) -> XtaskResult<PathBuf> {
    let argv = vec![
        String::from("cargo"),
        String::from("build"),
        String::from("--release"),
        String::from("--locked"),
        String::from("--package"),
        String::from("hbr-cli"),
    ];
    run_step("build", &argv, root, runner)?;
    Ok(root.join("target/release/hobereau"))
}

/// The verify evidence of one attempt: the raw JSON and the extracted
/// verdict fields.
struct VerifyEvidence {
    verify: serde_json::Value,
    reproducible: bool,
    differing: Vec<String>,
}

/// Spawns the real `hobereau verify` over the entry (`--repo <fixture>
/// verify --json`) and parses the one-final-JSON verdict. `verify` exits
/// `1` on an R0 regression while still printing the verdict — both `0`
/// and `1` carry parsable evidence; anything else is infrastructure.
///
/// # Errors
///
/// [`XtaskError::CorpusStep`] when the spawn fails or its output is not
/// the verify verdict.
fn run_verify(
    entry_root: &str,
    binary: &Path,
    root: &Path,
    runner: Runner<'_>,
) -> XtaskResult<VerifyEvidence> {
    let argv = vec![
        binary.display().to_string(),
        String::from("verify"),
        String::from("--repo"),
        entry_root.to_owned(),
        String::from("--json"),
    ];
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let request = ToolRequest {
        argv,
        env,
        cwd: PathBuf::from(root),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: String::from("corpus-verify"),
    };
    let response = runner(&request).map_err(|diagnostic| XtaskError::CorpusStep {
        step: String::from("verify"),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    })?;
    if response.exit != 0 && response.exit != 1 {
        return Err(XtaskError::CorpusStep {
            step: String::from("verify"),
            exit: response.exit,
            detail: format!("verify exited {} without a verdict", response.exit),
        });
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    let verify: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|detail| XtaskError::CorpusStep {
            step: String::from("verify"),
            exit: response.exit,
            detail: format!("the verify output is not a verdict: {detail}"),
        })?;
    let reproducible = response.exit == 0 && verify["reproducible"].as_bool().unwrap_or(false);
    let differing = verify["differing"]
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(ToOwned::to_owned))
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    Ok(VerifyEvidence {
        verify,
        reproducible,
        differing,
    })
}

/// Copies one artifact (a file or a directory tree) from `source` to
/// `destination`; a missing source fails honestly (the caller falls back
/// to the digest-only report).
fn copy_artifact(source: &Path, destination: &Path) -> std::io::Result<()> {
    if source.is_file() {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return std::fs::copy(source, destination).map(|_| ());
    }
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.path().is_dir() {
            copy_artifact(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// One differing artifact's report entry: which target, which side (the
/// binary or the bundle), both digests and — when the real `hobereau
/// diff` ran across the roots — its JSON diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ArtifactDiff {
    /// The differing target's name.
    target: String,
    /// `binary-diff`, `bundle-diff` or `digest-only` (the cross-root copy
    /// or the diff spawn failed honestly).
    kind: String,
    /// The root-side artifact digest.
    root_digest: String,
    /// The mirror-side artifact digest.
    mirror_digest: String,
    /// The `hobereau diff` verdict JSON (null on the digest-only path).
    diff: serde_json::Value,
}

/// Builds the differing-artifacts report (A3's "or the job reports the
/// differing artifacts' diff"): for every differing target, both digests
/// and, when both artifacts exist, the real `hobereau diff` verdict over
/// the mirror artifact staged inside the entry root. The report is
/// written next to the ledger (`corpus-diff-<entry>.json`) and returned
/// serialized.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the report cannot be written. Diff and
/// copy failures never abort the report: the artifact falls back to the
/// digest-only entry.
fn write_diff_report(
    entry: &CorpusEntry,
    verify: &serde_json::Value,
    differing: &[String],
    binary: &Path,
    root: &Path,
    ledger_path: &Path,
    runner: Runner<'_>,
) -> XtaskResult<(PathBuf, String)> {
    let entry_root = root.join(&entry.repo);
    let mirror_root = PathBuf::from(verify["mirror"].as_str().unwrap_or_default());
    let mut artifacts: Vec<ArtifactDiff> = Vec::with_capacity(differing.len());
    for target in differing {
        let target_json = verify["targets"]
            .as_array()
            .and_then(|targets| {
                targets
                    .iter()
                    .find(|target_json| target_json["name"].as_str() == Some(target.as_str()))
            })
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"name": target}));
        let binary_differs = target_json["digest"].as_str().is_some_and(|digest| {
            target_json["mirror_digest"]
                .as_str()
                .is_some_and(|mirror| mirror != digest)
        });
        // The artifact pair: the binary (`build/bin/<target>`) when the
        // binary digests differ, else the bundle (`build/<target>.app`).
        let (kind, relative, staged_name) = if binary_differs {
            (
                "binary-diff",
                format!("{BINARY_DIR}/{target}"),
                target.clone(),
            )
        } else {
            (
                "bundle-diff",
                format!("build/{target}{BUNDLE_SUFFIX}"),
                format!("{target}{BUNDLE_SUFFIX}"),
            )
        };
        let mirror_artifact = mirror_root.join(&relative);
        let staged_relative = format!("{DIFF_STAGING}/{staged_name}");
        let staged = entry_root.join(&staged_relative);
        let mut diff_value = serde_json::Value::Null;
        let mut kind = kind.to_owned();
        if copy_artifact(&mirror_artifact, &staged).is_ok() {
            let argv = vec![
                binary.display().to_string(),
                String::from("diff"),
                relative.clone(),
                staged_relative,
                String::from("--repo"),
                entry.repo.clone(),
                String::from("--json"),
            ];
            match run_step("diff", &argv, root, runner) {
                Ok(response) => {
                    let stdout = String::from_utf8_lossy(&response.stdout);
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
                        diff_value = value;
                    }
                }
                Err(_) => {
                    kind = String::from("digest-only");
                }
            }
        } else {
            kind = String::from("digest-only");
        }
        artifacts.push(ArtifactDiff {
            target: target.clone(),
            kind,
            root_digest: target_json["digest"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            mirror_digest: target_json["mirror_digest"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            diff: diff_value,
        });
    }
    let report = serde_json::json!({
        "command": "corpus-diff",
        "entry": entry.id,
        "repo": entry.repo,
        "differing": differing,
        "artifacts": artifacts,
        "verify": verify,
    });
    let path = ledger_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("corpus-diff-{}.json", entry.id));
    let text = serde_json::to_string_pretty(&report).unwrap_or_else(|_| String::from("{}"));
    std::fs::write(&path, format!("{text}\n")).map_err(|source| io_repo(&path, source))?;
    Ok((path, text))
}

/// The corpus run (HM-33 scope "xtask corpus run"): validate the pinned
/// manifest (A2), refuse on any non-macOS host (A1), then run the real
/// `hobereau verify` (the R0 double-build) over every `swiftpm-app`
/// entry through the runner seam, recording the Xcode identity, a ledger
/// row per attempt (the recorded retry policy: [`DEFAULT_ATTEMPTS`]) and
/// — on a regression — the differing-artifacts report (A3).
///
/// The A1 refusal is a verdict, not an error: the caller renders it and
/// exits with the usage code; no entry work happens and no ledger is
/// touched.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest or the ledger cannot be
/// read or written, [`XtaskError::FrontMatter`] when the manifest does
/// not validate (A2), [`XtaskError::CorpusStep`] when a build, probe,
/// verify or diff spawn fails.
pub fn run(
    root: &Path,
    manifest: Option<&Path>,
    ledger: Option<&Path>,
    attempts: usize,
    runner: Runner<'_>,
) -> XtaskResult<CorpusVerdict> {
    let attempts = attempts.max(1);
    let entries = load_manifest(root, manifest)?;
    let host = crate::release::host_triple(root, runner)?;
    if !host.ends_with("-apple-darwin") {
        return Ok(CorpusVerdict {
            command: String::from("corpus-run"),
            host,
            refused: true,
            refusal_reason: String::from(A1_REFUSAL_REASON),
            entries_checked: 0,
            reproducible: false,
            ledger: String::new(),
            rows: Vec::new(),
            entries: Vec::new(),
        });
    }
    let ledger_path = ledger.map_or_else(|| root.join(DEFAULT_LEDGER), Path::to_path_buf);
    let xcode_version = record_xcode_version(root, runner);
    let binary = ensure_cli_binary(root, runner)?;
    let mut rows: Vec<LedgerRow> = Vec::new();
    let mut entry_verdicts: Vec<EntryVerdict> = Vec::new();
    let mut reproducible = true;
    for entry in &entries {
        let mut final_evidence: Option<VerifyEvidence> = None;
        let mut final_attempt = 1usize;
        for attempt in 1..=attempts {
            let evidence = run_verify(&entry.repo, &binary, root, runner)?;
            let row = LedgerRow {
                entry: entry.id.clone(),
                commit: entry.commit.clone(),
                host: host.clone(),
                xcode_version: xcode_version.clone(),
                attempt,
                reproducible: evidence.reproducible,
                differing: evidence.differing.clone(),
                claim: format!("r0-{}", entry.kind),
            };
            append_ledger(&ledger_path, &row)?;
            rows.push(row);
            final_attempt = attempt;
            final_evidence = Some(evidence);
            if final_evidence
                .as_ref()
                .is_some_and(|evidence| evidence.reproducible)
            {
                break;
            }
        }
        let Some(evidence) = final_evidence else {
            unreachable!("at least one attempt runs per entry");
        };
        reproducible = reproducible && evidence.reproducible;
        let mut diff_report = String::new();
        if !evidence.reproducible {
            let (path, _text) = write_diff_report(
                entry,
                &evidence.verify,
                &evidence.differing,
                &binary,
                root,
                &ledger_path,
                runner,
            )?;
            diff_report = path.display().to_string();
        }
        entry_verdicts.push(EntryVerdict {
            id: entry.id.clone(),
            commit: entry.commit.clone(),
            attempt: final_attempt,
            attempts,
            reproducible: evidence.reproducible,
            differing: evidence.differing.clone(),
            verify: evidence.verify,
            diff_report,
        });
    }
    Ok(CorpusVerdict {
        command: String::from("corpus-run"),
        host,
        refused: false,
        refusal_reason: String::new(),
        entries_checked: entries.len(),
        reproducible,
        ledger: ledger_path.display().to_string(),
        rows,
        entries: entry_verdicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_pin_shape_rejects_short_uppercase_and_non_hex() {
        assert!(is_pinned_sha("a4a233d2e52f0c05a7b308f88b45f1cb48d137e7"));
        assert!(!is_pinned_sha("abc1234"), "short");
        assert!(
            !is_pinned_sha("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
            "uppercase"
        );
        assert!(
            !is_pinned_sha("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
            "non-hex"
        );
    }

    #[test]
    fn ledger_rows_round_trip_through_their_ndjson_shape() {
        let row = LedgerRow {
            entry: String::from("hello-macos"),
            commit: String::from("a4a233d2e52f0c05a7b308f88b45f1cb48d137e7"),
            host: String::from("aarch64-apple-darwin"),
            xcode_version: String::from("Xcode 99.0\nBuild version 99F1000"),
            attempt: 2,
            reproducible: false,
            differing: vec![String::from("HelloApp")],
            claim: String::from("r0-swiftpm-app"),
        };
        let line = ledger_row_json(&row);
        assert!(!line.contains('\n'), "one NDJSON line");
        let parsed: LedgerRow = serde_json::from_str(&line).expect("the row parses back");
        assert_eq!(parsed, row);
        // Field order is the declaration order (deterministic rendering).
        assert!(line.starts_with("{\"entry\":"));
    }

    #[test]
    fn unpinned_entries_fail_with_the_a2_diagnostic() {
        let missing_commit = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \"x\"\nkind = \
                              \"swiftpm-app\"\nsource = \"external\"\nrepo = \
                              \"https://example.invalid/x\"\nlicense = \"MIT\"\ntool_expectation \
                              = \"swift >= 5.9\"\n";
        let error = parse_manifest(missing_commit).expect_err("unpinned commit fails");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("entry x is unpinned: no commit SHA"),
            "the diagnostic names the pin: {}",
            error.diagnostic().message()
        );
    }
}
