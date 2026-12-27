//! The `hobereau` CLI crate (HM-30, extended by HM-31 and HM-32): the A.11
//! v0.1 surface `doctor | plan | build | clean | cache | verify | why |
//! graph | diff | explain` wired over the workspace crates — the layered
//! config (HM-20), the `SwiftPM` import and lowering (HM-23), the compile
//! actions (HM-25), the §5.5 link policy (HM-27), the deterministic bundle
//! assembly as a cached action (HM-29), the scheduler with cutoff and
//! persistent state (HM-13..HM-15), the R0 cross-root verify, the
//! reason-chain `why`, the DAG renders (`graph`), the artifact differ
//! (`diff`) and the diagnostic long-form text (`explain`) (HM-31) — with
//! the A.11 exit codes, the one-final-JSON contract and the `tool_exec`
//! journal evidence. Since HM-32 the `--version --json` interaction
//! carries the release metadata report (crate version, baked git sha,
//! schema versions). HM-54 adds the onboarding commands `init` and
//! `import-report` — both dispatch before the pipeline stage because they
//! serve directories that carry no manifest yet.

#![deny(missing_docs)]

pub mod bsp;
pub mod build_diff;
pub mod build_info;
pub mod casproxy;
pub mod ci;
pub mod cli;
pub mod completions;
pub mod config;
pub mod config_cmd;
pub mod daemon;
pub mod diff;
pub mod doc;
pub mod env_cmd;
pub mod error;
pub mod explain;
pub mod external;
pub mod generate;
pub mod graph;
pub mod help_topics;
pub mod init;
pub mod journal;
pub mod pipeline;
pub mod plugin_cmd;
pub mod preimage;
pub mod profile;
pub mod project;
pub mod query;
pub mod replan;
pub mod sdk;
pub mod ship;
pub mod status;
pub mod style;
pub mod suggest;
pub mod support;
pub mod test_cmd;
pub mod timing;
pub mod tui;
pub mod unstable;
pub mod upgrade;
pub mod verify;
pub mod version;
pub mod why;
pub mod workspace;
pub mod xcodebuild;

pub use build_info::resolve_git_sha;
pub use cli::{CacheCommand, run_argv, run_argv_with_output};
pub use completions::ManPage;
pub use config::ResolvedConfig;
pub use error::{CliError, CliResult};
pub use graph::GraphFormat;
pub use journal::JournalDriver;
pub use pipeline::Pipeline;
pub use query::Selection;
pub use status::StatusReport;
pub use version::version_report;
