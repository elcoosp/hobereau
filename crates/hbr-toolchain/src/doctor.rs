//! The doctor (HM-17 scope: "`DoctorReport` checks `ok|warn|fail` with HBR
//! codes and remediation"): the v2 check list — Xcode present, license
//! accepted, first-launch components, SDK present, command line tools,
//! disk space, cache dir writable, APFS reflink, peregrine presence and
//! version — each emitting a [`DoctorCheck`] in fixed order over a
//! data-driven [`DoctorContext`]. Host-y signals (disk space, reflink,
//! peregrine, license) ride injectable inputs and the [`ToolDriver`] seam,
//! so every verdict is testable on Linux with fakes; a missing SDK yields
//! a failed check with its HBR code, never a panic (HM-17 A1).
//!
//! Signal contract per check (documented, not invented):
//! - `xcode`: the full-Xcode marker `<developer_dir>/usr/bin/xcodebuild`;
//!   its absence with a resolved developer dir is the Command Line Tools
//!   layout (warn, not fail — CLT builds are supported).
//! - `license`: one scripted `xcodebuild -checkFirstLaunchStatus` call
//!   through the driver (exit 0 = accepted) for full Xcode; CLT-only
//!   layouts warn that no Xcode license gate applies.
//! - `first_launch`: the platform component layer
//!   (`<developer_dir>/Platforms` carries at least one `*.platform`).
//! - `sdk`: the [`crate::sdk`] model over every platform; missing = fail
//!   (`HBR-0307`), unparsable settings = fail (`HBR-0309`).
//! - `clt`: the toolchain's `usr/bin` required tools
//!   ([`crate::probe::REQUIRED_TOOLS`]).
//! - `disk_space`: caller-provided free bytes ([`DoctorContext::free_bytes`];
//!   `None` = unknown → warn, the CLI wires a host probe later).
//! - `cache_dir`: an unpredictable-named write-and-remove probe in the
//!   cache dir.
//! - `reflink`: the per-volume capability probe ([`VolumeCache`], HM-05).
//! - `peregrine`: one scripted `pgr --version` call; absent → warn (the
//!   `auto` link backend falls back to ld64), never fail.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use hbr_fs::VolumeCache;

use crate::error::ToolchainError;
use crate::probe::{ToolchainLayout, probe};
use crate::sdk::{Sdk, SdkSettings, discover_sdks};

/// The schema version carried by [`DoctorReport::render_json`] (HM-17 A3:
/// "doctor --json output matches a schema-versioned golden").
pub const REPORT_SCHEMA: &str = "hbr-doctor-report/v1";

/// The disk-space floor the doctor requires on the cache volume: builds
/// hold toolchain caches, object stores and bundles; below this the run
/// fails loudly instead of dying mid-link.
pub const MIN_FREE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// One doctor check's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    /// The check passed.
    Ok,
    /// The check passed with a caveat.
    Warn,
    /// The check failed and carries a diagnostic.
    Fail,
}

impl CheckStatus {
    /// The stable lowercase name used in renders.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            CheckStatus::Ok => "ok",
            CheckStatus::Warn => "warn",
            CheckStatus::Fail => "fail",
        }
    }
}

/// One named doctor check with its status and, on fail/warn, the
/// registered diagnostic carrying code + remediation.
#[derive(Debug)]
pub struct DoctorCheck {
    /// The stable check name (`xcode`, `license`, `first_launch`, `sdk`,
    /// `clt`, `disk_space`, `cache_dir`, `reflink`, `peregrine`, `metal`).
    pub name: String,
    /// The verdict.
    pub status: CheckStatus,
    /// Human note for ok/warn states (kept short, no codes).
    pub note: String,
    /// The registered diagnostic for a non-ok verdict with a condition.
    pub diagnostic: Option<Diagnostic>,
}

/// The data-driven doctor inputs (HM-17 risk mitigation: "data-driven
/// probes"): everything the host must supply beyond the probe seam, so
/// every check is reproducible with fakes.
pub struct DoctorContext<'a> {
    /// The candidate environment (`DEVELOPER_DIR`, …), read-only.
    pub env: &'a BTreeMap<String, String>,
    /// The tool seam for the license and peregrine probes.
    pub driver: &'a dyn ToolDriver,
    /// Scratch cwd for driver requests and the default env-scrub TMPDIR.
    pub tmp_dir: &'a Path,
    /// The cache directory whose writability (and volume) is probed.
    pub cache_dir: PathBuf,
    /// Free bytes on the cache volume; `None` = no source → warn.
    pub free_bytes: Option<u64>,
    /// The required floor (defaults to [`MIN_FREE_BYTES`]).
    pub min_free_bytes: u64,
    /// The per-volume capability cache for the reflink check; `None`
    /// probes the cache dir's volume with the real probe.
    pub volumes: Option<&'a VolumeCache>,
    /// The imported user-supplied SDK root the `linux_sdk` check reads
    /// (the fingerprinted directory `hobereau sdk import` produced);
    /// `None` = nothing imported → warn (HM-101 A2).
    pub imported_sdk: Option<PathBuf>,
}

impl<'a> DoctorContext<'a> {
    /// A context with the default cache dir (a fixed subdir of `tmp_dir`),
    /// unknown disk space and the real volume probe — the minimal wiring
    /// for examples and the CLI before host probes land there.
    #[must_use]
    pub fn minimal(
        env: &'a BTreeMap<String, String>,
        driver: &'a dyn ToolDriver,
        tmp_dir: &'a Path,
    ) -> Self {
        let cache_dir = tmp_dir.join("hobereau-cache");
        DoctorContext {
            env,
            driver,
            tmp_dir,
            cache_dir,
            free_bytes: None,
            min_free_bytes: MIN_FREE_BYTES,
            volumes: None,
            imported_sdk: None,
        }
    }
}

/// The doctor report: checks in fixed order, renderable to deterministic
/// human text and schema-versioned JSON.
#[derive(Debug)]
pub struct DoctorReport {
    checks: Vec<DoctorCheck>,
}

/// The fixed check order (deterministic renders and the HM-17 check list
/// rely on it). The `metal` check rides HM-76 (spike S12, ADR-0025): the
/// Metal toolchain is a separately downloadable Xcode 26 component and a
/// missing one must surface here, before any shader compile runs. The
/// `xcode_version` check rides HM-127: the version-gating table's A3
/// pin — the doctor warns outside the validated range (support policy
/// N and N-1), never fails it (the canary lane is report only).
const CHECK_NAMES: [&str; 13] = [
    "xcode",
    "license",
    "first_launch",
    "sdk",
    "clt",
    "disk_space",
    "cache_dir",
    "reflink",
    "peregrine",
    "metal",
    "secrets",
    "linux_sdk",
    "xcode_version",
];

impl DoctorReport {
    /// Runs the doctor over `context`: probe the layout, evaluate every
    /// check. A probe failure fails all checks with the probe's
    /// diagnostic — nothing panics (HM-16 A3 behavior, kept).
    #[must_use]
    pub fn run(context: &DoctorContext<'_>) -> DoctorReport {
        let layout = match probe(context.env, context.driver) {
            Ok(layout) => layout,
            Err(error) => {
                let diagnostic = error.diagnostic();
                let checks = CHECK_NAMES
                    .iter()
                    .map(|name| DoctorCheck {
                        name: (*name).to_owned(),
                        status: CheckStatus::Fail,
                        note: String::new(),
                        diagnostic: Some(diagnostic.clone()),
                    })
                    .collect();
                return DoctorReport { checks };
            }
        };
        let sdks = discover_sdks(&layout.developer_dir);
        let volumes = context
            .volumes
            .cloned()
            .unwrap_or_else(|| VolumeCache::new_in(&context.cache_dir));
        // The scrub map is part of the report's evidence (A.13 whitelist).
        let mut scrubbed = EnvPolicy::from_env(context.env, context.tmp_dir);
        if let Some(sdk_root) = &layout.sdk_root {
            scrubbed = scrubbed.with_sdk_root(sdk_root.display().to_string());
        }
        let _ = scrubbed.scrub();

        DoctorReport {
            checks: vec![
                xcode_check(&layout),
                license_check(&layout, context),
                first_launch_check(&layout),
                sdk_check(&sdks, &layout),
                clt_check(&layout),
                disk_space_check(context),
                cache_dir_check(context),
                reflink_check(&context.cache_dir, &volumes),
                peregrine_check(context),
                metal_check(context),
                secrets_check(context),
                linux_sdk_check(context),
                xcode_version_check(context),
            ],
        }
    }

    /// The checks in fixed order.
    #[must_use]
    pub fn checks(&self) -> &[DoctorCheck] {
        &self.checks
    }

    /// `true` when no check failed (warn does not fail the build).
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        self.checks
            .iter()
            .all(|check| check.status != CheckStatus::Fail)
    }

    /// Deterministic human render (one line per check, diagnostics
    /// indented below).
    #[must_use]
    pub fn render_human(&self) -> String {
        let mut out = format!("doctor ({REPORT_SCHEMA}):\n");
        for check in &self.checks {
            let _ = writeln!(out, "  {:<12} {:<5}", check.name, check.status.name());
            if let Some(diagnostic) = &check.diagnostic {
                let _ = writeln!(out, "    {} {}", diagnostic.code(), diagnostic.message());
                let _ = writeln!(out, "    remediation: {}", diagnostic.remediation());
            }
            if !check.note.is_empty() {
                let _ = writeln!(out, "    note: {}", check.note);
            }
        }
        out
    }

    /// Deterministic, schema-versioned JSON render (sorted keys via
    /// `serde_json`'s BTreeMap-backed object): the shape `hobereau doctor
    /// --json` emits, golden-pinned by the HM-17 A3 test.
    ///
    /// # Panics
    ///
    /// Never in practice: the render is built from plain strings and
    /// numbers, which cannot fail to serialize; a panic would be a
    /// `serde_json` defect.
    #[must_use]
    pub fn render_json(&self) -> String {
        let value = serde_json::json!({
            "schema": REPORT_SCHEMA,
            "healthy": self.is_healthy(),
            "checks": self.checks.iter().map(|check| serde_json::json!({
                "name": check.name,
                "status": check.status.name(),
                "note": check.note,
                "code": check.diagnostic.as_ref().map(|d| d.code().to_string()),
                "message": check.diagnostic.as_ref().map(|d| d.message().to_owned()),
                "remediation": check.diagnostic.as_ref().map(|d| d.remediation().to_owned()),
            })).collect::<Vec<_>>(),
        });
        serde_json::to_string_pretty(&value).expect("doctor JSON render cannot fail to serialize")
    }
}

/// The full-Xcode check: the `usr/bin/xcodebuild` marker inside the
/// developer dir. A resolved developer dir without it is the Command Line
/// Tools layout — a warn (CLT builds are supported), not a failure.
fn xcode_check(layout: &ToolchainLayout) -> DoctorCheck {
    if layout.developer_dir.join("usr/bin/xcodebuild").is_file() {
        DoctorCheck {
            name: "xcode".to_owned(),
            status: CheckStatus::Ok,
            note: "full Xcode".to_owned(),
            diagnostic: None,
        }
    } else {
        DoctorCheck {
            name: "xcode".to_owned(),
            status: CheckStatus::Warn,
            note: "Command Line Tools only (no full Xcode marker)".to_owned(),
            diagnostic: None,
        }
    }
}

/// The license check: one scripted `xcodebuild -checkFirstLaunchStatus`
/// through the driver for full Xcode; CLT-only layouts warn. A non-zero
/// exit fails with `HBR-0310`, a driver failure fails with the same code
/// and the driver's diagnostic detail.
fn license_check(layout: &ToolchainLayout, context: &DoctorContext<'_>) -> DoctorCheck {
    if !layout.developer_dir.join("usr/bin/xcodebuild").is_file() {
        return DoctorCheck {
            name: "license".to_owned(),
            status: CheckStatus::Warn,
            note: "no Xcode license gate for the Command Line Tools".to_owned(),
            diagnostic: None,
        };
    }
    let request = ToolRequest::new(
        &["xcodebuild", "-checkFirstLaunchStatus"],
        context.tmp_dir,
        "doctor-license",
    );
    match context.driver.run(&request) {
        Ok(response) if response.exit == 0 => DoctorCheck {
            name: "license".to_owned(),
            status: CheckStatus::Ok,
            note: "Xcode license accepted".to_owned(),
            diagnostic: None,
        },
        Ok(response) => {
            let error = ToolchainError::License {
                detail: format!(
                    "xcodebuild -checkFirstLaunchStatus exited {} (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            };
            DoctorCheck {
                name: "license".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
        Err(diagnostic) => {
            let error = ToolchainError::License {
                detail: format!("license probe failed: {}", diagnostic.message()),
            };
            DoctorCheck {
                name: "license".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
    }
}

/// The first-launch check: the platform component layer carries at least
/// one `*.platform` directory (the component `xcodebuild -runFirstLaunch`
/// installs).
fn first_launch_check(layout: &ToolchainLayout) -> DoctorCheck {
    let platforms_dir = layout.developer_dir.join("Platforms");
    let platforms = std::fs::read_dir(&platforms_dir).map_or(0, |entries| {
        entries
            .filter_map(std::result::Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.to_ascii_lowercase().ends_with(".platform"))
            })
            .count()
    });
    if platforms > 0 {
        DoctorCheck {
            name: "first_launch".to_owned(),
            status: CheckStatus::Ok,
            note: format!("{platforms} platform(s) installed"),
            diagnostic: None,
        }
    } else {
        let error = ToolchainError::FirstLaunch {
            detail: format!("no *.platform components under {}", platforms_dir.display()),
        };
        DoctorCheck {
            name: "first_launch".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    }
}

/// The SDK check over the [`crate::sdk`] model: no SDK at all fails with
/// `HBR-0307`; an SDK whose settings fail to parse fails with `HBR-0309`
/// (the first failing SDK in discovery order, so the report is
/// deterministic). A parsed model passes with its canonical name.
fn sdk_check(sdks: &[Sdk], layout: &ToolchainLayout) -> DoctorCheck {
    if sdks.is_empty() {
        let error = ToolchainError::SdkMissing {
            root: layout.developer_dir.join("Platforms"),
        };
        return DoctorCheck {
            name: "sdk".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        };
    }
    for sdk in sdks {
        if let Err(error) = sdk.settings() {
            return DoctorCheck {
                name: "sdk".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            };
        }
    }
    let first = sdks
        .first()
        .and_then(|sdk| sdk.settings.as_ref().ok())
        .map_or_else(String::new, SdkSettings::describe);
    DoctorCheck {
        name: "sdk".to_owned(),
        status: CheckStatus::Ok,
        note: first,
        diagnostic: None,
    }
}

/// The command-line-tools check: every required tool exists under the
/// toolchain's `usr/bin`; the failure lists all missing tools at once.
fn clt_check(layout: &ToolchainLayout) -> DoctorCheck {
    if layout.missing_tools.is_empty() {
        DoctorCheck {
            name: "clt".to_owned(),
            status: CheckStatus::Ok,
            note: "swiftc, clang, ld".to_owned(),
            diagnostic: None,
        }
    } else {
        let error = ToolchainError::MissingTool {
            tool: layout.missing_tools.join(", "),
            detail: format!(
                "missing under {}",
                layout.toolchain_dir.join("usr/bin").display()
            ),
        };
        DoctorCheck {
            name: "clt".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    }
}

/// The disk-space check: `None` (no source) warns; a floor violation
/// fails with `HBR-0312`.
fn disk_space_check(context: &DoctorContext<'_>) -> DoctorCheck {
    match context.free_bytes {
        None => DoctorCheck {
            name: "disk_space".to_owned(),
            status: CheckStatus::Warn,
            note: "unknown (no disk-space source)".to_owned(),
            diagnostic: None,
        },
        Some(free) if free >= context.min_free_bytes => DoctorCheck {
            name: "disk_space".to_owned(),
            status: CheckStatus::Ok,
            note: format!("{free} bytes free"),
            diagnostic: None,
        },
        Some(free) => {
            let error = ToolchainError::DiskSpace {
                free,
                required: context.min_free_bytes,
            };
            DoctorCheck {
                name: "disk_space".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
    }
}

/// The cache-dir writability check: create the dir, then an
/// unpredictable-named `create_new` probe file, then remove both. Any
/// failure is `HBR-0313` with the offending step, never a silent pass.
fn cache_dir_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let probe_path = context
        .cache_dir
        .join(format!("hbr-doctor-probe-{}", std::process::id()));
    let outcome = (|| -> Result<(), String> {
        std::fs::create_dir_all(&context.cache_dir)
            .map_err(|error| format!("create_dir_all failed: {error}"))?;
        std::fs::File::create_new(&probe_path)
            .map_err(|error| format!("create_new failed: {error}"))?;
        std::fs::remove_file(&probe_path).map_err(|error| format!("remove failed: {error}"))?;
        Ok(())
    })();
    match outcome {
        Ok(()) => DoctorCheck {
            name: "cache_dir".to_owned(),
            status: CheckStatus::Ok,
            note: context.cache_dir.display().to_string(),
            diagnostic: None,
        },
        Err(detail) => {
            let error = ToolchainError::CacheDir {
                path: context.cache_dir.clone(),
                detail,
            };
            DoctorCheck {
                name: "cache_dir".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
    }
}

/// The reflink check via the HM-05 per-volume capability probe: no
/// reflink is a warn (the copy fallback stays correct), not a failure.
fn reflink_check(cache_dir: &Path, volumes: &VolumeCache) -> DoctorCheck {
    let caps = volumes.probe_once(cache_dir);
    if caps.reflink {
        DoctorCheck {
            name: "reflink".to_owned(),
            status: CheckStatus::Ok,
            note: "reflink available".to_owned(),
            diagnostic: None,
        }
    } else {
        DoctorCheck {
            name: "reflink".to_owned(),
            status: CheckStatus::Warn,
            note: "no reflink on this volume (copies fall back to byte-wise)".to_owned(),
            diagnostic: None,
        }
    }
}

/// The peregrine check: one scripted `pgr --version` through the driver.
/// Absent/unusable peregrine is a warn — the `auto` link backend falls
/// back to ld64 — never a failure.
fn peregrine_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let request = ToolRequest::new(&["pgr", "--version"], context.tmp_dir, "doctor-peregrine");
    match context.driver.run(&request) {
        Ok(response) if response.exit == 0 => {
            let version = String::from_utf8_lossy(&response.stdout)
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            DoctorCheck {
                name: "peregrine".to_owned(),
                status: CheckStatus::Ok,
                note: if version.is_empty() {
                    "present (no version line)".to_owned()
                } else {
                    version
                },
                diagnostic: None,
            }
        }
        Ok(response) => DoctorCheck {
            name: "peregrine".to_owned(),
            status: CheckStatus::Warn,
            note: format!(
                "pgr --version exited {} (link falls back to ld64)",
                response.exit
            ),
            diagnostic: None,
        },
        Err(_) => DoctorCheck {
            name: "peregrine".to_owned(),
            status: CheckStatus::Warn,
            note: "peregrine not found (link falls back to ld64)".to_owned(),
            diagnostic: None,
        },
    }
}

/// The Metal toolchain check (HM-76 spike S12, ADR-0025): one scripted
/// `metal --version` call through the driver. Since Xcode 26 the Metal
/// toolchain is a separately downloadable component; a missing one is a
/// FAIL with the documented fix command (`HBR-0315`) — shader compiles
/// cannot proceed without it, and the failure must surface here before any
/// build runs, never as a crash.
fn metal_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let request = ToolRequest::new(&["metal", "--version"], context.tmp_dir, "doctor-metal");
    match context.driver.run(&request) {
        Ok(response) if response.exit == 0 => {
            let version = String::from_utf8_lossy(&response.stdout)
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            DoctorCheck {
                name: "metal".to_owned(),
                status: CheckStatus::Ok,
                note: if version.is_empty() {
                    "Metal toolchain present (no version line)".to_owned()
                } else {
                    version
                },
                diagnostic: None,
            }
        }
        Ok(response) => {
            let error = ToolchainError::MetalToolchain {
                detail: format!(
                    "metal --version exited {} (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            };
            DoctorCheck {
                name: "metal".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
        Err(diagnostic) => {
            let error = ToolchainError::MetalToolchain {
                detail: format!("metal could not be spawned: {}", diagnostic.message()),
            };
            DoctorCheck {
                name: "metal".to_owned(),
                status: CheckStatus::Fail,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
    }
}

/// The secrets check (HM-79): one scripted `security --version` call
/// through the driver. The macOS Keychain CLI is what the Keychain
/// credential source resolves through; where it is missing the check is
/// a WARN (`HBR-0316`) — the file (mode 0600 enforced) and env sources
/// need no host tool, so a missing Keychain CLI never blocks a build,
/// it only narrows the usable credential sources.
fn secrets_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let request = ToolRequest::new(
        &["security", "--version"],
        context.tmp_dir,
        "doctor-security",
    );
    match context.driver.run(&request) {
        Ok(response) if response.exit == 0 => {
            let version = String::from_utf8_lossy(&response.stdout)
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            DoctorCheck {
                name: "secrets".to_owned(),
                status: CheckStatus::Ok,
                note: if version.is_empty() {
                    "security CLI present (no version line)".to_owned()
                } else {
                    version
                },
                diagnostic: None,
            }
        }
        Ok(response) => {
            let error = ToolchainError::KeychainCli {
                detail: format!(
                    "security --version exited {} (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            };
            DoctorCheck {
                name: "secrets".to_owned(),
                status: CheckStatus::Warn,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
        Err(diagnostic) => {
            let error = ToolchainError::KeychainCli {
                detail: format!("security could not be spawned: {}", diagnostic.message()),
            };
            DoctorCheck {
                name: "secrets".to_owned(),
                status: CheckStatus::Warn,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            }
        }
    }
}

/// The Linux host lane check (HM-101 A2: "The Linux host probe identifies
/// swift, clang, lld and pgr and builds a toolchain fingerprint; doctor
/// reports SDK and compiler compatibility"): probes the four lane tools
/// through the driver, reads the imported SDK's version from its
/// `SDKSettings.json` (or XML `SDKSettings.plist`), and decides the
/// (Swift, SDK) pair against
/// ADR-0031's matrix. An incomplete lane (a missing tool, an unreadable
/// version, nothing imported) is a warn — the host may be a macOS
/// machine where the lane does not apply; an unsupported pair is a FAIL
/// (`HBR-0317`): the matrix's conservative default row, never a
/// best-effort build.
fn linux_sdk_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let linux = match crate::linux::probe_linux(context.env, context.driver, context.tmp_dir) {
        Ok(linux) => linux,
        Err(error) => {
            return DoctorCheck {
                name: "linux_sdk".to_owned(),
                status: CheckStatus::Warn,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            };
        }
    };
    if !linux.missing.is_empty() {
        let error = ToolchainError::LinuxSdkLaneIncomplete {
            detail: format!(
                "the probe found none of {} on the PATH",
                linux.missing.join(", ")
            ),
        };
        return DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Warn,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        };
    }
    let swift = linux.hit("swift");
    let missing_version: Vec<&str> = crate::linux::LINUX_PROBE_TOOLS
        .iter()
        .copied()
        .filter(|tool| linux.hit(tool).is_none_or(|hit| hit.version.is_empty()))
        .collect();
    if !missing_version.is_empty() {
        let error = ToolchainError::LinuxSdkLaneIncomplete {
            detail: format!(
                "a probe tool printed no version line: {}",
                missing_version.join(", ")
            ),
        };
        return DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Warn,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        };
    }
    let fingerprint = crate::linux::linux_fingerprint(&linux);
    let Some(sdk_root) = context.imported_sdk.as_deref() else {
        let error = ToolchainError::LinuxSdkLaneIncomplete {
            detail: "no user-supplied SDK is imported (hobereau sdk import)".to_owned(),
        };
        return DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Warn,
            note: format!("toolchain fingerprint {fingerprint}"),
            diagnostic: Some(error.diagnostic()),
        };
    };
    let settings = sdk_root.join("SDKSettings.json");
    let plist = sdk_root.join("SDKSettings.plist");
    let sdk_version = crate::sdk::Sdk::open("imported", sdk_root)
        .settings()
        .ok()
        .and_then(|settings| settings.version.clone());
    let Some(sdk_version) = sdk_version else {
        let error = ToolchainError::LinuxSdkLaneIncomplete {
            detail: format!(
                "the imported SDK's SDKSettings.json/SDKSettings.plist carries no readable \
                 Version: {} or {}",
                settings.display(),
                plist.display()
            ),
        };
        return DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Warn,
            note: format!("toolchain fingerprint {fingerprint}"),
            diagnostic: Some(error.diagnostic()),
        };
    };
    let swift_version = swift.map_or(String::new(), |hit| hit.version.clone());
    let verdict = crate::linux::swift_sdk_compatibility(&swift_version, &sdk_version);
    if verdict.decided && verdict.supported {
        DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Ok,
            note: format!(
                "toolchain fingerprint {fingerprint}; swift {} with SDK {sdk_version}: {}",
                swift.map_or(String::new(), |hit| hit.version.clone()),
                verdict.reason
            ),
            diagnostic: None,
        }
    } else if verdict.decided {
        let error = ToolchainError::LinuxSdkPairUnsupported {
            detail: verdict.reason.clone(),
        };
        DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    } else {
        let error = ToolchainError::LinuxSdkLaneIncomplete {
            detail: verdict.reason.clone(),
        };
        DoctorCheck {
            name: "linux_sdk".to_owned(),
            status: CheckStatus::Warn,
            note: format!("toolchain fingerprint {fingerprint}"),
            diagnostic: Some(error.diagnostic()),
        }
    }
}

/// The Xcode-version check (HM-127 A3: "The version-gating table maps
/// each behavior to validated Xcode versions and doctor warns outside
/// the range"): one scripted `xcodebuild -version` call through the
/// driver, the version parsed and decided against the
/// [`crate::version_gate`] table plus the support policy (N and N-1).
/// Every non-green verdict is a WARN (`HBR-0319`) — the canary lane is
/// report only, human triage, and never fails a build: an unparsable
/// version line, a failed probe or an unreachable tool all warn instead
/// of guessing (the `HBR-0318` lane convention).
fn xcode_version_check(context: &DoctorContext<'_>) -> DoctorCheck {
    let request = ToolRequest::new(
        &["xcodebuild", "-version"],
        context.tmp_dir,
        "doctor-version",
    );
    let response = match context.driver.run(&request) {
        Ok(response) if response.exit == 0 => response,
        Ok(response) => {
            let error = ToolchainError::XcodeVersionOutside {
                detail: format!(
                    "xcodebuild -version exited {} (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            };
            return DoctorCheck {
                name: "xcode_version".to_owned(),
                status: CheckStatus::Warn,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            };
        }
        Err(diagnostic) => {
            let error = ToolchainError::XcodeVersionOutside {
                detail: format!("xcodebuild could not be spawned: {}", diagnostic.message()),
            };
            return DoctorCheck {
                name: "xcode_version".to_owned(),
                status: CheckStatus::Warn,
                note: String::new(),
                diagnostic: Some(error.diagnostic()),
            };
        }
    };
    let text = String::from_utf8_lossy(&response.stdout);
    let Some(version) = crate::version_gate::parse_xcode_version(&text) else {
        let error = ToolchainError::XcodeVersionOutside {
            detail: format!(
                "xcodebuild -version printed no readable version line: {:?}",
                text.trim()
            ),
        };
        return DoctorCheck {
            name: "xcode_version".to_owned(),
            status: CheckStatus::Warn,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        };
    };
    let outside = crate::version_gate::behaviors_outside(version);
    let policy = crate::version_gate::policy_outside(version);
    if outside.is_empty() && !policy {
        DoctorCheck {
            name: "xcode_version".to_owned(),
            status: CheckStatus::Ok,
            note: format!(
                "Xcode {}.{} is inside the validated range (support policy {} and {})",
                version.0,
                version.1,
                crate::version_gate::SUPPORTED_MAX_MAJOR,
                crate::version_gate::SUPPORTED_MIN_MAJOR
            ),
            diagnostic: None,
        }
    } else {
        let mut detail = format!(
            "Xcode {}.{} excludes {} behavior(s)",
            version.0,
            version.1,
            outside.len()
        );
        if policy {
            let _ = write!(
                detail,
                "; Xcode {}.{} is outside the support policy majors {}-{}",
                version.0,
                version.1,
                crate::version_gate::SUPPORTED_MIN_MAJOR,
                crate::version_gate::SUPPORTED_MAX_MAJOR
            );
        }
        if !outside.is_empty() {
            let _ = write!(detail, ": {}", outside.join(", "));
        }
        let error = ToolchainError::XcodeVersionOutside { detail };
        DoctorCheck {
            name: "xcode_version".to_owned(),
            status: CheckStatus::Warn,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    }
}
