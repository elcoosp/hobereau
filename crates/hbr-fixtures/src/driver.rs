//! The [`ToolDriver`] seam (docs/ARCHITECTURE.md §5.4) and the script-driven
//! [`FakeDriver`] for T2 fake-tool integration tests (§10).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use hbr_diag::Diagnostic;

use crate::error::FixturesError;

/// A tool invocation request (§5.4): argv, scrubbed env and cwd. `argv[0]`
/// is the program name; `env` holds exactly the §6 whitelist the caller
/// constructed; `cwd` is the directory relative scripted outputs resolve
/// against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRequest {
    /// The invocation argv; `argv[0]` names the tool.
    pub argv: Vec<String>,
    /// The scrubbed environment (§6 whitelist only).
    pub env: BTreeMap<String, String>,
    /// The working directory of the invocation.
    pub cwd: PathBuf,
}

/// A tool invocation response (§5.4): exit status and captured streams.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolResponse {
    /// The exit status of the tool.
    pub exit: i32,
    /// Captured stdout.
    pub stdout: Vec<u8>,
    /// Captured stderr.
    pub stderr: Vec<u8>,
}

/// The single seam every crate drives tools through (§5.4). No crate calls
/// `std::process::Command` directly except the `RealDriver` (hbr-toolchain)
/// and the `cp -c` reflink helper in hbr-fs.
pub trait ToolDriver: Send + Sync {
    /// Runs one tool invocation.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code; the [`FakeDriver`]
    /// emits `HBR-0301` for an unmatched argv.
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic>;
}

/// One scripted response: an argv prefix pattern, the recorded
/// response and the files the step creates under the request's cwd.
#[derive(Clone, Debug)]
pub struct ScriptStep {
    pattern: Vec<String>,
    response: ToolResponse,
    created_files: BTreeMap<PathBuf, Vec<u8>>,
}

impl ScriptStep {
    /// Creates a step matching `pattern` as a segment-wise prefix of the
    /// invocation argv (`["swiftc", "-module-name"]` matches every
    /// `swiftc -module-name …` invocation).
    #[must_use]
    pub fn new(pattern: &[&str], response: ToolResponse) -> Self {
        Self {
            pattern: pattern.iter().map(ToString::to_string).collect(),
            response,
            created_files: BTreeMap::new(),
        }
    }

    /// Registers a file created under the request cwd after this step
    /// matches, so fake compiles and links produce deterministic outputs.
    #[must_use]
    pub fn creates(mut self, relative: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.created_files.insert(relative.into(), bytes.into());
        self
    }

    /// The argv prefix pattern this step matches.
    #[must_use]
    pub fn pattern(&self) -> &[String] {
        &self.pattern
    }
}

/// The recorded-script driver (§5.4): matches argv patterns against a
/// script in script order, emits the recorded stdout/stderr/exit and writes
/// the step's created files relative to the request cwd. Nothing spawns a
/// process; T2 tests run with zero real tool invocations. An unmatched argv
/// fails with `HBR-0301` carrying an argv diff.
#[derive(Debug, Default)]
pub struct FakeDriver {
    steps: Vec<ScriptStep>,
    invocations: Mutex<Vec<ToolRequest>>,
}

impl FakeDriver {
    /// Builds a driver over a scripted step list. The first step whose
    /// pattern prefixes the argv wins; patterns are reusable across
    /// invocations.
    #[must_use]
    pub fn new(steps: Vec<ScriptStep>) -> Self {
        Self {
            steps,
            invocations: Mutex::new(Vec::new()),
        }
    }

    /// Snapshot of every recorded invocation, in call order (the evidence
    /// source for "zero xcrun calls" style assertions, HM-06 A1).
    #[must_use]
    pub fn invocations(&self) -> Vec<ToolRequest> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<ToolRequest>> {
        // The guard is only held for a clone or a push; a poisoned lock
        // means a panic while holding it, which the snapshot copy cannot
        // cause — recovering keeps test runners alive.
        self.invocations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The number of argv segments shared with each step's pattern.
    fn common_prefix_len(argv: &[String], pattern: &[String]) -> usize {
        argv.iter()
            .zip(pattern.iter())
            .take_while(|(actual, expected)| actual == expected)
            .count()
    }

    /// Renders the argv diff for an unmatched invocation: the closest
    /// scripted candidate by shared prefix (script order wins ties) and the
    /// first mismatching segment.
    fn argv_diff(argv: &[String], steps: &[ScriptStep]) -> String {
        if steps.is_empty() {
            return "argv diff: the script is empty; add a scripted step".to_owned();
        }
        let mut best = &steps[0];
        let mut best_len = Self::common_prefix_len(argv, best.pattern());
        for step in &steps[1..] {
            let len = Self::common_prefix_len(argv, step.pattern());
            if len > best_len {
                best = step;
                best_len = len;
            }
        }
        let mut diff = String::from("argv diff:");
        if best_len == 0 {
            let expected = best.pattern.first().map_or("", String::as_str);
            let actual = argv.first().map_or("", String::as_str);
            let _ = write!(diff, " argv[0]: expected '{expected}', actual '{actual}'");
        } else if best_len < argv.len() {
            let _ = write!(
                diff,
                " argv[{}]: expected '{}', actual '{}'",
                best_len, best.pattern[best_len], argv[best_len]
            );
        } else {
            // Shared the whole argv but the pattern is longer, so the
            // invocation is missing segments the pattern requires.
            let _ = write!(
                diff,
                " invocation has {} segments; the closest scripted pattern '{}' needs {} more \
                 ('{}' follows)",
                argv.len(),
                best.pattern.join(" "),
                best.pattern.len() - best_len,
                best.pattern[best_len]
            );
        }
        diff
    }

    fn unmatched(req: &ToolRequest, steps: &[ScriptStep]) -> Diagnostic {
        let error = FixturesError::UnexpectedArgv {
            argv: req.argv.join(" "),
            detail: Self::argv_diff(&req.argv, steps),
        };
        error.diagnostic()
    }

    fn write_created_files(step: &ScriptStep, req: &ToolRequest) -> Option<Diagnostic> {
        for (relative, bytes) in &step.created_files {
            let target = req.cwd.join(relative);
            let outcome = std::fs::create_dir_all(parent_of(&target))
                .and_then(|()| std::fs::write(&target, bytes));
            if let Err(source) = outcome {
                let error = FixturesError::InvalidInput {
                    detail: format!(
                        "scripted file write failed for {}: {source}",
                        target.display()
                    ),
                };
                return Some(error.diagnostic());
            }
        }
        None
    }
}

/// `Path::parent` wrapped for clarity; the root path's parent is itself,
/// which is harmless for `create_dir_all`.
fn parent_of(path: &std::path::Path) -> &std::path::Path {
    path.parent().unwrap_or(path)
}

impl ToolDriver for FakeDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.lock().push(req.clone());
        let matched = self.steps.iter().find(|step| {
            req.argv.len() >= step.pattern.len()
                && step
                    .pattern
                    .iter()
                    .zip(req.argv.iter())
                    .all(|(expected, actual)| expected == actual)
        });
        let Some(step) = matched else {
            return Err(Self::unmatched(req, &self.steps));
        };
        if let Some(diagnostic) = Self::write_created_files(step, req) {
            return Err(diagnostic);
        }
        Ok(step.response.clone())
    }
}
