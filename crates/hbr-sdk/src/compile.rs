//! The cross-compile lane (HM-101 A3: "A hello-world Swift CLI for an
//! Apple target cross-compiles and links on Linux (T4 with a
//! user-supplied SDK; fake in T2)"): the hello-world source lowers to one
//! deterministic `swiftc` invocation against the imported SDK — the same
//! pipeline at every tier, so the only T2/T4 difference is the input
//! bytes and the driver. The ADR-0031 compatibility gate runs FIRST: an
//! unsupported (Swift, SDK) pair refuses (`HBR-2606`) before any tool is
//! invoked, never a best-effort build.

use std::path::{Path, PathBuf};

use hbr_exec::ToolRequest;

use crate::error::{SdkError, SdkResult};

/// The schema tag the cross-compile report carries.
pub const CROSS_COMPILE_SCHEMA: &str = "sdk-cross-compile-v1";

/// The Apple targets the lane plans (ADR-0031's rows: the iOS device and
/// simulator families, and macOS; a target outside the matrix is the
/// typed unsupported refusal, never a guess).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppleTarget {
    /// iOS device (`arm64-apple-ios`).
    IosDevice,
    /// iOS simulator (`arm64-apple-ios-simulator`).
    IosSimulator,
    /// macOS (`arm64-apple-macos13.0`).
    MacOS,
}

impl AppleTarget {
    /// The LLVM triple the plan hands to `swiftc -target`. The macOS row
    /// spells the deployment target the HM-67 convention uses
    /// (`arm64-apple-macos13.0`): swiftc refuses the bare
    /// `arm64-apple-macos` triple ("Swift requires a minimum deployment
    /// target of macOS 10.9.0") on the real toolchain.
    #[must_use]
    pub const fn triple(self) -> &'static str {
        match self {
            Self::IosDevice => "arm64-apple-ios",
            Self::IosSimulator => "arm64-apple-ios-simulator",
            Self::MacOS => "arm64-apple-macos13.0",
        }
    }

    /// The platform support directory name under a Darwin Swift resource
    /// root (`usr/lib/swift/<name>`): the directory carrying
    /// `layouts-arm64.yaml` and the `libswiftCompatibility*` shims.
    #[must_use]
    pub const fn resource_dir_name(self) -> &'static str {
        match self {
            Self::IosDevice => "iphoneos",
            Self::IosSimulator => "iphonesimulator",
            Self::MacOS => "macosx",
        }
    }
}

/// The hello-world cross-compile request: one Swift source, the imported
/// SDK root, the Apple target and the output path.
#[derive(Clone, Debug)]
pub struct CrossCompileRequest<'a> {
    /// The Swift source file (the hello-world CLI).
    pub source: &'a Path,
    /// The imported SDK root (`hobereau sdk import` produced it).
    pub sdk_root: &'a Path,
    /// The Apple target to cross-compile for.
    pub target: AppleTarget,
    /// Where the executable lands (absolute, under the caller's work dir).
    pub output: &'a Path,
    /// The user-supplied Darwin Swift resource root (an Xcode
    /// toolchain's `usr/lib/swift`, or an SE-0387 Swift SDK's Swift
    /// resources) threaded into the plan as `-resource-dir`. The Linux
    /// swift.org toolchain ships no Darwin platform support files —
    /// `iphoneos/layouts-arm64.yaml` and the `libswiftCompatibility*`
    /// shims live in this directory — so a Linux-host cross-compile
    /// supplies it; `None` on a macOS host, where the toolchain default
    /// carries them.
    pub swift_resource_dir: Option<&'a Path>,
}

/// The deterministic plan: the single `swiftc` invocation, its working
/// directory contract and the SDK the `SDKROOT` whitelist channel
/// carries (A.13: the SDK root rides the environment, not a key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossCompilePlan {
    /// The Apple target the plan compiles for.
    pub target: AppleTarget,
    /// The invocation argv, deterministic for the (source, sdk, target)
    /// triple: `swiftc -target <triple> -sdk <sdk> -emit-executable -o
    /// <output> <source>`.
    pub argv: Vec<String>,
    /// The `SDKROOT` value the request's environment carries.
    pub sdk_root: String,
}

/// The run report: what executed and what landed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossCompileReport {
    /// The Apple target the plan compiled for.
    pub target: AppleTarget,
    /// The executed argv (the plan's, verbatim).
    pub argv: Vec<String>,
    /// The output file's size in bytes.
    pub output_bytes: u64,
    /// The output file's content digest (hex) — the artifact identity.
    pub output_digest: String,
}

impl CrossCompileReport {
    /// The schema-versioned JSON document.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": CROSS_COMPILE_SCHEMA,
            "target": self.target.triple(),
            "argv": self.argv,
            "output_bytes": self.output_bytes,
            "output_digest": self.output_digest,
        })
    }
}

/// Lowers the request to the deterministic plan, gating on ADR-0031's
/// matrix FIRST: `swift_version` is the probe's `swift --version` first
/// line, `sdk_version` the imported SDK's settings version
/// ([`sdk_version`] reads `SDKSettings.json` first, then the XML
/// `SDKSettings.plist`). An
/// unsupported or undecidable pair refuses (`HBR-2606`) before any tool
/// runs. A supplied `swift_resource_dir` must carry the target's platform
/// support directory (`HBR-2609` otherwise).
///
/// When the caller supplies `swift_resource_dir`, the plan also selects the
/// lld linker driver (`-use-ld=lld`): the Linux swift.org toolchain
/// otherwise falls back to GNU ld ("unrecognised emulation mode: llvm"),
/// and its bundled `ld64.lld` refuses Darwin links, so the host's upstream
/// `ld64.lld` (for example the distro `lld` package) must be on `PATH`.
/// Without a resource root the plan leaves the linker choice to the host
/// toolchain (the macOS lane's Xcode default).
///
/// # Errors
///
/// [`SdkError::PairUnsupported`] when the matrix does not name the pair a
/// go row; [`SdkError::ResourceDirInvalid`] when a supplied Darwin Swift
/// resource root does not carry the target's platform support directory.
pub fn plan(
    request: &CrossCompileRequest<'_>,
    swift_version: &str,
    sdk_version: &str,
) -> SdkResult<CrossCompilePlan> {
    let verdict = hbr_toolchain::swift_sdk_compatibility(swift_version, sdk_version);
    if !verdict.decided || !verdict.supported {
        return Err(SdkError::PairUnsupported {
            detail: verdict.reason,
        });
    }
    let sdk_root = request.sdk_root.display().to_string();
    let mut argv = vec![
        "swiftc".to_owned(),
        "-target".to_owned(),
        request.target.triple().to_owned(),
        "-sdk".to_owned(),
        sdk_root.clone(),
    ];
    if let Some(resource_dir) = request.swift_resource_dir {
        let platform_dir = resource_dir.join(request.target.resource_dir_name());
        if !platform_dir.is_dir() {
            return Err(SdkError::ResourceDirInvalid {
                detail: format!(
                    "{} is not a directory (the target's Darwin Swift platform support \
                     files live there)",
                    platform_dir.display()
                ),
            });
        }
        argv.push("-resource-dir".to_owned());
        argv.push(resource_dir.display().to_string());
        argv.push("-use-ld=lld".to_owned());
    }
    argv.extend([
        "-emit-executable".to_owned(),
        "-o".to_owned(),
        request.output.display().to_string(),
        request.source.display().to_string(),
    ]);
    Ok(CrossCompilePlan {
        target: request.target,
        argv,
        sdk_root,
    })
}

/// Executes the plan through the [`ToolDriver`](hbr_exec::ToolDriver)
/// seam (the fake in T2, the real swiftc in T4) and verifies the output
/// artifact landed with a content digest. The request runs in `work_dir`
/// with the scrub-shaped environment the lane needs (`SDKROOT`).
///
/// # Errors
///
/// [`SdkError::CrossCompileFailed`] when the driver refuses, the tool
/// exits non-zero, or no output artifact landed.
pub fn run(
    plan: &CrossCompilePlan,
    driver: &dyn hbr_exec::ToolDriver,
    work_dir: &Path,
    output: &Path,
) -> SdkResult<CrossCompileReport> {
    let argv_refs: Vec<&str> = plan.argv.iter().map(String::as_str).collect();
    let mut request = ToolRequest::new(&argv_refs, work_dir, "sdk-cross-compile");
    request
        .env
        .insert("SDKROOT".to_owned(), plan.sdk_root.clone());
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SdkError::CrossCompileFailed {
            detail: format!("the tool could not be spawned: {}", diagnostic.message()),
        })?;
    if response.exit != 0 {
        return Err(SdkError::CrossCompileFailed {
            detail: format!(
                "swiftc exited {} (stderr: {})",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    if !output.is_file() {
        return Err(SdkError::CrossCompileFailed {
            detail: format!(
                "swiftc exited 0 but no artifact landed at {}",
                output.display()
            ),
        });
    }
    let digest = hbr_fs::Digest::of_file(output).map_err(|error| SdkError::CrossCompileFailed {
        detail: format!(
            "the artifact could not be hashed: {}",
            error.diagnostic().message()
        ),
    })?;
    let output_bytes = std::fs::metadata(output)
        .map_err(|error| SdkError::CrossCompileFailed {
            detail: format!("the artifact is unreadable: {error}"),
        })?
        .len();
    Ok(CrossCompileReport {
        target: plan.target,
        argv: plan.argv.clone(),
        output_bytes,
        output_digest: digest.to_hex(),
    })
}

/// Reads the imported SDK's version from its `SDKSettings.json`
/// (preferred) or `SDKSettings.plist` — the input the compatibility gate
/// and the doctor both consume; `None` when the version is absent or
/// unreadable (a real Xcode SDK ships `SDKSettings.json` next to its
/// binary plist, which the XML plist reader cannot parse) — the lane
/// never invents one.
#[must_use]
pub fn sdk_version(sdk_root: &Path) -> Option<String> {
    hbr_toolchain::Sdk::open("imported", sdk_root)
        .settings()
        .ok()?
        .version
        .clone()
}

/// The hello-world Swift source the T2 fake and the T4 real tier compile:
/// one CLI printing a fixed line (deterministic output, C.3).
pub const HELLO_WORLD_SWIFT: &str = "print(\"hello from hobereau on linux\")\n";

/// Writes the hello-world source under `dir/hello.swift` and returns the
/// path.
///
/// # Errors
///
/// [`SdkError::ExtractFailed`] when the write fails.
pub fn write_hello_source(dir: &Path) -> SdkResult<PathBuf> {
    let path = dir.join("hello.swift");
    std::fs::write(&path, HELLO_WORLD_SWIFT).map_err(|error| SdkError::ExtractFailed {
        detail: format!("the hello-world source could not be written: {error}"),
    })?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_triples_are_the_matrix_spellings() {
        assert_eq!(AppleTarget::IosDevice.triple(), "arm64-apple-ios");
        assert_eq!(
            AppleTarget::IosSimulator.triple(),
            "arm64-apple-ios-simulator"
        );
        assert_eq!(AppleTarget::MacOS.triple(), "arm64-apple-macos13.0");
    }

    #[test]
    fn target_resource_dirs_are_the_platform_spellings() {
        assert_eq!(AppleTarget::IosDevice.resource_dir_name(), "iphoneos");
        assert_eq!(
            AppleTarget::IosSimulator.resource_dir_name(),
            "iphonesimulator"
        );
        assert_eq!(AppleTarget::MacOS.resource_dir_name(), "macosx");
    }

    #[test]
    fn sdk_version_reads_the_plist_or_returns_none() {
        let dir = tempfile::tempdir().expect("the dir creates");
        assert_eq!(sdk_version(dir.path()), None, "a missing plist is None");

        std::fs::write(
            dir.path().join("SDKSettings.plist"),
            b"<?xml version=\"1.0\"?><plist><dict><key>Version</key>\
              <string>26.4</string></dict></plist>",
        )
        .expect("the plist writes");
        assert_eq!(sdk_version(dir.path()).as_deref(), Some("26.4"));

        std::fs::write(dir.path().join("SDKSettings.plist"), b"not a plist")
            .expect("the malformed plist writes");
        assert_eq!(sdk_version(dir.path()), None, "a malformed plist is None");

        std::fs::write(
            dir.path().join("SDKSettings.plist"),
            b"<?xml version=\"1.0\"?><plist><dict><key>Version</key>\
              <integer>26</integer></dict></plist>",
        )
        .expect("the integer plist writes");
        assert_eq!(
            sdk_version(dir.path()),
            None,
            "a non-string version is None"
        );

        // A real Xcode SDK ships SDKSettings.json next to a binary plist:
        // the JSON sibling is the readable source.
        std::fs::write(dir.path().join("SDKSettings.plist"), b"bplist00binary")
            .expect("the binary plist writes");
        std::fs::write(
            dir.path().join("SDKSettings.json"),
            br#"{"Version":"26.4","CanonicalName":"iphoneos26.4"}"#,
        )
        .expect("the JSON settings write");
        assert_eq!(sdk_version(dir.path()).as_deref(), Some("26.4"));
    }

    #[test]
    fn sdk_version_prefers_the_json_settings_over_the_xml_plist() {
        let dir = tempfile::tempdir().expect("the dir creates");
        std::fs::write(
            dir.path().join("SDKSettings.plist"),
            b"<?xml version=\"1.0\"?><plist><dict><key>Version</key>\
              <string>15.0</string></dict></plist>",
        )
        .expect("the plist writes");
        std::fs::write(
            dir.path().join("SDKSettings.json"),
            br#"{"Version":"26.4"}"#,
        )
        .expect("the JSON settings write");
        assert_eq!(
            sdk_version(dir.path()).as_deref(),
            Some("26.4"),
            "the JSON settings are the preferred source when both exist"
        );
    }

    #[test]
    fn write_hello_source_fails_closed_on_an_unwritable_dir() {
        let dir = tempfile::tempdir().expect("the dir creates");
        let missing = dir.path().join("does-not-exist");
        let error = write_hello_source(&missing).expect_err("the missing dir refuses");
        assert!(
            matches!(error, SdkError::ExtractFailed { .. }),
            "the write refusal is ExtractFailed: {error:?}"
        );
    }
}
