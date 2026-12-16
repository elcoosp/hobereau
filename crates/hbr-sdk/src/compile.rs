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
    /// macOS (`arm64-apple-macos`).
    MacOS,
}

impl AppleTarget {
    /// The LLVM triple the plan hands to `swiftc -target`.
    #[must_use]
    pub const fn triple(self) -> &'static str {
        match self {
            Self::IosDevice => "arm64-apple-ios",
            Self::IosSimulator => "arm64-apple-ios-simulator",
            Self::MacOS => "arm64-apple-macos",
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
/// line, `sdk_version` the imported SDK's `SDKSettings.plist` version. An
/// unsupported or undecidable pair refuses (`HBR-2606`) before any tool
/// runs.
///
/// # Errors
///
/// [`SdkError::PairUnsupported`] when the matrix does not name the pair a
/// go row.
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
    Ok(CrossCompilePlan {
        target: request.target,
        argv: vec![
            "swiftc".to_owned(),
            "-target".to_owned(),
            request.target.triple().to_owned(),
            "-sdk".to_owned(),
            sdk_root.clone(),
            "-emit-executable".to_owned(),
            "-o".to_owned(),
            request.output.display().to_string(),
            request.source.display().to_string(),
        ],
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

/// Reads the imported SDK's version from its `SDKSettings.plist` (the
/// input the compatibility gate and the doctor both consume); `None` when
/// the plist is absent or carries no readable `Version` — the lane never
/// invents one.
#[must_use]
pub fn sdk_version(sdk_root: &Path) -> Option<String> {
    let bytes = std::fs::read(sdk_root.join("SDKSettings.plist")).ok()?;
    let map = hbr_toolchain::plist::parse_xml_plist(&bytes).ok()?;
    match map.get("Version")? {
        hbr_toolchain::SdkValue::String(text) | hbr_toolchain::SdkValue::Real(text) => {
            Some(text.clone())
        }
        _ => None,
    }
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
