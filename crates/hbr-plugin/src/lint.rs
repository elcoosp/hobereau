//! Lint and format as cached actions (HM-115).
//!
//! The named linters — `SwiftLint`, `swift-format`, `clang-format` and
//! `clang-tidy` — run as first-class graph actions over the sanctioned
//! [`hbr_exec::ToolDriver`] seam (§5.4): the argv surfaces are the real
//! tools' documented invocations, every action keys in the A.6
//! [`hbr_cas::Domain::Lint`] over the **tool digest, the config digest
//! and the file digest** (A1), the reporter output parses fail-closed
//! into [`Diagnostic`]s with spans (A2, [`crate::lint_report`]), and
//! `fmt --write` applies the formatter's corrected bytes with the atomic
//! write before re-linting (A3). No linter is bundled (the FENCE): the
//! binaries resolve on the host, their digests gate every spawn the way
//! the plugin pin does.
//!
//! The changed-files-since-base consult runs the real `git diff
//! --name-only` surface through the same driver seam; the findings feed
//! the real `hbr_tui::ratchet` warnings-baseline machinery (HM-105's
//! seam — the reuse the Scope line names).

use std::path::{Path, PathBuf};

use hbr_cas::{Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::{Digest, PathToken};
use hbr_graph::{Action, ActionId, ActionInput, ActionKind, ActionOutput, ExecCtx, OutputSlot};
use hbr_trust::SandboxPolicy;

use crate::error::{PluginError, PluginResult};
use crate::lint_report::lint_report_value;

/// The wall-clock budget for one lint tool spawn (a hung linter kills
/// its process group at the deadline, the `HBR-1007` upstream).
const LINT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The named linters of HM-115's scope line (the verbatim quote lives in
/// the pin comments of `tests/hm115_pins.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LintTool {
    /// Realm's `SwiftLint` (`swiftlint lint --reporter json`).
    SwiftLint,
    /// swiftlang's swift-format (`swift-format lint` / `format`).
    SwiftFormat,
    /// LLVM's clang-format (`--dry-run --Werror` checks, stdout format).
    ClangFormat,
    /// LLVM's clang-tidy (`--config-file` runs, stdout findings).
    ClangTidy,
}

impl LintTool {
    /// Parses a tool's canonical word.
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] for a word outside the four
    /// documented tools.
    pub fn parse(word: &str) -> PluginResult<Self> {
        match word {
            "swiftlint" => Ok(LintTool::SwiftLint),
            "swift-format" => Ok(LintTool::SwiftFormat),
            "clang-format" => Ok(LintTool::ClangFormat),
            "clang-tidy" => Ok(LintTool::ClangTidy),
            other => Err(PluginError::ManifestInvalid {
                detail: format!(
                    "unknown lint tool {other:?}; the documented tools are swiftlint, \
                     swift-format, clang-format and clang-tidy"
                ),
            }),
        }
    }

    /// The tool's canonical word (the `argv[0]` spelling).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            LintTool::SwiftLint => "swiftlint",
            LintTool::SwiftFormat => "swift-format",
            LintTool::ClangFormat => "clang-format",
            LintTool::ClangTidy => "clang-tidy",
        }
    }

    /// The real lint invocation: the tool's documented argv over the
    /// config path (rendered as given — the caller resolves it
    /// root-relative) and the repo-relative file tokens.
    ///
    /// - `SwiftLint` lints with the JSON reporter so the report parses.
    /// - swift-format lints over its `--configuration` file.
    /// - clang-format checks with `--dry-run --Werror` (the findings
    ///   ride stderr as clang-style diagnostic lines).
    /// - clang-tidy lints over its `--config-file`.
    #[must_use]
    pub fn lint_argv(&self, config: &str, files: &[&str]) -> Vec<String> {
        let mut argv = match self {
            LintTool::SwiftLint => {
                vec![
                    "swiftlint".to_owned(),
                    "lint".to_owned(),
                    "--config".to_owned(),
                    config.to_owned(),
                    "--reporter".to_owned(),
                    "json".to_owned(),
                ]
            }
            LintTool::SwiftFormat => {
                vec![
                    "swift-format".to_owned(),
                    "lint".to_owned(),
                    "--configuration".to_owned(),
                    config.to_owned(),
                ]
            }
            LintTool::ClangFormat => {
                vec![
                    "clang-format".to_owned(),
                    format!("--style=file:{config}"),
                    "--dry-run".to_owned(),
                    "--Werror".to_owned(),
                ]
            }
            LintTool::ClangTidy => {
                vec![
                    "clang-tidy".to_owned(),
                    "--config-file".to_owned(),
                    config.to_owned(),
                ]
            }
        };
        argv.extend(files.iter().map(ToString::to_string));
        argv
    }

    /// The real fmt invocation for the formatters — the corrected source
    /// rides stdout (swift-format `format`, clang-format's default) — or
    /// [`None`] for the tools that are not formatters (the fence A3's
    /// fmt mode refuses before any spawn).
    #[must_use]
    pub fn fmt_argv(&self, config: &str, file: &str) -> Option<Vec<String>> {
        match self {
            LintTool::SwiftFormat => Some(vec![
                "swift-format".to_owned(),
                "format".to_owned(),
                "--configuration".to_owned(),
                config.to_owned(),
                file.to_owned(),
            ]),
            LintTool::ClangFormat => Some(vec![
                "clang-format".to_owned(),
                format!("--style=file:{config}"),
                file.to_owned(),
            ]),
            LintTool::SwiftLint | LintTool::ClangTidy => None,
        }
    }

    /// Whether the tool is a formatter (the fmt mode's fence).
    #[must_use]
    pub fn is_formatter(self) -> bool {
        matches!(self, LintTool::SwiftFormat | LintTool::ClangFormat)
    }
}

/// One lint run's specification: the tool, its resolved binary (hashed
/// at key time and re-hashed before every spawn) and its config file
/// (hashed at key time — A1's config digest slot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintSpec {
    /// The lint tool.
    pub tool: LintTool,
    /// The resolved tool binary (absolute or worktree-relative).
    pub tool_path: PathBuf,
    /// The lint config file (absolute or worktree-relative).
    pub config: PathBuf,
}

impl LintSpec {
    /// The config path as the argv renders it: worktree-relative when
    /// the config lives under `root`, absolute otherwise (the argv is
    /// cwd-relative by construction, and no absolute path is ever keyed
    /// when the config lives in the worktree).
    #[must_use]
    pub fn config_display(&self, root: &Path) -> String {
        self.config
            .strip_prefix(root)
            .unwrap_or(&self.config)
            .display()
            .to_string()
    }
}

/// One file's lint report: the tool, the linted token and the parsed
/// findings ([`Diagnostic`]s with spans; warnings carry the ratchet
/// keys, errors are failures).
#[derive(Clone, Debug)]
pub struct LintReport {
    /// The tool the report came from.
    pub tool: LintTool,
    /// The linted file, repo-relative.
    pub file: PathToken,
    /// The parsed findings, in reporter order.
    pub findings: Vec<Diagnostic>,
}

/// Lints each file through the real tool argv over the driver seam (one
/// invocation per file — the same per-file granularity the graph actions
/// cache at), parses the reporter output fail-closed, and returns one
/// report per file with the findings attributed to that file.
///
/// This is the uncached face of the capability ([`LintAction`] is the
/// cached graph face; both parse with the same parsers).
///
/// # Errors
///
/// [`PluginError::LintToolUnresolved`] when the tool binary does not
/// hash, [`PluginError::LintSourceUnreadable`] when a linted file is
/// missing, [`PluginError::LintToolRunFailed`] when a run fails with no
/// reporter document on the output stream, [`PluginError::
/// LintReportInvalid`] when the reporter output breaks its schema.
pub fn run_lint(
    driver: &dyn ToolDriver,
    spec: &LintSpec,
    root: &Path,
    files: &[PathToken],
) -> PluginResult<Vec<LintReport>> {
    let config_display = spec.config_display(root);
    let mut reports = Vec::with_capacity(files.len());
    for file in files {
        let findings = lint_once(driver, spec, root, file, &config_display)?;
        reports.push(LintReport {
            tool: spec.tool,
            file: file.clone(),
            findings,
        });
    }
    Ok(reports)
}

/// The tool binary's digest — the A1 key slot and the pre-spawn gate.
///
/// # Errors
///
/// [`PluginError::LintToolUnresolved`] when the binary does not read.
fn tool_digest(spec: &LintSpec) -> PluginResult<Digest> {
    Digest::of_file(&spec.tool_path).map_err(|error| PluginError::LintToolUnresolved {
        detail: format!("{}: {error}", spec.tool_path.display()),
    })
}

/// One file's lint run through the driver seam: real argv, sandboxed by
/// the trust profile (reads: config + file; writes: none), reporter
/// output parsed fail-closed and attributed to the requested file.
///
/// # Errors
///
/// The run and schema refusals [`run_lint`] documents.
fn lint_once(
    driver: &dyn ToolDriver,
    spec: &LintSpec,
    root: &Path,
    file: &PathToken,
    config_display: &str,
) -> PluginResult<Vec<Diagnostic>> {
    tool_digest(spec)?;
    let argv = spec.tool.lint_argv(config_display, &[file.as_str()]);
    let argv = lint_policy(spec, root, file)?.wrap_argv(&argv, root);
    let response = spawn_lint(driver, &argv, root)?;
    let stream = match spec.tool {
        // SwiftLint prints its JSON report on stdout; the clang-style
        // tools print their diagnostic lines on stderr.
        LintTool::SwiftLint => ParseStream::Json,
        LintTool::SwiftFormat | LintTool::ClangFormat | LintTool::ClangTidy => ParseStream::Lines,
    };
    parse_report_output(spec.tool, &response, stream)
        .map(|findings| attribute_to_file(findings, file))
}

/// Which stream the reporter document rides (`SwiftLint` prints its JSON
/// report on stdout; the clang-style tools print their diagnostic lines
/// on stderr).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseStream {
    /// The stdout bytes are the JSON report document.
    Json,
    /// The stderr bytes are the diagnostic-line report document.
    Lines,
}

/// Parses the response's reporter stream with the run-failure
/// distinction: a parseable report is the product (whatever the exit —
/// `SwiftLint` exits non-zero when error-severity findings exist), a
/// failure with NO document on the stream is a run failure, and a
/// schema break on a present document refuses closed.
///
/// # Errors
///
/// [`PluginError::LintToolRunFailed`] / [`PluginError::LintReportInvalid`].
fn parse_report_output(
    tool: LintTool,
    response: &ToolResponse,
    stream: ParseStream,
) -> PluginResult<Vec<Diagnostic>> {
    let (raw, other) = match stream {
        ParseStream::Json => (&response.stdout, &response.stderr),
        ParseStream::Lines => (&response.stderr, &response.stdout),
    };
    let parsed = match stream {
        ParseStream::Json => crate::lint_report::parse_swiftlint_report(raw),
        ParseStream::Lines => crate::lint_report::parse_lines_report(raw, tool),
    };
    match parsed {
        Ok(findings) => Ok(findings),
        Err(error) => {
            if response.exit != 0 && raw.is_empty() {
                // No report document and a failed exit: the run itself
                // failed (a config error, a crash) — the stderr tail is
                // the evidence.
                Err(PluginError::LintToolRunFailed {
                    tool: tool.as_str().to_owned(),
                    exit: response.exit,
                    detail: String::from_utf8_lossy(other)
                        .lines()
                        .next_back()
                        .unwrap_or("no output captured")
                        .to_owned(),
                })
            } else {
                Err(error)
            }
        }
    }
}

/// Keeps only the findings the reporter attributed to `file` (the tool
/// was invoked with exactly one path, so a foreign path in the report is
/// the tool's own multi-file output — the per-file report never claims
/// another file's finding).
fn attribute_to_file(findings: Vec<Diagnostic>, file: &PathToken) -> Vec<Diagnostic> {
    findings
        .into_iter()
        .filter(|finding| {
            finding
                .labels()
                .first()
                .is_none_or(|label| label.span.file == file.as_str())
        })
        .collect()
}

/// The lint run's sandbox profile (HM-52 posture): reads are the config
/// and the linted file (both worktree-relative), writes are none (lint
/// never writes the worktree).
///
/// # Errors
///
/// [`PluginError::ManifestInvalid`] when the config does not live under
/// the worktree (the profile declares repo-relative reads only) or the
/// profile refuses.
fn lint_policy(spec: &LintSpec, root: &Path, file: &PathToken) -> PluginResult<SandboxPolicy> {
    let config = config_token(spec, root)?;
    let reads = vec![config.as_str().to_owned(), file.as_str().to_owned()];
    SandboxPolicy::from_declared(&reads, &[]).map_err(|error| PluginError::ManifestInvalid {
        detail: format!("the lint profile refused: {error}"),
    })
}

/// Spawns one lint tool run through the driver seam.
///
/// # Errors
///
/// [`PluginError::LintToolRunFailed`] when the seam refuses.
fn spawn_lint(driver: &dyn ToolDriver, argv: &[String], root: &Path) -> PluginResult<ToolResponse> {
    let mut request = ToolRequest::new(
        &argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "lint",
    );
    request.timeout = Some(LINT_TIMEOUT);
    driver
        .run(&request)
        .map_err(|diagnostic| PluginError::LintToolRunFailed {
            tool: argv.first().cloned().unwrap_or_default(),
            exit: -1,
            detail: diagnostic.message().to_owned(),
        })
}

/// The graph face of one file's lint run (HM-115 A1): a first-class DAG
/// node keyed in the A.6 [`Domain::Lint`] over the **tool digest** (the
/// toolchain-fingerprint slot), the **config digest** and the **file
/// digest** (the input slots) — so an edit to any of the three moves the
/// key and an unchanged file replays from the cache without ever
/// spawning the tool (the invocation-counter pin). `run` re-hashes the
/// tool (the pre-spawn gate), drives the real lint argv through the
/// ctx's spawn seam, parses the reporter output and caches the canonical
/// `lint-report-v1` document as the payload.
#[derive(Clone, Debug)]
pub struct LintAction {
    spec: LintSpec,
    root: PathBuf,
    file: PathToken,
    config_token: PathToken,
    id: ActionId,
    key: hbr_cas::ActionKey,
}

impl LintAction {
    /// Builds the per-file lint action for `spec` under `root`. The
    /// three digest slots hash real bytes here — a missing source,
    /// config or tool binary refuses before any schedule.
    ///
    /// # Errors
    ///
    /// [`PluginError::LintSourceUnreadable`] for a missing linted file,
    /// [`PluginError::LintConfigUnreadable`] for a missing config,
    /// [`PluginError::LintToolUnresolved`] for a missing tool binary.
    pub fn new(spec: &LintSpec, root: &Path, file: PathToken) -> PluginResult<Self> {
        // The file digest slot: real content bytes only.
        let file_digest = Digest::of_file(&root.join(file.as_str())).map_err(|error| {
            PluginError::LintSourceUnreadable {
                path: file.as_str().to_owned(),
                detail: error.to_string(),
            }
        })?;
        // The config digest slot.
        let config_digest =
            Digest::of_file(&spec.config).map_err(|error| PluginError::LintConfigUnreadable {
                path: spec.config.display().to_string(),
                detail: error.to_string(),
            })?;
        // The tool digest slot (and the run-time gate's same check).
        let tool_digest = tool_digest(spec)?;
        let config_token = config_token(spec, root)?;

        let id = ActionId::new(format!("lint:{}:{}", spec.tool.as_str(), file.as_str())).map_err(
            |error| PluginError::ManifestInvalid {
                detail: format!("the lint action id does not build: {error}"),
            },
        )?;
        let key = KeyBuilder::new(Domain::Lint)
            .toolchain_fingerprint(tool_digest.to_hex())
            .setting("lint.tool", spec.tool.as_str())
            .setting("lint.mode", "lint")
            .input(config_token.clone(), config_digest)
            .input(file.clone(), file_digest)
            .build()
            .key();
        Ok(LintAction {
            spec: spec.clone(),
            root: root.to_path_buf(),
            file,
            config_token,
            id,
            key,
        })
    }

    /// The lint spec the action drives.
    #[must_use]
    pub fn spec(&self) -> &LintSpec {
        &self.spec
    }

    /// The linted file, repo-relative.
    #[must_use]
    pub fn file(&self) -> &PathToken {
        &self.file
    }

    /// The action's sandbox policy (HM-52 posture): reads are the config
    /// and the linted file, writes are none.
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] when the profile refuses.
    pub fn sandbox_policy(&self) -> PluginResult<SandboxPolicy> {
        let reads = vec![
            self.config_token.as_str().to_owned(),
            self.file.as_str().to_owned(),
        ];
        SandboxPolicy::from_declared(&reads, &[]).map_err(|error| PluginError::ManifestInvalid {
            detail: format!("the lint profile refused: {error}"),
        })
    }
}

/// The config's key/token path: a worktree-relative token when the
/// config lives under `root` (the key and the sandbox profile never
/// carry an absolute host path), a typed refusal otherwise — the
/// hermetic fence.
///
/// # Errors
///
/// [`PluginError::ManifestInvalid`] when an outside-the-worktree config
/// renders no repo-relative token.
fn config_token(spec: &LintSpec, root: &Path) -> PluginResult<PathToken> {
    let relative = spec
        .config
        .strip_prefix(root)
        .map_err(|_| PluginError::ManifestInvalid {
            detail: format!(
                "the lint config must live under the worktree; the sandbox profile \
                 declares repo-relative reads only, and {} is outside it",
                spec.config.display()
            ),
        })?;
    PathToken::new(relative.display().to_string()).map_err(|error| PluginError::ManifestInvalid {
        detail: format!(
            "the lint config {} is not a repo-relative token: {error}",
            spec.config.display()
        ),
    })
}

impl Action for LintAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("lint")
    }

    fn key(&self) -> hbr_cas::ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn inputs(&self) -> Vec<ActionInput> {
        vec![
            ActionInput::File(self.config_token.clone()),
            ActionInput::File(self.file.clone()),
        ]
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        // Lint never writes the worktree: the report document is the
        // cached product.
        Vec::new()
    }

    /// Tool digest gate → real lint argv through the ctx's spawn seam →
    /// fail-closed reporter parse → the canonical `lint-report-v1`
    /// document as the cached payload.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered `HBR-22xx` code; the scheduler
    /// journals it and cancels every downstream action.
    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let driver: &dyn ToolDriver = &*ctx.driver;
        let findings = lint_once(
            driver,
            &self.spec,
            &self.root,
            &self.file,
            &self.spec.config_display(&self.root),
        )
        .map_err(|error| error.diagnostic())?;
        let payload = lint_report_value(
            self.spec.tool,
            &self.spec.config_display(&self.root),
            self.file.as_str(),
            &findings,
        );
        let payload = serde_json::to_vec(&payload)
            .map_err(|error| PluginError::LintReportInvalid {
                tool: self.spec.tool.as_str().to_owned(),
                detail: format!("the report payload does not serialize: {error}"),
            })
            .map_err(|error| error.diagnostic())?;
        Ok(ActionOutput { payload })
    }
}

/// The outcome of one `fmt --write` run (A3): whether the formatter's
/// bytes changed the file and what the re-lint found (empty means the
/// pin's "re-lints clean").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FmtOutcome {
    /// Whether the corrected bytes differ from the file's previous
    /// content.
    pub rewrote: bool,
    /// The re-lint's findings over the corrected file — empty is clean.
    pub refix: Vec<Diagnostic>,
}

/// `fmt --write` (HM-115 A3): runs the formatter's real argv through the
/// driver seam, applies its corrected stdout bytes to the file with the
/// atomic write (never a torn file), then re-lints the file and returns
/// the re-lint's findings.
///
/// # Errors
///
/// [`PluginError::ManifestInvalid`] when the tool is not a formatter
/// (the fence — refused before any spawn),
/// [`PluginError::LintSourceUnreadable`] when the file is missing,
/// [`PluginError::LintToolRunFailed`] when the formatter run fails,
/// [`PluginError::LintFmtWriteFailed`] when the atomic write refuses.
pub fn fmt_write(
    driver: &dyn ToolDriver,
    spec: &LintSpec,
    root: &Path,
    file: &str,
) -> PluginResult<FmtOutcome> {
    // The fence: a non-formatter refuses before any spawn.
    let Some(argv) = spec.tool.fmt_argv(&spec.config_display(root), file) else {
        return Err(PluginError::ManifestInvalid {
            detail: format!(
                "lint tool {} is not a formatter; the fmt mode applies only to \
                 swift-format and clang-format",
                spec.tool.as_str()
            ),
        });
    };
    let file_token = PathToken::new(file).map_err(|error| PluginError::ManifestInvalid {
        detail: format!("the fmt path {file:?} is not a repo-relative token: {error}"),
    })?;
    // The original bytes (the `rewrote` verdict and the run's read gate).
    let original =
        std::fs::read(root.join(file)).map_err(|error| PluginError::LintSourceUnreadable {
            path: file.to_owned(),
            detail: error.to_string(),
        })?;

    tool_digest(spec)?;
    // The fmt profile: reads are the config and the file, the write is
    // exactly the file (the formatter's in-place surface) — both
    // worktree-relative, the hermetic fence.
    let config = config_token(spec, root)?;
    let reads = vec![config.as_str().to_owned(), file.to_owned()];
    let policy = SandboxPolicy::from_declared(&reads, &[file.to_owned()]).map_err(|error| {
        PluginError::ManifestInvalid {
            detail: format!("the fmt profile refused: {error}"),
        }
    })?;
    let argv = policy.wrap_argv(&argv, root);
    let response = spawn_lint(driver, &argv, root)?;
    if response.exit != 0 && response.stdout.is_empty() {
        return Err(PluginError::LintToolRunFailed {
            tool: spec.tool.as_str().to_owned(),
            exit: response.exit,
            detail: String::from_utf8_lossy(&response.stderr)
                .lines()
                .next_back()
                .unwrap_or("no stderr captured")
                .to_owned(),
        });
    }
    if response.stdout.is_empty() {
        return Err(PluginError::LintFmtWriteFailed {
            path: file.to_owned(),
            detail: "the formatter produced no output to write".to_owned(),
        });
    }

    // The atomic write: the corrected bytes land whole (temp + rename),
    // never a torn file.
    hbr_fs::write_atomic(&root.join(file), &response.stdout).map_err(|error| {
        PluginError::LintFmtWriteFailed {
            path: file.to_owned(),
            detail: error.to_string(),
        }
    })?;

    // The re-lint over the corrected bytes (A3's "re-lints clean").
    let config_display = spec.config_display(root);
    let refix = lint_once(driver, spec, root, &file_token, &config_display)?;
    Ok(FmtOutcome {
        rewrote: response.stdout != original,
        refix,
    })
}

/// The changed-files-since-base consult (HM-115 Scope "changed-files-
/// since-base mode"): runs the real `git diff --name-only` surface
/// through the driver seam and returns the changed paths as hermetic
/// tokens. The consult is a trusted host tool over the developer's own
/// repository (the version-control metadata is the consult's subject),
/// not third-party build code — it rides the driver seam unwrapped by
/// the build sandbox, which stays reserved for build actions and
/// plugins.
///
/// # Errors
///
/// [`PluginError::LintChangedFilesRefused`] when the git surface fails
/// or answers a path that is not a repo-relative token.
pub fn changed_files_since(
    driver: &dyn ToolDriver,
    root: &Path,
    base: &str,
) -> PluginResult<Vec<PathToken>> {
    let argv = vec![
        "git".to_owned(),
        "diff".to_owned(),
        "--name-only".to_owned(),
        "--diff-filter=ACMR".to_owned(),
        base.to_owned(),
        "--".to_owned(),
    ];
    let response = spawn_lint(driver, &argv, root)?;
    if response.exit != 0 {
        return Err(PluginError::LintChangedFilesRefused {
            detail: format!(
                "git diff against {base:?} failed with exit {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr)
                    .lines()
                    .next_back()
                    .unwrap_or("no stderr captured")
            ),
        });
    }
    let text = String::from_utf8_lossy(&response.stdout);
    let mut changed = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        changed.push(PathToken::new(line).map_err(|error| {
            PluginError::LintChangedFilesRefused {
                detail: format!("git answered path {line:?} (line {}): {error}", index + 1),
            }
        })?);
    }
    Ok(changed)
}

/// Checks the lint findings against the warnings baseline through the
/// REAL `hbr_tui::ratchet` seam (HM-105's machinery — the reuse the
/// Scope line names): only NEW warnings fail the run, the carried ones
/// stay silent, and error-severity findings are never ratchet material
/// (they fail the run regardless of any baseline).
///
/// # Errors
///
/// [`PluginError::LintBaselineUnreadable`] when the baseline document is
/// missing or is not schema-valid `warnings-baseline-v1` NDJSON.
pub fn check_lint_baseline(
    findings: &[Diagnostic],
    baseline_path: &Path,
) -> PluginResult<hbr_tui::RatchetOutcome> {
    let text = std::fs::read_to_string(baseline_path).map_err(|error| {
        PluginError::LintBaselineUnreadable {
            detail: error.to_string(),
        }
    })?;
    let baseline =
        hbr_tui::parse_baseline(&text).map_err(|error| PluginError::LintBaselineUnreadable {
            detail: error.diagnostic().message().to_owned(),
        })?;
    let keys = hbr_tui::warning_keys(findings);
    Ok(hbr_tui::check_ratchet(&keys, &baseline))
}

/// Renders the next baseline document from the current findings through
/// the REAL `hbr_tui::render_baseline` seam (the ratchet's only
/// allowed direction is down): the caller writes the returned
/// `warnings-baseline-v1` NDJSON to the checked-in baseline path.
#[must_use]
pub fn render_lint_baseline(findings: &[Diagnostic]) -> String {
    let keys = hbr_tui::warning_keys(findings);
    hbr_tui::render_baseline(&keys)
}
