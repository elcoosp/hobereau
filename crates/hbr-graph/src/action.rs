//! The [`Action`] trait and its supporting types
//! (docs/ARCHITECTURE.md A.6 Graph contract).

use std::fmt;
use std::sync::Arc;

use hbr_cas::{ActionKey, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::EventSink;
use hbr_exec::ToolDriver;
use hbr_fs::{Digest, PathToken};

use crate::cancel::CancelToken;
use crate::error::GraphError;

/// A stable, human-readable action identity, e.g. `swiftc:App/Foo.swift`
/// (A.6). Ids are non-empty and appear in the plan dump, the journal and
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

/// The execution context handed to every [`Action::run`] (HM-13): the
/// build the action belongs to, a scratch directory it may use for
/// temporary files (`<cache>/tmp/<build-id>` per A.11), the single
/// process-spawn seam, the observability sink and the cancellation token.
#[derive(Clone)]
pub struct ExecCtx {
    /// The build this execution belongs to (journal correlation).
    pub build_id: String,
    /// Scratch directory for temporary files of this build.
    pub scratch_dir: std::path::PathBuf,
    /// The single process-spawn seam (§5.4): actions run tools through
    /// it, never through their own `Command` sites.
    pub driver: Arc<dyn ToolDriver>,
    /// The observability sink (ADR-0007): typed events an action emits
    /// land in the build journal beside the scheduler's own.
    pub sink: Arc<dyn EventSink>,
    /// The cancellation token (HM-13 A4): a long-running action
    /// registers each spawned child's process group so a cancellation
    /// sweep kills the whole group within the one-second budget.
    pub cancel: CancelToken,
}

impl fmt::Debug for ExecCtx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecCtx")
            .field("build_id", &self.build_id)
            .field("scratch_dir", &self.scratch_dir)
            .field("driver", &"Arc<dyn ToolDriver>")
            .field("sink", &"Arc<dyn EventSink>")
            .field("cancel", &self.cancel)
            .finish()
    }
}

/// The declared kind of an action. The set is deliberately small: kinds
/// drive the plan dump and the future scheduler's cost model, not
/// dispatch — every action's behavior lives behind [`Action::run`].
///
/// The enum is `#[non_exhaustive]` (HM-12 risk mitigation): matches must
/// carry a wildcard arm so future kinds never break consumers. Outside
/// impls construct kinds through the provided constructors
/// ([`ActionKind::compile`], …, [`ActionKind::custom`]); variant
/// construction stays in this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionKind {
    /// A compile action (clang, swiftc; HM-24+).
    Compile,
    /// A link action (ld64, peregrine; HM-26+).
    Link,
    /// An archive or fat-library action (`ar`, lipo; HM-28).
    Archive,
    /// A bundle assembly action (HM-29+).
    Bundle,
    /// A resource compilation action (actool, ibtool, …; HM-72+).
    Resource,
    /// A code signing action (HM-78+).
    Sign,
    /// A runner-defined kind outside the closed set above.
    Custom(String),
}

impl ActionKind {
    /// A compile action.
    #[must_use]
    pub fn compile() -> Self {
        ActionKind::Compile
    }

    /// A link action.
    #[must_use]
    pub fn link() -> Self {
        ActionKind::Link
    }

    /// An archive action.
    #[must_use]
    pub fn archive() -> Self {
        ActionKind::Archive
    }

    /// A bundle action.
    #[must_use]
    pub fn bundle() -> Self {
        ActionKind::Bundle
    }

    /// A resource action.
    #[must_use]
    pub fn resource() -> Self {
        ActionKind::Resource
    }

    /// A signing action.
    #[must_use]
    pub fn sign() -> Self {
        ActionKind::Sign
    }

    /// A runner-defined kind.
    #[must_use]
    pub fn custom(name: impl Into<String>) -> Self {
        ActionKind::Custom(name.into())
    }

    /// The plan-dump rendering of the kind.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            ActionKind::Compile => "compile",
            ActionKind::Link => "link",
            ActionKind::Archive => "archive",
            ActionKind::Bundle => "bundle",
            ActionKind::Resource => "resource",
            ActionKind::Sign => "sign",
            ActionKind::Custom(name) => name,
        }
    }
}

impl fmt::Display for ActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One declared input of an action (A.6: "inputs (files, CAS blobs,
/// outputs of other actions)"). Tokens and digests only — an absolute path
/// is unrepresentable here (P1 hermeticity).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionInput {
    /// A declared source file, as a repo-relative token.
    File(PathToken),
    /// A content-addressed blob the action reads.
    Blob(Digest),
    /// The output slot of another action (constructive-trace keying: the
    /// slot's digest enters this action's key once it exists).
    Output {
        /// The action that owns the slot.
        action: ActionId,
        /// The slot index inside that action's outputs.
        slot: u32,
    },
}

/// One declared output slot of an action: its index (referenced by
/// dependents' [`ActionInput::Output`]) and its build-relative path, which
/// must be unique across the graph (HM-12 A3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputSlot {
    /// The slot index, referenced by [`ActionInput::Output`].
    pub index: u32,
    /// The output path as a repo-relative token (tokens only in plans and
    /// dumps — never an absolute path).
    pub path: PathToken,
}

impl OutputSlot {
    /// Declares one output slot; the path must be a repo-relative token.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) when the path is not a
    /// valid token (absolute, `..`, or outside the token vocabulary).
    pub fn new(index: u32, path: &str) -> Result<Self, GraphError> {
        let path = PathToken::new(path).map_err(|error| GraphError::InvalidGraph {
            detail: format!("output slot {index} path is not a repo-relative token: {error}"),
        })?;
        Ok(OutputSlot { index, path })
    }

    /// The output path as token text (`@repo/<rel>`).
    #[must_use]
    pub fn path_str(&self) -> &str {
        self.path.as_str()
    }
}

/// The scheduler-facing resource weight of an action (A.6: memory/cpu
/// weights). Defaulted on the trait (HM-12 risk mitigation), so existing
/// actions keep compiling; the real scheduler (HM-13) consumes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionWeight {
    /// Approximate number of cores the action saturates.
    pub cpu: u32,
    /// Approximate peak memory in MiB.
    pub mem_mb: u32,
}

impl ActionWeight {
    /// A weight for single-core, memory-light actions.
    #[must_use]
    pub const fn single_core() -> Self {
        ActionWeight { cpu: 1, mem_mb: 0 }
    }
}

/// One node of the build DAG (A.6). All tool invocations inside `run`
/// belong behind the `ToolDriver` seam; the scheduler owns caching,
/// journalling and cancellation around `run`. The declared surface
/// (`kind`, `inputs`, `outputs`, `weight`, `cost_hint`) feeds the plan
/// dump, the output-conflict validation and the HM-13 scheduler; all but
/// `id`/`kind`/`key`/`deps`/`run` have defaults so existing actions keep
/// compiling.
pub trait Action: Send + Sync {
    /// Stable, human-readable id (e.g. `swiftc:App/Foo.swift`).
    fn id(&self) -> ActionId;
    /// The declared kind (plan dump, cost model).
    fn kind(&self) -> ActionKind;
    /// The content-addressed key this action's output is cached under.
    fn key(&self) -> ActionKey;
    /// The declared-input preimage behind [`Action::key`] (HM-14): the
    /// two-level lookup extends it with verified discovered inputs to
    /// compute the concrete key an output is cached under. Returning
    /// `Some` opts the action into two-level (discovered-input) caching;
    /// the default `None` keeps the HM-13 single-level behavior. When
    /// `Some`, `key()` must equal `ActionKey::of(&preimage)`.
    fn preimage(&self) -> Option<KeyPreimage> {
        None
    }
    /// The depfile this action writes into its scratch directory on every
    /// successful run, as a scratch-relative token (HM-14). The scheduler
    /// reads it after `run` and hands it to the cache provider's record
    /// step; declaring one and not writing it is an `HBR-0208` diagnostic
    /// note and skips caching (a lying tool cannot poison the cache). The
    /// default `None` means the action discovers nothing beyond its
    /// declared inputs.
    fn depfile(&self) -> Option<PathToken> {
        None
    }
    /// The ids of the actions this one depends on.
    fn deps(&self) -> &[ActionId];
    /// The declared inputs: files, CAS blobs and other actions' output
    /// slots. Defaulted empty for actions that read nothing.
    fn inputs(&self) -> Vec<ActionInput> {
        Vec::new()
    }
    /// The declared output slots, each with a graph-unique path. Defaulted
    /// empty for actions whose output is only their CAS payload.
    fn outputs(&self) -> Vec<OutputSlot> {
        Vec::new()
    }
    /// The resource weight the scheduler reserves for this action
    /// (defaulted: single-core, no memory claim).
    fn weight(&self) -> ActionWeight {
        ActionWeight::single_core()
    }
    /// The expected duration in milliseconds, from recorded costs; used as
    /// the critical-path priority hint (HM-13). Defaulted zero.
    fn cost_hint(&self) -> u64 {
        0
    }
    /// Whether this action may expand into new actions after it settles
    /// (HM-41): the declared marker the plan dump lists as a dynamic
    /// expansion point (A2) and `resolve_dynamic` runs. Expansion points
    /// must derive their batch from their own settled state — the
    /// scheduler calls [`Action::expand`] after a run *or* a cache hit —
    /// so a no-change rebuild re-derives the same dynamic graph without
    /// executing anything. Default: not an expansion point.
    fn may_expand(&self) -> bool {
        false
    }

    /// The actions this one expands into after it settles successfully
    /// (HM-41 A1: "An action may expand into new actions after it runs;
    /// expanded actions obey cycle and output-conflict validation").
    /// Called exactly once per settled build with the same [`ExecCtx`]
    /// contract as [`Action::run`] (scratch dir, driver, sink,
    /// cancellation); the returned actions enter the live graph only
    /// after the HM-12 invariants re-validate over the union graph —
    /// duplicate ids, unknown deps, cycles and output conflicts reject
    /// the whole batch with the registered diagnostic. Default: no
    /// expansion.
    fn expand(&self, ctx: &ExecCtx) -> Vec<Arc<dyn Action>> {
        let _ = ctx;
        Vec::new()
    }

    /// Executes the action. A cached action's `run` is never called (the
    /// scheduler short-circuits before invocation, A.6).
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code; the scheduler journals
    /// it and cancels every downstream action.
    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic>;
}
