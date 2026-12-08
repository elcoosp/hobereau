//! The `hobereau` CLI crate (HM-30, extended by HM-31): the A.11 v0.1
//! surface `doctor | plan | build | clean | cache | verify | why | graph
//! | diff | explain` wired over the workspace crates — the layered
//! config (HM-20), the `SwiftPM` import and lowering (HM-23), the
//! compile actions (HM-25), the §5.5 link policy (HM-27), the
//! deterministic bundle assembly as a cached action (HM-29), the
//! scheduler with cutoff and persistent state (HM-13..HM-15) and — since
//! HM-31 — the R0 cross-root verify, the reason-chain `why`, the DAG
//! renders (`graph`), the artifact differ (`diff`) and the diagnostic
//! long-form text (`explain`) — with the A.11 exit codes, the
//! one-final-JSON contract and the `tool_exec` journal evidence.

#![deny(missing_docs)]

pub mod cli;
pub mod config;
pub mod diff;
pub mod error;
pub mod explain;
pub mod graph;
pub mod journal;
pub mod pipeline;
pub mod project;
pub mod style;
pub mod verify;
pub mod why;

pub use cli::{CacheCommand, run_argv, run_argv_with_output};
pub use config::ResolvedConfig;
pub use error::{CliError, CliResult};
pub use graph::GraphFormat;
pub use journal::JournalDriver;
pub use pipeline::Pipeline;
