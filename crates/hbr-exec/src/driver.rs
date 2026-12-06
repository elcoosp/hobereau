//! The [`ToolDriver`] seam and the cancellable [`RunningTool`] handle
//! (HM-07): one seam for every external process, sync and object-safe so
//! downstream crates and the HM-13 scheduler hold `Arc<dyn ToolDriver>`.

use std::time::Duration;

use hbr_diag::Diagnostic;

use crate::model::{ToolRequest, ToolResponse};

/// The single seam every crate drives tools through (HM-07). No crate
/// outside hbr-exec calls `std::process::Command`; a repository test
/// (`tests/pins.rs` A1) fails on any offender.
pub trait ToolDriver: Send + Sync {
    /// Runs one tool invocation to completion.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code: invalid request
    /// (`HBR-1006`), spawn failure (`HBR-1007`/`HBR-1008`), a timeout that
    /// killed the whole process group (`HBR-1009`), spill, stdin, capture,
    /// kill or wait failures (`HBR-1011`…`HBR-1015`).
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic>;

    /// Starts the tool and returns a cancellable handle. The default
    /// implementation runs the invocation to completion and returns an
    /// already-completed handle, so any [`ToolDriver`] — fakes included —
    /// is uniformly usable by the scheduler; the [`RealDriver`] overrides
    /// it with a live process group leader.
    ///
    /// # Errors
    ///
    /// The same diagnostics as [`ToolDriver::run`].
    fn spawn(&self, req: &ToolRequest) -> Result<RunningTool, Diagnostic> {
        let response = self.run(req)?;
        Ok(RunningTool::completed(response))
    }
}

/// A handle to one started tool invocation: `wait` joins it, `kill_group`
/// cancels it together with its whole process group (HM-07: "cancellable
/// handle with `kill_group()`").
pub struct RunningTool {
    state: RunningState,
}

enum RunningState {
    /// The invocation already finished (the trait-default spawn over a
    /// synchronous `run`); `kill_group` is a documented no-op.
    Completed(ToolResponse),
    /// A live child owned by the [`RealDriver`].
    Live(Box<dyn RunningChild>),
}

impl RunningTool {
    /// Wraps a finished response (the trait-default spawn).
    #[must_use]
    pub fn completed(response: ToolResponse) -> Self {
        RunningTool {
            state: RunningState::Completed(response),
        }
    }

    /// Wraps a live child (the [`RealDriver`] spawn).
    #[must_use]
    pub fn live(child: Box<dyn RunningChild>) -> Self {
        RunningTool {
            state: RunningState::Live(child),
        }
    }

    /// The live child's process id, or `None` for a completed handle.
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        match &self.state {
            RunningState::Completed(_) => None,
            RunningState::Live(child) => child.id(),
        }
    }

    /// Kills the live child together with its whole process group. A
    /// completed handle kills nothing and reports success.
    ///
    /// # Errors
    ///
    /// [`Diagnostic`] `HBR-1014` when the group kill fails on a live
    /// child, or `HBR-1006`-shaped detail text on platforms without
    /// process groups.
    pub fn kill_group(&self) -> Result<(), Diagnostic> {
        match &self.state {
            RunningState::Completed(_) => Ok(()),
            RunningState::Live(child) => child.kill_group(),
        }
    }

    /// Joins the invocation and returns its response.
    ///
    /// # Errors
    ///
    /// The same diagnostics as [`ToolDriver::run`]; a timed-out child is
    /// killed first and reported as `HBR-1009`.
    pub fn wait(self) -> Result<ToolResponse, Diagnostic> {
        match self.state {
            RunningState::Completed(response) => Ok(response),
            RunningState::Live(child) => child.wait(),
        }
    }
}

/// The live-child contract the [`RealDriver`] hands to [`RunningTool`]
/// (kept trait-shaped so the handle stays testable without a real child).
pub trait RunningChild: Send {
    /// The live child's process id.
    fn id(&self) -> Option<u32>;

    /// Kills the whole process group.
    ///
    /// # Errors
    ///
    /// A registered diagnostic when the kill fails.
    fn kill_group(&self) -> Result<(), Diagnostic>;

    /// Joins the child and its capture threads.
    ///
    /// # Errors
    ///
    /// A registered diagnostic for spawn-side failures.
    fn wait(self: Box<Self>) -> Result<ToolResponse, Diagnostic>;
}

/// The RAII guard a [`JobHook`] hands back per running tool: dropped
/// exactly when the invocation completes (HM-13's jobserver token seam).
pub trait JobToken: Send + Sync {}

/// The jobserver hook type: called once per started tool with the request;
/// the returned guard releases the token when the invocation completes.
pub type JobHook = std::sync::Arc<dyn Fn(&ToolRequest) -> Box<dyn JobToken> + Send + Sync>;

/// How long one wait poll sleeps before re-checking the child (the sync
/// scheduler trades a little latency for portability — no libc timers).
pub const WAIT_POLL: Duration = Duration::from_millis(5);
