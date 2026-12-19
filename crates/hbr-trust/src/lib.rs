//! Sandbox and trust model for hobereau scripts and plugins
//! (docs/ARCHITECTURE.md A.5/D11, HM-52; sandbox technology decision:
//! ADR-0021).
//!
//! Milestone pins, quoted verbatim from `milestones/HM-52.md`:
//!
//! > **A1** "Script phases are denied by default with a diagnostic naming
//! > the phase and the setting that enables it."
//! > **A2** "A declared-IO script in declared mode is cached by its
//! > declared inputs and its outputs replayed from CAS (invocation-counter
//! > test)."
//! > **A3** "The generated sandbox profile is deterministic and denies
//! > network and undeclared writes (golden)."
//! > **A4** "trusted entries are keyed by script digest; editing the
//! > script revokes trust."
//!
//! The crate resolves the v1 fail-closed script fence
//! (`hbr_model::ScriptPhase::ensure_execution_allowed`, `HBR-0419`) with
//! an explicit trust model:
//!
//! - [`TrustMode`] — the `scripts.mode` config vocabulary: `deny` (the
//!   fail-closed default), `declared`, `trusted` ([`mode`]).
//! - [`decide_phase`] / [`decide_rule`] — the trust decision for one
//!   record; deny names the phase and the setting (`HBR-2801`), declared
//!   carries the [`SandboxPolicy`], trusted consults the digest
//!   allowlist ([`decision`]).
//! - [`SandboxPolicy`] — the deterministic SBPL profile generator and the
//!   `sandbox-exec` argv wrapper (macOS; the Linux T2 lane runs the same
//!   decision machinery unwrapped, ADR-0021 §3) ([`profile`]), plus the
//!   stderr violation scan with the denied path where obtainable
//!   ([`violation`]).
//! - [`run_declared`] / [`ScriptSpec`] — the CAS-cached script action
//!   over the [`hbr_exec::ToolDriver`] seam: keyed by script digest,
//!   declared input digests, env whitelist and tool fingerprints; outputs
//!   replayed from CAS; `alwaysOutOfDate` never cached ([`action`]).
//! - [`TrustStore`] — the digest-keyed trust entries, persisted as TOML;
//!   editing the script changes the digest and revokes the trust
//!   ([`trust_store`]).
//!
//! FENCE (HM-52): no network allowances, no sudo — the generated profile
//! denies `network*` last and the crate never elevates. Sandboxing
//! trusted-mode scripts is future scope: trusted entries deliberately
//! opt out of the sandbox.

pub mod action;
pub mod decision;
pub mod error;
pub mod mode;
pub mod profile;
pub mod trust_store;
pub mod violation;

pub use action::{ScriptOutcome, ScriptSpec, run_declared};
pub use decision::{ScriptExecution, decide_phase, decide_rule, phase_label};
pub use error::{TrustError, TrustResult};
pub use mode::TrustMode;
pub use profile::SandboxPolicy;
pub use trust_store::{TRUST_STORE_SCHEMA_VERSION, TrustEntry, TrustStore};
pub use violation::{Violation, scan_stderr, violation_detail};

/// The `scripts.mode` config key the modes map from (the `hbr-model`
/// schema default is `"deny"`).
pub const SCRIPTS_MODE_SETTING: &str = "scripts.mode";
