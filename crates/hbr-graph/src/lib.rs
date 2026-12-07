//! hobereau's action graph (docs/ARCHITECTURE.md A.6): the [`Action`]
//! trait with its declared surface (kind, inputs, output slots, weight,
//! cost hint), the validated [`ActionGraph`], the tokio ready-queue
//! [`Scheduler`] with a [`CacheProvider`] short-circuit, a GNU jobserver
//! (fifo style), fail-fast / keep-going policies and cancellation that
//! kills process groups (HM-13), and the deterministic [`plan_json`] /
//! [`plan_dot`] dumps.
//!
//! The journal is not this crate's: every state change is a typed
//! [`hbr_events::Event`] emitted into an [`hbr_events::Journal`] (ADR-0007,
//! the single observability seam; the v1 §9 schema migrated there at
//! HM-11). A cached action's `run` is never called; a failed action
//! cancels its downstream while independent branches finish (or aborts
//! the run under [`FailurePolicy::FailFast`]).

#![deny(missing_docs)]

mod action;
mod cache;
mod cancel;
mod error;
mod graph;
mod jobserver;
mod plan;
mod schedule;

pub use action::{
    Action, ActionId, ActionInput, ActionKind, ActionOutput, ActionWeight, ExecCtx, OutputSlot,
};
pub use cache::{CacheLookup, CacheProvider, CasCache};
pub use cancel::{CancelOutcome, CancelToken};
pub use error::{GraphError, GraphResult};
pub use graph::ActionGraph;
pub use jobserver::{Jobserver, JobserverClient};
pub use plan::{plan_dot, plan_json};
pub use schedule::{FailurePolicy, RunReport, Scheduler};
