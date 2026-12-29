//! hbr-plugin — out-of-process plugin host (HM-112) and lint actions
//! (HM-115).
//!
//! Third-party rules without unsafe code or dylib loading: plugins are
//! executables speaking a versioned JSON-RPC protocol over stdio
//! ([`protocol`]), declared in `hobereau.toml` with a pinned digest
//! ([`manifest`]), sandboxed by the trust model (HM-52), with outputs
//! declared and cached.
//!
//! The host ([`host`]) verifies the pinned digest before every spawn
//! (A1), negotiates the protocol version (A3), checks capability grants
//! and drives the [`hbr_exec::ToolDriver`] seam. Plugin-defined actions
//! join the real build graph as [`GraphPluginAction`] nodes (A2): keys
//! from declared inputs and the plugin digest, outputs cached under
//! `hbr_cas::Domain::Plugin`. The SDK harness for plugin authors lives
//! in `hbr-plugin-sdk` (A4).
//!
//! The lint face (HM-115) runs the named linters — `SwiftLint`,
//! swift-format, clang-format, clang-tidy — as cached graph actions
//! ([`LintAction`]) keyed by tool, config and file digests, parses the
//! reporter output into diagnostics with spans ([`parse_swiftlint_report`],
//! [`parse_lines_report`]), applies formatter fixes atomically
//! ([`fmt_write`]), consults the changed files since a base
//! ([`changed_files_since`]) and feeds the warnings baseline ratchet
//! ([`check_lint_baseline`]).

/// The byte cap for JSON parse inputs (16 MiB).
pub(crate) const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Refuses an input past [`MAX_JSON_BYTES`], naming the parse limit.
pub(crate) fn check_json_size(actual: usize) -> Result<(), String> {
    if actual > MAX_JSON_BYTES {
        return Err(format!(
            "the input is {} bytes over the {MAX_JSON_BYTES}-byte parse limit",
            actual - MAX_JSON_BYTES
        ));
    }
    Ok(())
}

pub mod action;
pub mod error;
pub mod host;
pub mod lint;
pub mod lint_report;
pub mod manifest;
pub mod protocol;

pub use action::{GraphPluginAction, action_host};
pub use error::{PluginError, PluginResult};
pub use host::{PerformOutcome, PluginHost};
pub use lint::{
    FmtOutcome, LintAction, LintReport, LintSpec, LintTool, changed_files_since,
    check_lint_baseline, fmt_write, render_lint_baseline, run_lint,
};
pub use lint_report::{lint_report_value, parse_lines_report, parse_swiftlint_report};
pub use manifest::{Capability, PluginActionSpec, PluginDeclaration, plugin_name_valid};
pub use protocol::{Handshake, PROTOCOL_VERSION};
