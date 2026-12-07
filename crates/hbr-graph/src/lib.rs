//! hobereau's action graph (docs/ARCHITECTURE.md A.6): the [`Action`]
//! trait with its declared surface (kind, inputs, output slots, weight,
//! cost hint), the validated [`ActionGraph`] with topological waves, the
//! tokio [`Scheduler`] with cache short-circuit and cancellation, and the
//! deterministic [`plan_json`] / [`plan_dot`] dumps.
//!
//! The journal is not this crate's: every state change is a typed
//! [`hbr_events::Event`] emitted into an [`hbr_events::Journal`] (ADR-0007,
//! the single observability seam; the v1 §9 schema migrated there at
//! HM-11). A cached action's `run` is never called; a failed action
//! cancels its downstream while independent branches finish.

#![deny(missing_docs)]

mod action;
mod error;
mod graph;
mod plan;
mod schedule;

pub use action::{
    Action, ActionId, ActionInput, ActionKind, ActionOutput, ActionWeight, ExecCtx, OutputSlot,
};
pub use error::{GraphError, GraphResult};
pub use graph::ActionGraph;
pub use plan::{plan_dot, plan_json};
pub use schedule::{RunReport, Scheduler};
