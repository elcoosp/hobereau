//! Repository automation for hobereau: the CI-gates runner, the
//! milestone-docs checker, the release pipeline and the pinned corpus
//! (HM-03, HM-32, HM-33; ROADMAP section C.1 step 6).
//!
//! The crate is the only non-product crate in the workspace: it gives every
//! agent session one local command that mirrors CI (`cargo xtask gates`,
//! HM-03 A2), one command that keeps the milestone files honest against
//! the ROADMAP index (`cargo xtask docs-check`, HM-03 A4), the release
//! pipeline (`cargo xtask release`, HM-32) — the staged artifacts, the
//! `SHA256SUMS` manifest, the `CycloneDX` SBOM and the double-build
//! reproducibility verdict behind the tag-triggered release workflow —
//! and, since HM-33, the pinned corpus (`cargo xtask corpus`): the
//! macOS-CI-only R0 run over the `SwiftPM` sample with its claims-ledger
//! stub.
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
//! - [`error`]: the typed error enum mapped into registry diagnostics
//!   (`HBR-1001`..`HBR-1005`, allocated to `xtask` in the append-only
//!   registry).

pub mod corpus;
pub mod docs_check;
pub mod error;
pub mod gates;
pub mod release;
