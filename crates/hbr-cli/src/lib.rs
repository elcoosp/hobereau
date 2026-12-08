//! The `hobereau` CLI crate (HM-30): the `doctor | plan | build | clean |
//! cache` commands wired over the workspace crates — the layered config
//! (HM-20), the `SwiftPM` import and lowering (HM-23), the compile actions
//! (HM-25), the §5.5 link policy (HM-27), the deterministic bundle
//! assembly as a cached action (HM-29) and the scheduler with cutoff and
//! persistent state (HM-13..HM-15) — with the A.11 exit codes, the
//! one-final-JSON contract and the `tool_exec` journal evidence.

#![deny(missing_docs)]

pub mod cli;
pub mod config;
pub mod error;
pub mod journal;
pub mod pipeline;
pub mod project;
pub mod style;

pub use cli::{CacheCommand, run_argv, run_argv_with_output};
pub use config::ResolvedConfig;
pub use error::{CliError, CliResult};
pub use journal::JournalDriver;
pub use pipeline::Pipeline;
