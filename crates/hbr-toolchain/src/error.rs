//! The `hbr-toolchain` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0305`…`HBR-0308`, docs/ARCHITECTURE.md §8).

use std::path::PathBuf;

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0305`: toolchain probe failed.
    pub const PROBE: u16 = 305;
    /// `HBR-0306`: required tool unavailable.
    pub const MISSING_TOOL: u16 = 306;
    /// `HBR-0307`: macOS SDK not found.
    pub const SDK_MISSING: u16 = 307;
    /// `HBR-0308`: toolchain fingerprint failed.
    pub const FINGERPRINT: u16 = 308;
}

/// Errors raised by `hbr-toolchain` operations. Every variant maps to a
/// registered HBR code via [`ToolchainError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum ToolchainError {
    /// The developer-dir probe failed: `DEVELOPER_DIR` is set to a missing
    /// path, or `xcode-select -p` failed/returned nothing.
    #[error("toolchain probe failed: {detail}")]
    Probe {
        /// What was probed and why it failed.
        detail: String,
    },
    /// A required tool binary is missing, unreadable, or could not be
    /// spawned at all.
    #[error("required tool is unavailable: {tool}")]
    MissingTool {
        /// The tool name (or the comma-joined missing set).
        tool: String,
        /// What exactly was attempted.
        detail: String,
    },
    /// No macOS SDK exists under the platform's SDKs directory.
    #[error("macOS SDK not found under {root}")]
    SdkMissing {
        /// The SDKs root that was searched.
        root: PathBuf,
    },
    /// Hashing the toolchain or SDK tree for a fingerprint failed I/O-wise.
    #[error("toolchain fingerprint failed: {path}")]
    Fingerprint {
        /// The tree that was being hashed.
        path: PathBuf,
        /// What exactly failed.
        detail: String,
    },
}

impl ToolchainError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0305` probe, `HBR-0306` missing tool, `HBR-0307` SDK missing,
    /// `HBR-0308` fingerprint.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, message, context) = match self {
            ToolchainError::Probe { detail } => (
                codes::PROBE,
                "set DEVELOPER_DIR to an existing Xcode/CLT directory or install the Command \
                 Line Tools",
                format!("toolchain probe failed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::MissingTool { tool, detail } => (
                codes::MISSING_TOOL,
                "check that the tool exists under the active toolchain's usr/bin; run hobereau \
                 doctor for the per-check report",
                format!("required tool is unavailable: {tool}"),
                vec![("tool", tool.clone()), ("detail", detail.clone())],
            ),
            ToolchainError::SdkMissing { root } => (
                codes::SDK_MISSING,
                "install a MacOSX SDK under \
                 <developer_dir>/Platforms/MacOSX.platform/Developer/SDKs or point DEVELOPER_DIR \
                 at a full Xcode",
                format!("macOS SDK not found under {}", root.display()),
                vec![("root", root.display().to_string())],
            ),
            ToolchainError::Fingerprint { path, detail } => (
                codes::FINGERPRINT,
                "check that the toolchain and SDK contents are readable; fingerprints hash \
                 every file",
                format!("toolchain fingerprint failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-toolchain");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-toolchain` results.
pub type ToolchainResult<T> = Result<T, ToolchainError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let variants = [
            ToolchainError::Probe {
                detail: "missing".to_owned(),
            },
            ToolchainError::MissingTool {
                tool: "swiftc".to_owned(),
                detail: "spawn".to_owned(),
            },
            ToolchainError::SdkMissing {
                root: PathBuf::from("/fake/SDKs"),
            },
            ToolchainError::Fingerprint {
                path: PathBuf::from("/fake"),
                detail: "io".to_owned(),
            },
        ];
        let expected = [305, 306, 307, 308];
        for (error, code) in variants.iter().zip(expected) {
            assert_eq!(error.diagnostic().code(), Code::new(code));
        }
    }

    #[test]
    fn display_matches_thiserror_template() {
        let error = ToolchainError::SdkMissing {
            root: PathBuf::from("/fake/SDKs"),
        };
        assert_eq!(error.to_string(), "macOS SDK not found under /fake/SDKs");
    }
}
