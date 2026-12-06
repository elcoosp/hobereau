//! The `hbr-swiftpm` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0501`…`HBR-0506`, docs/ARCHITECTURE.md §8).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0501`: `Package.swift` could not be read.
    pub const MANIFEST_UNREADABLE: u16 = 501;
    /// `HBR-0502`: unpinned remote dependency (A2: fail closed).
    pub const UNPINNED_REMOTE: u16 = 502;
    /// `HBR-0503`: `Package.resolved` is invalid.
    pub const RESOLVED_INVALID: u16 = 503;
    /// `HBR-0504`: the `dump-package` subprocess failed.
    pub const DUMP_FAILED: u16 = 504;
    /// `HBR-0505`: the `dump-package` output does not match the schema.
    pub const DUMP_OUTPUT_INVALID: u16 = 505;
    /// `HBR-0506`: the package target graph is invalid.
    pub const TARGET_GRAPH_INVALID: u16 = 506;
}

/// Errors raised by `hbr-swiftpm` loading and lowering. Every variant maps
/// to a registered HBR code via [`SwiftpmError::diagnostic`] (§8
/// convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SwiftpmError {
    /// `Package.swift` (or the package root) could not be read.
    #[error("Package.swift could not be read: {detail}")]
    ManifestUnreadable {
        /// The path and the underlying problem.
        detail: String,
    },
    /// A remote dependency has no pin in `Package.resolved` — phase 1
    /// fails closed on unpinned remote dependencies (A2).
    #[error("unpinned remote dependency: {detail}")]
    UnpinnedRemote {
        /// The dependency identity that lacks a pin.
        detail: String,
    },
    /// `Package.resolved` does not match the v1/v2 pin schema.
    #[error("Package.resolved is invalid: {detail}")]
    ResolvedInvalid {
        /// What is wrong with the resolved file.
        detail: String,
    },
    /// The `swift package dump-package` subprocess reported failure.
    #[error("dump-package failed: {detail}")]
    DumpFailed {
        /// The exit code and captured stderr.
        detail: String,
    },
    /// The `dump-package` JSON does not match the documented schema.
    #[error("dump-package output is invalid: {detail}")]
    DumpOutputInvalid {
        /// The missing or mis-shaped field.
        detail: String,
    },
    /// The target graph cannot lower: duplicate names, dangling
    /// dependencies, unknown platform tokens.
    #[error("package target graph is invalid: {detail}")]
    TargetGraphInvalid {
        /// The offending target, dependency or token.
        detail: String,
    },
}

impl SwiftpmError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0501` unreadable manifest, `HBR-0502` unpinned remote,
    /// `HBR-0503` invalid resolved, `HBR-0504` dump failure, `HBR-0505`
    /// invalid dump output, `HBR-0506` invalid target graph.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            SwiftpmError::ManifestUnreadable { detail } => (
                codes::MANIFEST_UNREADABLE,
                format!("Package.swift could not be read: {detail}"),
                "check that Package.swift exists at the package root and is readable",
                detail,
            ),
            SwiftpmError::UnpinnedRemote { detail } => (
                codes::UNPINNED_REMOTE,
                format!("unpinned remote dependency: {detail}"),
                "pin the dependency in Package.resolved (swift package resolve); phase 1 fails \
                 closed on unpinned remote dependencies",
                detail,
            ),
            SwiftpmError::ResolvedInvalid { detail } => (
                codes::RESOLVED_INVALID,
                format!("Package.resolved is invalid: {detail}"),
                "regenerate Package.resolved with swift package resolve; the file must be the \
                 v1 object.pins or v2 pins JSON schema",
                detail,
            ),
            SwiftpmError::DumpFailed { detail } => (
                codes::DUMP_FAILED,
                format!("dump-package failed: {detail}"),
                "the dump-package subprocess reported failure; check the manifest for syntax \
                 errors and that swift is on the scrubbed PATH",
                detail,
            ),
            SwiftpmError::DumpOutputInvalid { detail } => (
                codes::DUMP_OUTPUT_INVALID,
                format!("dump-package output is invalid: {detail}"),
                "the dump-package JSON does not match the documented schema; regenerate it \
                 with a current swift toolchain",
                detail,
            ),
            SwiftpmError::TargetGraphInvalid { detail } => (
                codes::TARGET_GRAPH_INVALID,
                format!("package target graph is invalid: {detail}"),
                "check for duplicate target names and dependencies that reference undeclared \
                 targets or products",
                detail,
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-swiftpm")
            .with_context("detail", detail.clone())
    }
}

/// Convenience alias for `hbr-swiftpm` results.
pub type SwiftpmResult<T> = Result<T, SwiftpmError>;

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                SwiftpmError::ManifestUnreadable {
                    detail: "missing".to_owned(),
                },
                "HBR-0501",
            ),
            (
                SwiftpmError::UnpinnedRemote {
                    detail: "swift-log".to_owned(),
                },
                "HBR-0502",
            ),
            (
                SwiftpmError::ResolvedInvalid {
                    detail: "no pins".to_owned(),
                },
                "HBR-0503",
            ),
            (
                SwiftpmError::DumpFailed {
                    detail: "exit 70".to_owned(),
                },
                "HBR-0504",
            ),
            (
                SwiftpmError::DumpOutputInvalid {
                    detail: "no name".to_owned(),
                },
                "HBR-0505",
            ),
            (
                SwiftpmError::TargetGraphInvalid {
                    detail: "duplicate".to_owned(),
                },
                "HBR-0506",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-swiftpm")
            );
        }
    }
}
