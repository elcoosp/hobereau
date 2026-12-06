//! The tool invocation request (docs/ARCHITECTURE.md §5.4, HM-07) and its
//! output limits: a closed, hermetic-by-construction description of one
//! external process run.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// How much of each captured stream the driver keeps in memory (HM-07
/// scope: "output caps with spill-to-file beyond limits"). Chatty tools
/// must not OOM the host; everything past the cap goes to a spill file
/// when a [`Limits::spill_dir`] is configured, or is truncated away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The stdout bytes kept in the response before spilling/truncation.
    pub stdout_max_bytes: usize,
    /// The stderr bytes kept in the response before spilling/truncation.
    pub stderr_max_bytes: usize,
    /// Where spill files are written. `None` truncates instead of
    /// spilling. The orchestrator points this under its `cache/tmp` so no
    /// absolute path outside the workspace leaks into a log.
    pub spill_dir: Option<PathBuf>,
}

impl Default for Limits {
    /// The default caps: 64 MiB per stream, no spill (orchestrators that
    /// need the full stream configure a `spill_dir` under their cache).
    fn default() -> Self {
        Limits {
            stdout_max_bytes: 64 * 1024 * 1024,
            stderr_max_bytes: 64 * 1024 * 1024,
            spill_dir: None,
        }
    }
}

/// One tool invocation request (§5.4): argv, env, cwd, stdin, timeout,
/// limits and a tag. `argv[0]` names the tool; `env` holds exactly the
/// whitelist the caller constructed (see [`crate::EnvPolicy`]); `cwd` is
/// the directory relative outputs resolve against.
///
/// No field can smuggle hermeticity out of the request: the env is the
/// caller's map (never inherited), and nothing in the struct is keyed or
/// hashed — the request is execution data, not cache identity. The
/// derived `Default` is the neutral base for struct-update literals (no
/// argv, empty env, no stdin, no timeout, default limits) — never a
/// spawnable request by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolRequest {
    /// The invocation argv; `argv[0]` names the tool. An empty argv is
    /// refused with `HBR-1011` before any spawn.
    pub argv: Vec<String>,
    /// The scrubbed environment the child receives, exactly (§6 whitelist
    /// only). The driver never merges the parent environment.
    pub env: BTreeMap<String, String>,
    /// The working directory of the invocation.
    pub cwd: PathBuf,
    /// Bytes fed to the child's stdin; `None` attaches an empty stdin.
    pub stdin: Option<Vec<u8>>,
    /// The wall-clock budget for the whole run. A child that exceeds it is
    /// killed together with its whole process group and the call returns
    /// the typed `HBR-1007` timeout diagnostic. `None` waits unbounded —
    /// prefer a timeout for anything that may fork.
    pub timeout: Option<Duration>,
    /// The captured-stream caps for this run.
    pub limits: Limits,
    /// A short stable label for logs and recordings (`compile`, `link`,
    /// `scan`); never a path, never unique per run.
    pub tag: String,
}

impl ToolRequest {
    /// Builds a request with the mandatory fields and neutral defaults:
    /// empty env, the process cwd, no stdin, no timeout, default limits.
    #[must_use]
    pub fn new(argv: &[&str], cwd: impl Into<PathBuf>, tag: impl Into<String>) -> Self {
        ToolRequest {
            argv: argv.iter().map(ToString::to_string).collect(),
            env: BTreeMap::new(),
            cwd: cwd.into(),
            stdin: None,
            timeout: None,
            limits: Limits::default(),
            tag: tag.into(),
        }
    }

    /// Replaces the request environment with `env` (the §6-scrubbed
    /// whitelist, typically from [`crate::EnvPolicy::scrub`]).
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Sets the stdin payload fed to the child.
    #[must_use]
    pub fn with_stdin(mut self, stdin: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    /// Sets the whole-run timeout budget.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Replaces the captured-stream limits.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}
