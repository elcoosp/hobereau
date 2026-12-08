//! Repository automation for hobereau: the CI-gates runner, the
//! milestone-docs checker and the release pipeline (HM-03, ROADMAP section
//! C.1 step 6).
//!
//! The crate is the only non-product crate in the workspace: it gives every
//! agent session one local command that mirrors CI (`cargo xtask gates`,
//! HM-03 A2), one command that keeps the milestone files honest against
//! the ROADMAP index (`cargo xtask docs-check`, HM-03 A4) and — since
//! HM-32 — the release pipeline (`cargo xtask release`): the staged
//! artifacts, the `SHA256SUMS` manifest, the `CycloneDX` SBOM and the
//! double-build reproducibility verdict behind the tag-triggered release
//! workflow.
//!
//! # Layout
//!
//! - [`gates`]: the ordered G0-G7 gate list and a first-failure runner.
//! - [`docs_check`]: front-matter and ROADMAP-index validation for
//!   `milestones/HM-NN.md`.
//! - [`release`]: the HM-32 release pipeline (matrix, checksums, SBOM,
//!   rebuild verdict) over the [`hbr_exec`] spawn seam.
//! - [`error`]: the typed error enum mapped into registry diagnostics
//!   (`HBR-1001`..`HBR-1005`, allocated to `xtask` in the append-only
//!   registry).

pub mod docs_check;
pub mod error;
pub mod gates;
pub mod release;
