//! A test-local scripted [`ToolDriver`] (§5.4): the DAG (§3) gives
//! hbr-swiftpm no dependency on hbr-fixtures, so tests implement the trait
//! through the `hbr-toolchain` re-export and script dump-package responses.
//! Unmatched argv fails the test with an argv diff, mirroring `FakeDriver`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_toolchain::{ToolDriver, ToolRequest, ToolResponse};

/// A scripted driver: prefix-matched steps plus an invocation log.
pub struct ScriptedDriver {
    steps: Vec<ScriptedStep>,
    requests: Mutex<Vec<Vec<String>>>,
    matched: AtomicUsize,
}

struct ScriptedStep {
    pattern: Vec<String>,
    response: ToolResponse,
}

impl ScriptedDriver {
    /// Creates a driver with scripted steps; each pattern is a
    /// segment-wise argv prefix.
    pub fn new(steps: &[(&[&str], i32, &str, &str)]) -> Self {
        ScriptedDriver {
            steps: steps
                .iter()
                .map(|(pattern, exit, stdout, stderr)| ScriptedStep {
                    pattern: pattern.iter().map(ToString::to_string).collect(),
                    response: ToolResponse {
                        exit: *exit,
                        stdout: stdout.as_bytes().to_vec(),
                        stderr: stderr.as_bytes().to_vec(),

                        ..Default::default()
                    },
                })
                .collect(),
            requests: Mutex::new(Vec::new()),
            matched: AtomicUsize::new(0),
        }
    }

    /// The argv of every invocation, in order.
    pub fn requests(&self) -> Vec<Vec<String>> {
        self.requests.lock().expect("requests lock").clone()
    }

    /// How many invocations matched a step.
    pub fn matched(&self) -> usize {
        self.matched.load(Ordering::Relaxed)
    }
}

impl ToolDriver for ScriptedDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(req.argv.clone());
        for step in &self.steps {
            if req.argv.len() >= step.pattern.len()
                && req.argv[..step.pattern.len()] == step.pattern[..]
            {
                self.matched.fetch_add(1, Ordering::Relaxed);
                return Ok(step.response.clone());
            }
        }
        panic!(
            "scripted driver has no response for argv {:?} (scripted patterns: {:?})",
            req.argv,
            self.steps.iter().map(|s| &s.pattern).collect::<Vec<_>>()
        );
    }
}

/// A scrubbed §6 env for requests, built through the hbr-toolchain
/// scrubber exactly as the real path would.
pub fn scrubbed_env() -> BTreeMap<String, String> {
    hbr_toolchain::ToolEnv::from_env(&BTreeMap::new(), &PathBuf::from("/tmp/hbr-spm-test-tmp"))
        .scrub()
}
