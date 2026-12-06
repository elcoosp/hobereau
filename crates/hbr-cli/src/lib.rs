//! The `hobereau` CLI crate (docs/ARCHITECTURE.md §12 HM-12): the
//! doctor/plan/build/link/verify/clean commands wired over the workspace
//! crates — probe + fingerprint (HM-06), canonical model lowering
//! (HM-07/HM-08), compile actions (HM-09), the §5.5 link policy (HM-10),
//! deterministic bundle assembly (HM-11) — with the §7 exit codes and the
//! one-final-JSON contract (A4).

#![deny(missing_docs)]

pub mod cli;
pub mod error;
pub mod pipeline;
pub mod project;

pub use cli::run_argv;
pub use error::{CliError, CliResult};
pub use pipeline::Pipeline;
