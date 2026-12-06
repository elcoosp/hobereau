//! hobereau's action graph (docs/ARCHITECTURE.md §5.3): the [`Action`]
//! trait, the validated [`ActionGraph`] with topological waves, the tokio
//! [`Scheduler`] with cache short-circuit and cancellation, the NDJSON
//! [`Journal`] (§9 schema) and the deterministic [`plan_json`] dump.
//!
//! A cached action's `run` is never called; a failed action cancels its
//! downstream while independent branches finish; every state change is
//! journalled with the §9 field order.

#![deny(missing_docs)]

mod action;
mod error;
mod graph;
mod journal;
mod plan;
mod schedule;

pub use action::{Action, ActionId, ActionOutput, ExecCtx};
pub use error::{GraphError, GraphResult};
pub use graph::ActionGraph;
pub use journal::{Journal, JournalEvent};
pub use plan::plan_json;
pub use schedule::{RunReport, Scheduler};
