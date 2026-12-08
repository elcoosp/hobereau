//! The link seam for `hobereau` (docs/ARCHITECTURE.md §5.5, §12 HM-10,
//! HM-26, HM-27): the [`Linker`] trait with the [`Ld64Linker`] and the
//! [`PeregrineLinker`] (peregrine's `pgr` CLI subprocess — §2 firewall:
//! no `pgr-*` crate deps, no daemon protocol), the backend policy with
//! journaled fallbacks (A2) and the double-link verify (A3), the typed
//! request surface ([`LinkRequest`], [`LinkFlags`], [`LinkLibrary`],
//! [`SearchPath`]), the A.6 `link`-domain key ([`link_key`], HM-26
//! A2) and the peregrine consumption surface (HM-27): the pgr argv
//! tail (`-cache`, `-verify`, `--time-json`, `--trace`), the machine
//! output parsers ([`parse_time_json`], [`parse_trace_json`],
//! [`decode_dependency_info`]), the `peregrine.lock` pin
//! ([`PeregrinePin`]) and the upstream-gap register
//! ([`upstream_gaps`]).
//!
//! Plan pins carried by this crate:
//! - HM-10 A1: explicit `backend = "peregrine"` never falls back to ld64;
//!   probe failure fails closed with remediation.
//! - HM-10 A2: `backend = "auto"` journals the chosen backend and, on
//!   fallback, an explicit reason event.
//! - HM-10 A3: verify mode double-links and compares digests; mismatch is
//!   an HBR error, equality sets `byte_identity = true`.
//! - HM-26 A1: "Unknown linker flags are refused with a fix string,
//!   never silently dropped."
//! - HM-26 A2: "Link keys include object digests in order, SDK and
//!   toolchain fingerprints and typed flags; reordering archive inputs
//!   changes the key."
//! - HM-26 A3: "ld64 argv is golden-stable and root-independent."
//! - HM-27 A1: "Explicit backend=peregrine never falls back to ld64;
//!   probe failure fails closed with remediation."
//! - HM-27 A2: "backend=auto journals the chosen backend and, on
//!   fallback, an explicit reason event."
//! - HM-27 A3: "Verify mode double-links and compares digests; mismatch
//!   is an HBR error, equality sets `byte_identity` = true."
//! - HM-27 A4: "pgr --time-json output parses into link phase events
//!   (golden from recorded real output)."
//! - HM-27 A5: "The `-dependency_info` output decodes and its input list
//!   equals the declared link inputs."
//!
//! Unknown-flag and unsupported-library-kind refusals, the Mach-O probe
//! parse and the strict `pgr-verify` face are the verifier-first culture
//! peregrine demands; the Mach-O inspection uses the approved `object`
//! crate, not pgr-format (§2). The DAG (§3) allows only `hbr-diag`,
//! `hbr-fs`, `hbr-cas`, `hbr-graph` and `hbr-toolchain` dependencies; the
//! `ToolDriver`/`FixtureSet` seams reach this crate through the
//! `hbr-toolchain` re-export (fixtures is the test-support crate the
//! harness allows).
//!
//! Debug info phase 1: DWARF stays in .o + linker debug map; dSYM
//! generation and peregrine's stabs gap are FENCE (§5.5). Ad-hoc
//! signatures: both linkers already emit them; hobereau does not re-sign
//! in phase 1.

#![deny(missing_docs)]

mod dep_info;
mod error;
mod gaps;
mod key;
mod ld64;
mod linker;
mod peregrine;
mod pin;
mod request;
mod session;
mod time_json;

pub use dep_info::{DependencyInfo, decode_dependency_info};
pub use error::{LinkError, LinkResult};
pub use gaps::{UpstreamGap, upstream_gaps};
pub use key::{LinkKeyConfig, link_key};
pub use ld64::Ld64Linker;
pub use linker::{LinkOutput, Linker, LinkerCaps, LinkerId};
pub use peregrine::{MIN_CONTRACT_VERSION, PeregrineLinker, PgrLinkOptions};
pub use pin::PeregrinePin;
pub use request::{
    LinkFlags, LinkInput, LinkLibrary, LinkRequest, OutputKind, SearchPath, SearchPathKind,
    build_ld64_argv, build_pgr_argv, key_argv,
};
pub use session::{BackendConfig, LinkSession, verify_identity};
pub use time_json::{LinkPhase, TimeReport, TraceSpan, parse_time_json, parse_trace_json};
