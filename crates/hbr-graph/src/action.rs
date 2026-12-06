//! The [`Action`] trait and its supporting types
//! (docs/ARCHITECTURE.md §5.3).

use std::fmt;
use std::path::PathBuf;

use hbr_cas::ActionKey;
use hbr_diag::Diagnostic;

use crate::error::GraphError;

/// A stable, human-readable action identity, e.g. `swiftc:App/Foo.swift`
/// (§5.3). Ids are non-empty and appear in the plan dump, the journal and
/// diagnostics, so they must be meaningful.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionId(String);

impl ActionId {
    /// Creates an id, rejecting the empty string.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) when the id is empty.
    pub fn new(id: impl Into<String>) -> Result<Self, GraphError> {
        let id = id.into();
        if id.is_empty() {
            return Err(GraphError::InvalidGraph {
                detail: "action id must not be empty".to_owned(),
            });
        }
        Ok(ActionId(id))
    }

    /// The id text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What an action produces: the payload bytes stored into the CAS under the
/// action's [`Action::key`]. Observability (duration, cache state) is
/// measured by the scheduler, never inside the output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionOutput {
    /// The content-addressed output payload.
    pub payload: Vec<u8>,
}

/// The execution context handed to every [`Action::run`]: the build the
/// action belongs to and a scratch directory it may use for temporary files
/// (`<cache>/tmp/<build-id>` per §7). Tool drivers arrive with hbr-fixtures
/// (HM-05) and ride on this context; for now it stays minimal by design.
#[derive(Clone, Debug)]
pub struct ExecCtx {
    /// The build this execution belongs to (journal correlation).
    pub build_id: String,
    /// Scratch directory for temporary files of this build.
    pub scratch_dir: PathBuf,
}

/// One node of the build DAG (§5.3). All tool invocations inside `run`
/// belong behind the `ToolDriver` seam (§5.4, HM-05); the scheduler owns
/// caching, journalling and cancellation around `run`.
pub trait Action: Send + Sync {
    /// Stable, human-readable id (e.g. `swiftc:App/Foo.swift`).
    fn id(&self) -> ActionId;
    /// The content-addressed key this action's output is cached under.
    fn key(&self) -> ActionKey;
    /// The ids of the actions this one depends on.
    fn deps(&self) -> &[ActionId];
    /// Executes the action. A cached action's `run` is never called (the
    /// scheduler short-circuits before invocation, §5.3).
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code; the scheduler journals
    /// it and cancels every downstream action.
    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic>;
}
