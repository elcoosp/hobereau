//! The tool invocation value types (HM-07 scope): `ToolRequest {argv, env,
//! cwd, stdin, timeout, limits, tag}` and `ToolResponse {exit, signal,
//! stdout, stderr, dur}`, plus the output-cap policy that keeps chatty
//! tools from OOM-ing the host.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One tool invocation request (HM-07): argv, the whitelist env, cwd,
/// optional stdin bytes, an optional timeout, the output-cap policy and a
/// tag naming the step in tool logs. `argv[0]` is the program; `env` holds
/// exactly the whitelist the caller constructed (see [`crate::EnvPolicy`]);
/// nothing else ever reaches a tool child.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolRequest {
    /// The invocation argv; `argv[0]` names the tool.
    pub argv: Vec<String>,
    /// The scrubbed environment (whitelist only).
    pub env: BTreeMap<String, String>,
    /// The working directory of the invocation.
    pub cwd: PathBuf,
    /// Bytes fed to the child's stdin; `None` connects the child's stdin
    /// to null so a tool that reads stdin cannot hang on the driver.
    pub stdin: Option<Vec<u8>>,
    /// The whole-invocation timeout; a child that exceeds it is killed
    /// together with its whole process group (HM-07 A2).
    pub timeout: Option<Duration>,
    /// The output-cap policy; the default never caps and never spills.
    pub limits: OutputLimits,
    /// A short step name for tool logs and spill files; recorded verbatim
    /// by [`crate::RecordingDriver`] and sanitized for spill file names.
    pub tag: String,
}

impl ToolRequest {
    /// Builds a request with hermetic defaults: empty env, no stdin, no
    /// timeout, unlimited output and an empty tag.
    #[must_use]
    pub fn new(argv: impl IntoIterator<Item = impl Into<String>>, cwd: impl Into<PathBuf>) -> Self {
        ToolRequest {
            argv: argv.into_iter().map(Into::into).collect(),
            env: BTreeMap::new(),
            cwd: cwd.into(),
            stdin: None,
            timeout: None,
            limits: OutputLimits::unlimited(),
            tag: String::new(),
        }
    }
}

/// A tool invocation response (HM-07): exit status, terminating signal,
/// captured streams and the invocation duration. Killed children report
/// `exit = -1` with the signal set; the duration is a measurement of the
/// completed invocation, never recorded into logs or keys (C.3: wall-clock
/// never enters anything keyed or cached).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolResponse {
    /// The exit status; `-1` marks a killed child observationally without
    /// inventing a success.
    pub exit: i32,
    /// The signal that terminated the child, when one did (Unix).
    pub signal: Option<i32>,
    /// Captured stdout (up to the output cap).
    pub stdout: Vec<u8>,
    /// Captured stderr (up to the output cap).
    pub stderr: Vec<u8>,
    /// How long the invocation took.
    pub dur: Duration,
}

/// The output-cap policy: how much of each stream is kept in the response
/// and where the overflow spills. The default is unlimited; capped limits
/// always carry a spill directory, so exceeding bytes are never silently
/// discarded (P2: never silently skip).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputLimits {
    cap_stdout: usize,
    cap_stderr: usize,
    spill_dir: Option<PathBuf>,
}

impl Default for OutputLimits {
    /// The default is unlimited: a derived `Default` would cap at zero
    /// bytes and silently discard every stream (P2: never silently skip).
    fn default() -> Self {
        OutputLimits {
            cap_stdout: usize::MAX,
            cap_stderr: usize::MAX,
            spill_dir: None,
        }
    }
}

impl OutputLimits {
    /// Unlimited output: everything is captured in the response, nothing
    /// spills (the default, matching uncapped invocations).
    #[must_use]
    pub fn unlimited() -> Self {
        OutputLimits::default()
    }

    /// Caps each stream at `cap` bytes and spills the overflow into
    /// `spill_dir` as `<tag>.stdout` / `<tag>.stderr`. The spill directory
    /// is part of the signature, so a capped policy without a spill
    /// destination is unrepresentable.
    #[must_use]
    pub fn capped(cap: usize, spill_dir: impl Into<PathBuf>) -> Self {
        OutputLimits {
            cap_stdout: cap,
            cap_stderr: cap,
            spill_dir: Some(spill_dir.into()),
        }
    }

    /// The stdout cap in bytes.
    #[must_use]
    pub fn cap_stdout(&self) -> usize {
        self.cap_stdout
    }

    /// The stderr cap in bytes.
    #[must_use]
    pub fn cap_stderr(&self) -> usize {
        self.cap_stderr
    }

    /// The spill directory for overflow bytes, when the policy caps.
    #[must_use]
    pub fn spill_dir(&self) -> Option<&Path> {
        self.spill_dir.as_deref()
    }
}
