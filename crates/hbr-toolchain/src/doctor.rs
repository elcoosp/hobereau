//! The doctor (docs/ARCHITECTURE.md §12 HM-06): per-check ok|warn|fail
//! emission with HBR codes and remediation. A missing SDK yields a failed
//! check with `HBR-0307` — never a panic (A3).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use hbr_diag::Diagnostic;
use hbr_fixtures::ToolDriver;

use crate::error::ToolchainError;
use crate::probe::{ToolchainLayout, probe};

pub use crate::env::ToolEnv;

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
    /// The stable check name (`developer_dir`, `toolchain_layout`,
    /// `required_tools`, `sdk`).
    pub name: String,
    /// The verdict.
    pub status: CheckStatus,
    /// Human note for ok/warn states (kept short, no codes).
    pub note: String,
    /// The registered diagnostic for a non-ok verdict.
    pub diagnostic: Option<Diagnostic>,
}

/// The doctor report: checks in fixed order, renderable to deterministic
/// human text and JSON.
#[derive(Debug)]
pub struct DoctorReport {
    checks: Vec<DoctorCheck>,
}

/// The fixed check order (deterministic renders rely on it).
const CHECK_NAMES: [&str; 4] = ["developer_dir", "toolchain_layout", "required_tools", "sdk"];

impl DoctorReport {
    /// Runs the doctor: probe the layout from `env` (via `driver`) and
    /// evaluate every check against it. A probe failure fails all four
    /// checks with the probe's diagnostic — nothing panics.
    #[must_use]
    pub fn run(
        env: &BTreeMap<String, String>,
        driver: &dyn ToolDriver,
        tmp_dir: &Path,
    ) -> DoctorReport {
        let mut scrubbed = ToolEnv::from_env(env, tmp_dir);
        let layout = match probe(env, driver) {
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
        if let Some(sdk_root) = &layout.sdk_root {
            scrubbed = scrubbed.with_sdk_root(sdk_root.display().to_string());
        }
        // The scrub map is part of the report's evidence (§6 whitelist).
        let _ = scrubbed.scrub();

        DoctorReport {
            checks: vec![
                developer_dir_check(&layout),
                toolchain_layout_check(&layout),
                required_tools_check(&layout),
                sdk_check(&layout),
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
        let mut out = String::from("doctor:\n");
        for check in &self.checks {
            let _ = writeln!(out, "  {:<17} {:<5}", check.name, check.status.name());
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

    /// Deterministic JSON render (with `serde_json`'s sorted object keys), one
    /// final object — the shape `hobereau doctor --json` will emit at
    /// HM-12.
    ///
    /// # Panics
    ///
    /// Never in practice: the render is built from plain strings and
    /// numbers, which cannot fail to serialize; a panic would be a
    /// `serde_json` defect.
    #[must_use]
    pub fn render_json(&self) -> String {
        let value = serde_json::json!({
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

/// The developer-dir check: the probe already resolved it, so ok.
fn developer_dir_check(layout: &ToolchainLayout) -> DoctorCheck {
    DoctorCheck {
        name: "developer_dir".to_owned(),
        status: CheckStatus::Ok,
        note: layout.developer_dir.display().to_string(),
        diagnostic: None,
    }
}

/// The toolchain-layout check: `Toolchains/XcodeDefault.xctoolchain` exists.
fn toolchain_layout_check(layout: &ToolchainLayout) -> DoctorCheck {
    if layout.toolchain_dir.is_dir() {
        DoctorCheck {
            name: "toolchain_layout".to_owned(),
            status: CheckStatus::Ok,
            note: layout.toolchain_dir.display().to_string(),
            diagnostic: None,
        }
    } else {
        let error = ToolchainError::Probe {
            detail: format!(
                "toolchain directory is missing: {}",
                layout.toolchain_dir.display()
            ),
        };
        DoctorCheck {
            name: "toolchain_layout".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    }
}

/// The required-tools check: every [`crate::probe::REQUIRED_TOOLS`] entry
/// exists; the failure message lists all missing tools at once.
fn required_tools_check(layout: &ToolchainLayout) -> DoctorCheck {
    if layout.missing_tools.is_empty() {
        DoctorCheck {
            name: "required_tools".to_owned(),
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
            name: "required_tools".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        }
    }
}

/// The SDK check: a `MacOSX*.sdk` was discovered; missing yields `HBR-0307`.
fn sdk_check(layout: &ToolchainLayout) -> DoctorCheck {
    let Some(sdk_root) = &layout.sdk_root else {
        let error = ToolchainError::SdkMissing {
            root: layout
                .developer_dir
                .join("Platforms/MacOSX.platform/Developer/SDKs"),
        };
        return DoctorCheck {
            name: "sdk".to_owned(),
            status: CheckStatus::Fail,
            note: String::new(),
            diagnostic: Some(error.diagnostic()),
        };
    };
    DoctorCheck {
        name: "sdk".to_owned(),
        status: CheckStatus::Ok,
        note: sdk_root.display().to_string(),
        diagnostic: None,
    }
}
