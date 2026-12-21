//! The `hbr-toolchain` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0305`…`HBR-0314`, docs/ARCHITECTURE.md A.10).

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
    /// `HBR-0309`: SDK settings missing or invalid.
    pub const SDK_SETTINGS: u16 = 309;
    /// `HBR-0310`: the Xcode license is not accepted.
    pub const LICENSE_NOT_ACCEPTED: u16 = 310;
    /// `HBR-0311`: first-launch components are not installed.
    pub const FIRST_LAUNCH_INCOMPLETE: u16 = 311;
    /// `HBR-0312`: free disk space is below the required floor.
    pub const DISK_SPACE_LOW: u16 = 312;
    /// `HBR-0313`: the cache directory is not writable.
    pub const CACHE_DIR_UNWRITABLE: u16 = 313;
    /// `HBR-0314`: `SDKROOT=auto` resolved no SDK for the requested
    /// platform (HM-66).
    pub const SDK_UNRESOLVED: u16 = 314;
    /// `HBR-0315`: the Metal toolchain component is not installed (HM-76
    /// spike S12 / ADR-0025).
    pub const METAL_TOOLCHAIN: u16 = 315;
    /// `HBR-0316`: the macOS `security` CLI is unavailable, so Keychain
    /// credential sources cannot resolve (HM-79; the doctor `secrets`
    /// check).
    pub const KEYCHAIN_CLI: u16 = 316;
    /// `HBR-0317`: the (Swift, SDK) pair is not in ADR-0031's supported
    /// matrix (HM-101; the doctor `linux_sdk` check).
    pub const LINUX_SDK_PAIR_UNSUPPORTED: u16 = 317;
    /// `HBR-0318`: the Linux host lane is incomplete — a probe tool is
    /// missing, a version is unreadable, or no SDK is imported (HM-101;
    /// the doctor `linux_sdk` check).
    pub const LINUX_SDK_LANE_INCOMPLETE: u16 = 318;
    /// `HBR-0319`: the probed Xcode version is outside the
    /// version-gating table's validated range (HM-127; the doctor
    /// `xcode_version` check — report only, human triage).
    pub const XCODE_VERSION_OUTSIDE: u16 = 319;
}

/// Errors raised by `hbr-toolchain` operations. Every variant maps to a
/// registered HBR code via [`ToolchainError::diagnostic`] (A.10 convention).
#[derive(Clone, Debug, thiserror::Error)]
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
    /// An SDK's `SDKSettings.json`/`SDKSettings.plist` is missing,
    /// unreadable, or carries a shape the model does not support (HM-17).
    #[error("SDK settings are missing or invalid: {root}")]
    SdkSettings {
        /// The SDK root or settings file the failure belongs to.
        root: PathBuf,
        /// What exactly was wrong.
        detail: String,
    },
    /// The Xcode license is not accepted (HM-17 doctor check).
    #[error("the Xcode license is not accepted: {detail}")]
    License {
        /// The scripted probe's failure detail.
        detail: String,
    },
    /// The first-launch components (platform layer) are not installed
    /// (HM-17 doctor check).
    #[error("first-launch components are not installed: {detail}")]
    FirstLaunch {
        /// What was probed and what is missing.
        detail: String,
    },
    /// Free disk space is below the required floor (HM-17 doctor check).
    #[error("free disk space {free} is below the required {required}")]
    DiskSpace {
        /// Free bytes observed on the cache volume.
        free: u64,
        /// The required floor in bytes ([`crate::doctor::MIN_FREE_BYTES`]).
        required: u64,
    },
    /// The cache directory is not writable (HM-17 doctor check).
    #[error("cache dir is not writable: {path}")]
    CacheDir {
        /// The cache directory that failed the write probe.
        path: PathBuf,
        /// What exactly failed.
        detail: String,
    },
    /// `SDKROOT=auto` resolved no SDK for the requested platform under
    /// the developer dir (HM-66: a typed refusal naming the platform,
    /// never a silent fall-through).
    #[error("SDKROOT=auto resolved no SDK for {platform} under {developer_dir}")]
    SdkUnresolved {
        /// The SDK platform directory that was requested (`"MacOSX"`,
        /// `"iPhoneOS"`, …).
        platform: String,
        /// The developer dir that was searched.
        developer_dir: PathBuf,
    },
    /// The Metal toolchain component is not installed (HM-76 spike S12 /
    /// ADR-0025): since Xcode 26 the `metal` tool ships as a separately
    /// downloadable component, and a missing one is a doctor failure with
    /// the documented fix command, never a crash.
    #[error("the Metal toolchain component is not installed: {detail}")]
    MetalToolchain {
        /// The scripted `metal --version` probe's failure detail.
        detail: String,
    },
    /// The macOS `security` CLI is unavailable (HM-79): Keychain
    /// credential sources cannot resolve; the file and env sources are
    /// unaffected.
    #[error("the macOS security CLI is unavailable: {detail}")]
    KeychainCli {
        /// The scripted `security --version` probe's failure detail.
        detail: String,
    },
    /// The (Swift, SDK) pair is not in ADR-0031's supported matrix
    /// (HM-101): an unsupported pair is a typed refusal, never a
    /// best-effort build.
    #[error("the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}")]
    LinuxSdkPairUnsupported {
        /// The pair and the matrix row it fell outside.
        detail: String,
    },
    /// The probed Xcode version is outside the version-gating table's
    /// validated range, or the version line is unreadable (HM-127): the
    /// doctor's `xcode_version` check warns — the canary lane is report
    /// only, human triage — never a build failure.
    #[error("the Xcode version is outside the validated range: {detail}")]
    XcodeVersionOutside {
        /// The probed version line and the behaviors excluded.
        detail: String,
    },
    /// The Linux host lane is incomplete (HM-101): a probe tool is
    /// missing, a version is unreadable, or no SDK is imported. A warn on
    /// the doctor (the lane does not apply to every host), never a silent
    /// skip.
    #[error("the Linux host lane is incomplete: {detail}")]
    LinuxSdkLaneIncomplete {
        /// What the probe found and what is missing.
        detail: String,
    },
}

/// The mapping type every diagnostic arm yields: the code, the message,
/// the remediation and the context pairs.
type DiagnosticMapping = (u16, String, &'static str, Vec<(&'static str, String)>);

impl ToolchainError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0305` probe, `HBR-0306` missing tool, `HBR-0307` SDK missing,
    /// `HBR-0308` fingerprint, `HBR-0309` SDK settings, `HBR-0310` license
    /// not accepted, `HBR-0311` first-launch incomplete, `HBR-0312` disk
    /// space low, `HBR-0313` cache dir unwritable, `HBR-0314` SDK
    /// unresolved, `HBR-0315` Metal toolchain missing.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, context) = Self::probe_diagnostic(self)
            .or_else(|| Self::doctor_diagnostic(self))
            .unwrap_or_else(|| unreachable!("every variant maps to a registered code"));
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-toolchain");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }

    /// The probe and model arms (`HBR-0305`…`HBR-0309`).
    fn probe_diagnostic(error: &Self) -> Option<DiagnosticMapping> {
        let (code, remediation, message, context) = match error {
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
            ToolchainError::SdkSettings { root, detail } => (
                codes::SDK_SETTINGS,
                "reinstall the platform SDK or ship an SDKSettings.json next to the SDK root",
                format!("SDK settings are missing or invalid: {}", root.display()),
                vec![
                    ("root", root.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            _ => return None,
        };
        // The arms name the tuple (code, remediation, message, …); the alias order is (code, message, remediation, …).
        Some((code, message, remediation, context))
    }

    /// The doctor-check arms (`HBR-0310`…`HBR-0315`).
    fn doctor_diagnostic(error: &Self) -> Option<DiagnosticMapping> {
        let (code, remediation, message, context) = match error {
            ToolchainError::License { detail } => (
                codes::LICENSE_NOT_ACCEPTED,
                "accept the Xcode license with xcodebuild -license accept, then rerun hobereau \
                 doctor",
                format!("the Xcode license is not accepted: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::FirstLaunch { detail } => (
                codes::FIRST_LAUNCH_INCOMPLETE,
                "install the platform components with xcodebuild -runFirstLaunch",
                format!("first-launch components are not installed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::DiskSpace { free, required } => (
                codes::DISK_SPACE_LOW,
                "free space on the volume that holds the cache dir or point HBR_CACHE_DIR at a \
                 volume with enough room",
                format!("free disk space {free} is below the required {required}"),
                vec![
                    ("free", free.to_string()),
                    ("required", required.to_string()),
                ],
            ),
            ToolchainError::CacheDir { path, detail } => (
                codes::CACHE_DIR_UNWRITABLE,
                "create the cache directory or point HBR_CACHE_DIR at a writable location",
                format!("cache dir is not writable: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            ToolchainError::SdkUnresolved {
                platform,
                developer_dir,
            } => (
                codes::SDK_UNRESOLVED,
                "install the platform's SDK (Xcode carries every Apple platform) or pin the \
                 SDK root explicitly instead of SDKROOT=auto",
                format!(
                    "SDKROOT=auto resolved no SDK for {platform} under {}",
                    developer_dir.display()
                ),
                vec![
                    ("platform", platform.clone()),
                    ("developer_dir", developer_dir.display().to_string()),
                ],
            ),
            ToolchainError::MetalToolchain { detail } => (
                codes::METAL_TOOLCHAIN,
                "install the Metal toolchain component with xcodebuild \
                 -downloadComponent metalToolchain (Xcode Settings > Components installs the \
                 same package), then rerun hobereau doctor",
                format!("the Metal toolchain component is not installed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::KeychainCli { detail } => (
                codes::KEYCHAIN_CLI,
                "use file or env credential sources on this host (the file source enforces \
                 mode 0600); keychain sources resolve only where the macOS security CLI \
                 is present, then rerun hobereau doctor",
                format!("the macOS security CLI is unavailable: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::LinuxSdkPairUnsupported { detail } => (
                codes::LINUX_SDK_PAIR_UNSUPPORTED,
                "ADR-0031 records the supported (Swift, SDK) matrix; upgrade the Linux \
                 toolchain or supply the SDK version the pair row names, then rerun \
                 hobereau doctor",
                format!("the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::LinuxSdkLaneIncomplete { detail } => (
                codes::LINUX_SDK_LANE_INCOMPLETE,
                "install the missing tool (swift, clang, lld or pgr) or import an SDK \
                 archive with `hobereau sdk import`, then rerun hobereau doctor; the lane \
                 never guesses a version it cannot read",
                format!("the Linux host lane is incomplete: {detail}"),
                vec![("detail", detail.clone())],
            ),
            ToolchainError::XcodeVersionOutside { detail } => (
                codes::XCODE_VERSION_OUTSIDE,
                "select a validated Xcode with DEVELOPER_DIR or xcode-select (support \
                 policy N and N-1), or review the canary drift report for the behaviors \
                 the version excludes, then rerun hobereau doctor",
                format!("the Xcode version is outside the validated range: {detail}"),
                vec![("detail", detail.clone())],
            ),
            _ => return None,
        };
        // The arms name the tuple (code, remediation, message, …); the alias order is (code, message, remediation, …).
        Some((code, message, remediation, context))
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
            ToolchainError::SdkSettings {
                root: PathBuf::from("/fake/MacOSX.sdk"),
                detail: "no settings".to_owned(),
            },
            ToolchainError::License {
                detail: "exit 69".to_owned(),
            },
            ToolchainError::FirstLaunch {
                detail: "no platforms".to_owned(),
            },
            ToolchainError::DiskSpace {
                free: 1,
                required: 2,
            },
            ToolchainError::CacheDir {
                path: PathBuf::from("/fake/cache"),
                detail: "read-only".to_owned(),
            },
            ToolchainError::SdkUnresolved {
                platform: "MacOSX".to_owned(),
                developer_dir: PathBuf::from("/fake/Xcode"),
            },
            ToolchainError::MetalToolchain {
                detail: "spawn".to_owned(),
            },
            ToolchainError::KeychainCli {
                detail: "spawn".to_owned(),
            },
            ToolchainError::LinuxSdkPairUnsupported {
                detail: "swift 6.0 + iOS 99".to_owned(),
            },
            ToolchainError::LinuxSdkLaneIncomplete {
                detail: "lld missing".to_owned(),
            },
            ToolchainError::XcodeVersionOutside {
                detail: "Xcode 24.0".to_owned(),
            },
        ];
        let expected = [
            305, 306, 307, 308, 309, 310, 311, 312, 313, 314, 315, 316, 317, 318, 319,
        ];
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
