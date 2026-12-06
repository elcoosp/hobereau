//! The link seam for `hobereau` (docs/ARCHITECTURE.md §5.5, §12 HM-10):
//! the [`Linker`] trait with the [`Ld64Linker`] and the
//! [`PeregrineLinker`] (peregrine's `pgr` CLI subprocess — §2 firewall:
//! no `pgr-*` crate deps, no daemon protocol), the backend policy with
//! journaled fallbacks (A2) and the double-link verify (A3).
//!
//! Plan pins carried by this crate:
//! - A1: explicit `backend = "peregrine"` never falls back to ld64; probe
//!   failure fails closed with remediation.
//! - A2: `backend = "auto"` journals the chosen backend and, on fallback,
//!   an explicit reason event.
//! - A3: verify mode double-links and compares digests; mismatch is an HBR
//!   error, equality sets `byte_identity = true`.
//! - A4: unknown linker flags are refused with a fix string, never
//!   silently dropped.
//!
//! Unknown-flag refusals and the Mach-O probe parse are the verifier-first
//! culture peregrine demands; the Mach-O inspection uses the approved
//! `object` crate, not pgr-format (§2). The DAG (§3) allows only
//! `hbr-diag`, `hbr-fs`, `hbr-graph` and `hbr-toolchain` dependencies; the
//! `ToolDriver`/`FixtureSet` seams reach this crate through the
//! `hbr-toolchain` re-export.
//!
//! Debug info phase 1: DWARF stays in .o + linker debug map; dSYM
//! generation and peregrine's stabs gap are FENCE (§5.5). Ad-hoc
//! signatures: both linkers already emit them; hobereau does not re-sign
//! in phase 1.

#![deny(missing_docs)]

mod error;
mod ld64;
mod linker;
mod peregrine;
mod request;
mod session;

pub use error::{LinkError, LinkResult};
pub use ld64::Ld64Linker;
pub use linker::{LinkOutput, Linker, LinkerCaps, LinkerId};
pub use peregrine::PeregrineLinker;
pub use request::{LinkFlags, LinkInput, LinkRequest, OutputKind, build_ld64_argv};
pub use session::{BackendConfig, LinkSession, verify_identity};
