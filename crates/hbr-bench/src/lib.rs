//! The hobereau performance-claims machinery (HM-65): every published
//! number has a script and a recorded ledger row, and regressions fail.
//!
//! # The pieces
//!
//! - [`ledger`]: the append-only bench ledger (`bench/ledger.jsonl`,
//!   schema `bench-ledger-v1`) — one row per recorded measurement, with
//!   machine stamps on hardware rows (HM-65 A3).
//! - [`claims`]: the `docs/CLAIMS.md` parser and validator — every claim
//!   row must cite a script path that exists and a ledger row that was
//!   recorded (HM-65 A1); `cargo xtask docs-check` fails otherwise.
//! - [`instruction`]: the deterministic Linux instruction-count gate —
//!   callgrind `Ir` totals per hot path compared against a checked-in
//!   baseline with a threshold (HM-65 A2); the callgrind capture rides
//!   Linux CI, the compare engine runs anywhere.
//! - [`scenario`]: the bench scenario matrix (corpus apps x {clean,
//!   no-op, body edit, interface edit, header edit, resource edit,
//!   link-only}) with the checked-in scripts under `tools/bench/
//!   scenarios/` (HM-65 A4).
//! - [`stamp`]: the machine-stamp probe (machine, OS, Xcode, toolchain)
//!   through an injected command runner — never a spawn outside the
//!   `hbr-exec` seam (HM-07 A1).
//! - [`stats`]: median-of-N with MAD, the hardware-run noise policy.
//! - [`error`]: the typed error enum mapped into the registry's
//!   `HBR-27xx` block (HM-65).

pub mod claims;
pub mod error;
pub mod instruction;
pub mod ledger;
pub mod scenario;
pub mod stamp;
pub mod stats;

pub use error::{BenchError, BenchResult};
