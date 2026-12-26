//! Repository automation for hobereau: the CI-gates runner, the
//! milestone-docs checker, the release pipeline, the pinned corpus
//! (HM-03, HM-32, HM-33; ROADMAP section C.1 step 6), the settings
//! oracle (HM-39) and the argv oracle (HM-40).
//!
//! The crate is the only non-product crate in the workspace: it gives every
//! agent session one local command that mirrors CI (`cargo xtask gates`,
//! HM-03 A2), one command that keeps the milestone files honest against
//! the ROADMAP index (`cargo xtask docs-check`, HM-03 A4), the release
//! pipeline (`cargo xtask release`, HM-32) — the staged artifacts, the
//! `SHA256SUMS` manifest, the `CycloneDX` SBOM and the double-build
//! reproducibility verdict behind the tag-triggered release workflow —
//! the pinned corpus (`cargo xtask corpus`, HM-33): the macOS-CI-only R0
//! run over the `SwiftPM` sample with its claims-ledger stub — and, since
//! HM-39, the settings oracle (`cargo xtask oracle`): the recorded
//! `xcodebuild -showBuildSettings -json` captures, the parity engine over
//! the `hbr-model` resolution, the shrink-only ratchet and the one-command
//! refresh. Since HM-40, the argv oracle (`cargo xtask argv-oracle`):
//! the recorded llbuild build manifests (ADR-0018), the argv normalizer,
//! the conformance engine over the planned invocations synthesized
//! through the real seams, the shrink-only ratchet and the one-command
//! refresh.
//!
//! # Layout
//!
//! - [`gates`]: the ordered G0-G7 gate list and a first-failure runner.
//! - [`docs_check`]: front-matter and ROADMAP-index validation for
//!   `milestones/HM-NN.md`.
//! - [`release`]: the HM-32 release pipeline (matrix, checksums, SBOM,
//!   rebuild verdict) over the [`hbr_exec`] spawn seam.
//! - [`corpus`]: the HM-33 pinned corpus (manifest validation, the
//!   macOS-only R0 run over the `SwiftPM` sample, the claims-ledger stub).
//! - [`oracle`]: the HM-39 settings oracle (tuple manifest, capture
//!   schema, parity engine, shrink-only ratchet, one-command refresh).
//! - [`argv_oracle`]: the HM-40 argv oracle (recorded llbuild build
//!   manifests per ADR-0018, the argv normalizer, the planned-side
//!   synthesis through the real seams, the conformance report and the
//!   shrink-only ratchet).
//! - [`fuzz`]: the HM-118 fuzz-program manager — the `fuzz/manifest.toml`
//!   inventory, the parser-crate detector, the `cargo xtask fuzz-check`
//!   repository check (A1 coverage, A2 limits tests, A4 minimized corpora)
//!   and the stable corpus replay through the real parser seams.
//! - [`error`]: the typed error enum mapped into registry diagnostics
//!   (`HBR-1001`..`HBR-1005`, allocated to `xtask` in the append-only
//!   registry).
//! - [`docs_site`]: the HM-117 documentation-site engine — reference
//!   pages generated from code (`command_tree`, the config schema, the
//!   registry, the journal events), the staleness check, the link check,
//!   the fixture-project snippet runner and the version selector.
//! - [`security`]: the HM-123 security-audit engine — the STRIDE
//!   threat-model matrix (`security/threat-model.toml`, every
//!   untrusted-input entry point existence-resolved to a test or fuzz
//!   target), the supply-chain coverage check (`supply-chain/config.toml`)
//!   and the release-artifact supply check.
//! - [`wwdc`]: the HM-128 annual platform-adoption harness — the
//!   playbook's `cycle-files` inventory (`docs/playbooks/annual-cycle.md`),
//!   the per-file `sdk-stamp` extraction, the SDK-version probe through
//!   the `hbr-exec` driver seam, the one-PR cycle report and the
//!   staleness gate.

pub mod api;
pub mod argv_oracle;
pub mod bench;
pub mod canary;
pub mod corpus;
pub mod docs_check;
pub mod docs_site;
pub mod error;
pub mod fuzz;
pub mod ga;
pub mod gates;
pub mod gen_monorepo;
pub mod mutants;
pub mod oracle;
pub mod parity;
pub mod release;
pub mod scoreboard;
pub mod security;
pub mod wwdc;
