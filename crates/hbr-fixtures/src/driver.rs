//! The script-driven [`FakeDriver`] for T2 fake-tool integration tests
//! (§10): it implements the [`ToolDriver`] seam that lives in the
//! production crate `hbr-exec` (HM-07, ADR-0001) — the trait, the request
//! and the response types were torn out of this crate and re-pointed, so
//! no production crate ever depends on this test-support crate for the
//! seam.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

use crate::error::FixturesError;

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
        } else if best_len < best.pattern.len() {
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
        } else {
            let _ = write!(
                diff,
                " the invocation shares {} segments with the closest scripted pattern '{}'",
                best_len,
                best.pattern.join(" ")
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

/// The argv a scripted pattern matches: on a macOS host the sandbox
/// wrapper (`sandbox-exec -p <profile>`) prefixes every sandboxed spawn,
/// and the script names the wrapped command — the wrapper is transparent
/// to the match (Linux runs the same spawn unwrapped).
fn script_argv(argv: &[String]) -> &[String] {
    if argv.len() >= 4 && argv[0] == "sandbox-exec" && argv[1] == "-p" {
        &argv[3..]
    } else {
        argv
    }
}

impl ToolDriver for FakeDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.lock().push(req.clone());
        let argv = script_argv(&req.argv);
        let matched = self.steps.iter().find(|step| {
            argv.len() >= step.pattern.len()
                && step
                    .pattern
                    .iter()
                    .zip(argv.iter())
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
