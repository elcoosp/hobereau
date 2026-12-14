//! The single process-spawn seam for hobereau (docs/ARCHITECTURE.md §5.4,
//! HM-07, ADR-0001): every external process in the workspace rides the
//! [`ToolDriver`] trait, the [`RealDriver`] is the only sanctioned
//! `std::process::Command` site, [`EnvPolicy`] emits the §6 whitelist, and
//! the [`RecordingDriver`] produces the deterministic NDJSON tool log.
//! Since HM-40 the crate also ingests *recorded* tool invocations from
//! the outside: [`manifest`] parses the llbuild build manifest inside the
//! build description bundle (ADR-0018) into the argv the Apple build
//! system ran — the oracle side of the HM-40 conformance report.
//!
//! # Invariants (pinned by `crates/hbr-exec/tests`)
//!
//! - **A1** — no process spawns outside `crates/hbr-exec/src`
//!   (`tests/repo_spawn_seam.rs` scans the repository).
//! - **A2** — a child that exceeds its timeout is killed together with its
//!   whole process group; the call returns the typed `HBR-1007` diagnostic.
//! - **A3** — the child environment equals the [`EnvPolicy`] whitelist
//!   exactly; `HBR_*` and unlisted variables are absent.
//! - **A4** — [`RecordingDriver`] output is deterministic: identical
//!   request sequences produce byte-identical logs.
//!
//! The jobserver token hook ([`TokenSource`]) is the seam the scheduler
//! (HM-13) implements to bracket spawns with jobslots.

#![deny(missing_docs)]

pub mod dap_process;
pub mod driver;
pub mod env;
pub mod error;
pub mod manifest;
pub mod real;
pub mod recording;
pub mod request;
pub mod response;
pub mod spawn;
pub mod token;

pub use driver::ToolDriver;
pub use env::EnvPolicy;
pub use error::ExecError;
pub use manifest::ManifestInvocation;
pub use real::{RealDriver, RunHandle, kill_process_group};
pub use recording::RecordingDriver;
pub use request::{Limits, ToolRequest};
pub use response::ToolResponse;
pub use spawn::{StreamingChild, spawn_detached, spawn_streaming};
pub use token::{NoTokens, TokenSource};
