//! The toolchain probe (HM-16, re-anchored from the archived v1 §12):
//! resolve the developer dir via `DEVELOPER_DIR` directly (never spawning
//! xcrun) or via a single `xcode-select -p` call behind the [`ToolDriver`]
//! seam, then inspect the layout for the toolchain, the phase-1 macOS SDK
//! pick and the required tools. The full multi-platform SDK model lives in
//! [`crate::sdk`]; this probe keeps only the macOS SDK root the phase-1
//! compile path feeds into `SDKROOT` (A.6).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest};

use crate::error::{ToolchainError, ToolchainResult};

/// The tools every phase-1 build needs under the toolchain's `usr/bin`.
pub const REQUIRED_TOOLS: [&str; 3] = ["swiftc", "clang", "ld"];

/// The resolved toolchain layout: paths discovered by the probe plus the
/// tools that are missing (reported by the doctor, never silently fixed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolchainLayout {
    /// The developer dir (`DEVELOPER_DIR` or the `xcode-select -p` output).
    pub developer_dir: PathBuf,
    /// `<developer_dir>/Toolchains/XcodeDefault.xctoolchain` (may not exist).
    pub toolchain_dir: PathBuf,
    /// The discovered `MacOSX*.sdk`, if any.
    pub sdk_root: Option<PathBuf>,
    /// Required tools not found under the toolchain's `usr/bin`, sorted.
    pub missing_tools: Vec<String>,
}

/// Probes the toolchain described by `env` (§6-candidate env, read-only).
///
/// Resolution order (HM-06 A1): a set, non-empty `DEVELOPER_DIR` is used
/// verbatim with zero tool invocations; otherwise exactly one
/// `xcode-select -p` call runs through `driver`.
///
/// # Errors
///
/// [`ToolchainError::Probe`] (`HBR-0305`) when `DEVELOPER_DIR` points at a
/// missing path or `xcode-select -p` fails, exits non-zero or outputs
/// nothing. Missing tools and SDKs are part of the returned layout, not
/// errors: the doctor reports them per-check.
pub fn probe(
    env: &BTreeMap<String, String>,
    driver: &dyn ToolDriver,
) -> ToolchainResult<ToolchainLayout> {
    let developer_dir = if let Some(dir) = env
        .get("DEVELOPER_DIR")
        .filter(|value| !value.trim().is_empty())
    {
        let dir = PathBuf::from(dir);
        if !dir.is_dir() {
            return Err(ToolchainError::Probe {
                detail: format!("DEVELOPER_DIR does not exist: {}", dir.display()),
            });
        }
        dir
    } else {
        let request = ToolRequest::new(&["xcode-select", "-p"], std::env::temp_dir(), "probe");
        let response =
            driver
                .run(&request)
                .map_err(|diagnostic: Diagnostic| ToolchainError::Probe {
                    detail: format!("xcode-select -p failed: {}", diagnostic.message()),
                })?;
        let out = String::from_utf8_lossy(&response.stdout).trim().to_owned();
        if response.exit != 0 || out.is_empty() {
            return Err(ToolchainError::Probe {
                detail: format!(
                    "xcode-select -p exited {} with no developer dir (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            });
        }
        PathBuf::from(out)
    };

    let toolchain_dir = developer_dir.join("Toolchains/XcodeDefault.xctoolchain");
    let bin_dir = toolchain_dir.join("usr/bin");
    let mut missing_tools: Vec<String> = REQUIRED_TOOLS
        .iter()
        .filter(|tool| !bin_dir.join(*tool).is_file())
        .map(ToString::to_string)
        .collect();
    missing_tools.sort();
    let sdk_root = discover_sdk(&developer_dir);

    Ok(ToolchainLayout {
        developer_dir,
        toolchain_dir,
        sdk_root,
        missing_tools,
    })
}

/// Finds the first `MacOSX*.sdk` under the platform's SDKs directory via
/// the sorted walk (§5.1), or `None` when there is none.
fn discover_sdk(developer_dir: &Path) -> Option<PathBuf> {
    let sdks_dir = developer_dir.join("Platforms/MacOSX.platform/Developer/SDKs");
    if !sdks_dir.is_dir() {
        return None;
    }
    let mut sdks: Vec<PathBuf> = std::fs::read_dir(&sdks_dir)
        .ok()?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| {
                    name.starts_with("MacOSX") && name.to_ascii_lowercase().ends_with(".sdk")
                })
        })
        .collect();
    // Sorted for a deterministic pick among several installed SDKs (§5.1).
    sdks.sort();
    sdks.into_iter().next()
}
