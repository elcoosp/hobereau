//! The tool invocation response (docs/ARCHITECTURE.md §5.4, HM-07): the
//! exit observation, the captured streams and how much of each was kept.

use std::path::PathBuf;
use std::time::Duration;

/// One tool invocation response (§5.4): exit status, the signal that killed
/// the child (if any), the captured streams and their spill locations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolResponse {
    /// The exit status of the tool. `-1` marks a signal death (no exit
    /// code was observed) without inventing a success.
    pub exit: i32,
    /// The fatal signal number when the child died by signal (e.g. `9`
    /// for `SIGKILL` after a group kill); `None` on a normal exit.
    pub signal: Option<i32>,
    /// Captured stdout, capped at [`crate::Limits::stdout_max_bytes`].
    pub stdout: Vec<u8>,
    /// Captured stderr, capped at [`crate::Limits::stderr_max_bytes`].
    pub stderr: Vec<u8>,
    /// The wall-clock duration of the run, for reporting only: durations
    /// never enter a key or a deterministic log.
    pub dur: Duration,
    /// The file holding the full stdout when it exceeded the cap and a
    /// [`crate::Limits::spill_dir`] was configured; `None` otherwise.
    pub stdout_spill: Option<PathBuf>,
    /// The file holding the full stderr when it exceeded the cap and a
    /// [`crate::Limits::spill_dir`] was configured; `None` otherwise.
    pub stderr_spill: Option<PathBuf>,
}

impl ToolResponse {
    /// Builds a response from the legacy three fields with neutral signal
    /// and duration — the shape scripted fakes and goldens use.
    #[must_use]
    pub fn plain(exit: i32, stdout: impl Into<Vec<u8>>, stderr: impl Into<Vec<u8>>) -> Self {
        ToolResponse {
            exit,
            signal: None,
            stdout: stdout.into(),
            stderr: stderr.into(),
            dur: Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        }
    }
}
