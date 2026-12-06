//! The single process seam for hobereau (docs/ARCHITECTURE.md A.6 Tools;
//! HM-07): every external process rides a [`ToolDriver`], the production
//! [`RealDriver`] kills timed-out children with their whole process group,
//! the [`EnvPolicy`] whitelist is exactly what a tool child sees, and the
//! [`RecordingDriver`] renders deterministic NDJSON tool logs.
//!
//! No crate outside hbr-exec calls `std::process::Command`; a repository
//! test (`tests/pins.rs` A1) enforces the seam. The v1 seam types
//! (`ToolDriver`/`ToolRequest`/`ToolResponse` in hbr-fixtures) moved here;
//! hbr-fixtures re-exports them for its [`crate::ToolDriver`]
//! implementations and downstream crates reach the seam through
//! hbr-exec (or the hbr-toolchain re-export, which drops its fixtures
//! dependency entirely).
//!
//! HM-07: `hbr-exec` — `ToolDriver`, `RealDriver`, process groups, env
//! policy.
#![deny(missing_docs)]

pub mod driver;
pub mod error;
pub mod model;
pub mod policy;
pub mod real;
pub mod recording;

pub use driver::{JobHook, JobToken, RunningChild, RunningTool, ToolDriver, WAIT_POLL};
pub use error::ExecError;
pub use model::{OutputLimits, ToolRequest, ToolResponse};
pub use policy::{EnvPolicy, EnvPolicyBuilder};
pub use real::RealDriver;
pub use recording::RecordingDriver;
