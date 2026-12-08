//! The release metadata report (HM-32 A2): what
//! `hobereau --version --json` prints as the one-final-JSON object —
//! the crate version, the git sha baked by `build.rs` at compile time and
//! the schema versions of the append-only contracts (the journal event
//! schema and the `hobereau.toml` config schema).

use hbr_events::JOURNAL_SCHEMA;
use hbr_model::CONFIG_SCHEMA_VERSION;

/// The `HBR_BUILD_SHA` value `build.rs` bakes in: the resolved checkout
/// commit, or the literal `unknown` for a build without a `.git` directory
/// (a release tarball). The tests assert the shape, never the value.
pub const GIT_SHA: &str = env!("HBR_BUILD_SHA");

/// Builds the version report: `version` is the crate version, `git_sha`
/// the baked commit, `schemas` the two append-only contract versions
/// (`JOURNAL_SCHEMA`, `CONFIG_SCHEMA_VERSION`). Deterministic for one
/// binary — no wall clock, no environment probes at runtime.
#[must_use]
pub fn version_report() -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "git_sha": GIT_SHA,
        "schemas": {
            "journal": JOURNAL_SCHEMA,
            "config": CONFIG_SCHEMA_VERSION,
        },
    })
}
