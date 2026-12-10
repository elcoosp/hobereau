//! The import report (HM-54 A2/A3): static analysis of each detected
//! input through the real importer seams, matched against the
//! unsupported-feature registry, rendered as deterministic human text or
//! JSON with the readiness score.
//!
//! The analysis is read-only: it lowers `Package.swift` with
//! [`hbr_swiftpm::parse_manifest`] and `project.pbxproj` with
//! [`hbr_pbxproj::import_project_str`], and never edits project files
//! (FENCE: no settings migration beyond the `init` manifest).

use std::collections::BTreeSet;
use std::path::Path;

use hbr_model::PhaseKind;
use hbr_pbxproj::import_project_str;
use hbr_swiftpm::{SwiftpmError, TargetKind, parse_manifest};
use serde::Serialize;

use crate::detect::{Detection, ProjectKind, detect};
use crate::error::{ImportError, ImportResult};
use crate::registry::{Severity, entry_for_code};

/// The report JSON's schema label (versioned, additive changes only).
pub const REPORT_SCHEMA: &str = "import-report-v1";

/// One enumerated finding: a registry feature observed in the input, with
/// its code, severity, planned milestone, evidence and workaround (A2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The rendered registry code label (`"HBR-2901"`).
    pub code: String,
    /// The stable feature id (`"plugin-target"`).
    pub feature: String,
    /// The severity (`"blocked"` | `"gated"`).
    pub severity: String,
    /// The planned milestone id (`"HM-53"`).
    pub milestone: String,
    /// Where the feature was observed (`"Package.swift target Gen"`),
    /// deterministic per input.
    pub evidence: String,
    /// The workaround until the milestone lands.
    pub workaround: String,
}

/// The readiness score and its verdict (A2's "readiness score"): the
/// score starts at 100, every blocked finding costs 20, every gated
/// finding costs 5, floored at 0; the verdict is `blocked` when any
/// blocked finding exists, else `gated` when any gated finding exists,
/// else `ready`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Readiness {
    /// The score, `0..=100`.
    pub score: u16,
    /// The verdict (`"ready"` | `"gated"` | `"blocked"`).
    pub verdict: &'static str,
}

/// The deterministic import report over one analysis root (A3: same
/// inputs, byte-identical human and JSON output).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    /// The schema label (`"import-report-v1"`).
    pub schema: &'static str,
    /// The analysis root as the caller passed it (never canonicalized).
    pub root: String,
    /// The detected inputs, sorted by path.
    pub detected: Vec<DetectionJson>,
    /// The findings, sorted by (code, evidence) and deduplicated.
    pub findings: Vec<Finding>,
    /// The readiness score and verdict.
    pub readiness: Readiness,
}

/// One detected input as serialized in the report (fixed field order).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DetectionJson {
    /// The input kind (`"swiftpm"` | `"xcodeproj"` | `"xcworkspace"`).
    pub kind: String,
    /// The root-relative path.
    pub path: String,
    /// The short name.
    pub name: String,
}

/// Analyzes the project inputs at `root` and returns the report; `label`
/// is the root as rendered in the output (the CLI passes the argument as
/// typed, so output never carries a canonicalized absolute path).
///
/// Parser diagnostics ride through with the owning importer's registry
/// code ([`ImportError::Parser`]).
///
/// # Errors
///
/// [`ImportError::NoProject`] when nothing is detected;
/// [`ImportError::InputUnreadable`] for I/O failures;
/// [`ImportError::Parser`] when an importer rejects its input.
pub fn analyze(root: &Path, label: &str) -> ImportResult<ImportReport> {
    let detections = detect(root)?;
    let mut findings: Vec<Finding> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut detected = Vec::new();
    for detection in &detections {
        detected.push(DetectionJson {
            kind: detection.kind.as_str().to_owned(),
            path: detection.path.clone(),
            name: detection.name.clone(),
        });
        match detection.kind {
            ProjectKind::SwiftPackage => {
                if let Some(name) = analyze_swiftpm(root, detection, &mut seen, &mut findings)? {
                    // The parsed manifest name refines the directory-stem
                    // detection name (deterministic, input-derived).
                    if let Some(entry) = detected.last_mut() {
                        entry.name = name;
                    }
                }
            }
            ProjectKind::XcodeProject => {
                analyze_xcodeproj(root, detection, &mut seen, &mut findings)?;
            }
            // The workspace document itself carries no analyzable build
            // settings in phase 1; the contained `.xcodeproj` siblings are
            // detected and analyzed as their own inputs.
            ProjectKind::XcodeWorkspace => {}
        }
    }
    detected.sort_by(|a, b| a.path.cmp(&b.path));
    findings.sort_by_key(|finding| (finding.code.clone(), finding.evidence.clone()));

    let readiness = score_readiness(&findings);
    Ok(ImportReport {
        schema: REPORT_SCHEMA,
        root: label.to_owned(),
        detected,
        findings,
        readiness,
    })
}

/// The readiness score: 100 minus 20 per blocked finding and 5 per gated
/// finding, floored at 0; the verdict follows the worst severity present.
fn score_readiness(findings: &[Finding]) -> Readiness {
    let blocked = findings
        .iter()
        .filter(|finding| finding.severity == Severity::Blocked.as_str())
        .count();
    let gated = findings
        .iter()
        .filter(|finding| finding.severity == Severity::Gated.as_str())
        .count();
    let penalty = u16::try_from(blocked)
        .map_or(u16::MAX, |blocked| blocked.saturating_mul(20))
        .saturating_add(u16::try_from(gated).map_or(u16::MAX, |gated| gated.saturating_mul(5)));
    let score = 100_u16.saturating_sub(penalty);
    let verdict = if blocked > 0 {
        "blocked"
    } else if gated > 0 {
        "gated"
    } else {
        "ready"
    };
    Readiness { score, verdict }
}

/// Records one finding if the (code, evidence) pair is new.
fn push_finding(
    code: u16,
    evidence: String,
    seen: &mut BTreeSet<(u16, String)>,
    findings: &mut Vec<Finding>,
) {
    if !seen.insert((code, evidence.clone())) {
        return;
    }
    let Some(entry) = entry_for_code(code) else {
        return;
    };
    findings.push(Finding {
        code: entry.code_label.to_owned(),
        feature: entry.feature.to_owned(),
        severity: entry.severity.as_str().to_owned(),
        milestone: entry.milestone.to_owned(),
        evidence,
        workaround: entry.workaround.to_owned(),
    });
}

/// The static analysis of one `Package.swift` (HM-23's lower seam);
/// returns the parsed package name for the report's detection entry.
fn analyze_swiftpm(
    root: &Path,
    detection: &Detection,
    seen: &mut BTreeSet<(u16, String)>,
    findings: &mut Vec<Finding>,
) -> ImportResult<Option<String>> {
    let text = std::fs::read_to_string(root.join(&detection.path)).map_err(|source| {
        ImportError::InputUnreadable {
            detail: format!("cannot read {}: {source}", detection.path),
        }
    })?;
    let manifest = parse_manifest(&text).map_err(|reason| ImportError::Parser {
        diagnostic: SwiftpmError::ManifestUnsupported { reason }.diagnostic(),
    })?;
    let parsed_name = manifest.name.clone();
    for platform in &manifest.platforms {
        if platform.name != "macos" {
            push_finding(
                2902,
                format!("{} platform {}", detection.path, platform.name),
                seen,
                findings,
            );
        }
    }
    for target in &manifest.targets {
        match &target.kind {
            TargetKind::Plugin { capability } => {
                let capability = match capability {
                    hbr_swiftpm::PluginCapability::BuildTool => "build-tool",
                    hbr_swiftpm::PluginCapability::Macro => "macro",
                };
                push_finding(
                    2901,
                    format!(
                        "{} target {} declares a plugin ({capability})",
                        detection.path, target.name
                    ),
                    seen,
                    findings,
                );
            }
            TargetKind::Macro => {
                push_finding(
                    3101,
                    format!(
                        "{} target {} is a macro target",
                        detection.path, target.name
                    ),
                    seen,
                    findings,
                );
            }
            TargetKind::Binary { .. }
            | TargetKind::Library { .. }
            | TargetKind::Executable
            | TargetKind::Test
            | TargetKind::SystemLibrary => {}
        }
        for resource in &target.resources {
            if has_extension(&resource.path, "xcassets") {
                push_finding(
                    2903,
                    format!(
                        "{} target {} resource {}",
                        detection.path, target.name, resource.path
                    ),
                    seen,
                    findings,
                );
            }
        }
    }
    Ok(Some(parsed_name))
}

/// The build settings that carry identity signing beyond the ad-hoc
/// sealing hbr-sign implements (HM-78); empty values are inert.
const SIGNING_KEYS: [&str; 4] = [
    "CODE_SIGN_IDENTITY",
    "DEVELOPMENT_TEAM",
    "PROVISIONING_PROFILE_SPECIFIER",
    "CODE_SIGN_ENTITLEMENTS",
];

/// The static analysis of one `*.xcodeproj` (HM-36/37's lower seam).
fn analyze_xcodeproj(
    root: &Path,
    detection: &Detection,
    seen: &mut BTreeSet<(u16, String)>,
    findings: &mut Vec<Finding>,
) -> ImportResult<()> {
    let doc_path = root.join(&detection.path).join("project.pbxproj");
    let text =
        std::fs::read_to_string(&doc_path).map_err(|source| ImportError::InputUnreadable {
            detail: format!("cannot read {}: {source}", detection.path),
        })?;
    let project = import_project_str(&text).map_err(|error| ImportError::Parser {
        diagnostic: error.diagnostic(),
    })?;
    for (key, value) in &project.settings {
        if is_signing_setting(key, value) {
            push_finding(2904, format!("project setting {key}"), seen, findings);
        }
    }
    for target in &project.targets {
        for (key, value) in &target.settings {
            if is_signing_setting(key, value) {
                push_finding(
                    2904,
                    format!("target {} setting {key}", target.name),
                    seen,
                    findings,
                );
            }
        }
        for resource in &target.resources {
            if has_extension(resource, "xcassets") {
                push_finding(
                    2903,
                    format!("target {} resource {resource}", target.name),
                    seen,
                    findings,
                );
            }
            if has_extension(resource, "storyboard") || has_extension(resource, "xib") {
                push_finding(
                    2907,
                    format!("target {} resource {resource}", target.name),
                    seen,
                    findings,
                );
            }
        }
        for phase in &target.phases {
            if phase.kind != PhaseKind::Script {
                continue;
            }
            let evidence = match &phase.payload {
                hbr_model::PhasePayload::Script(script) => match &script.name {
                    Some(name) => {
                        format!("target {} script phase \"{name}\"", target.name)
                    }
                    None => format!("target {} unnamed script phase", target.name),
                },
                _ => format!("target {} script phase", target.name),
            };
            push_finding(2801, evidence, seen, findings);
        }
    }
    Ok(())
}

/// Whether one build setting is an inert-empty value (`""`, `"-"`, or
/// unset): Xcode uses these to disable the setting.
fn is_signing_setting(key: &str, value: &str) -> bool {
    SIGNING_KEYS.contains(&key) && !value.is_empty() && value != "-"
}

/// A case-insensitive extension check for importer-declared paths
/// (Xcode writes resource extensions in any case).
fn has_extension(path: &str, extension: &str) -> bool {
    let dot = format!(".{extension}");
    path.to_lowercase().ends_with(&dot)
}

impl ImportReport {
    /// The human rendering (A3: deterministic): the detected inputs, then
    /// one line per finding with its workaround, then the readiness line.
    #[must_use]
    pub fn render_human(&self) -> String {
        use std::fmt::Write as IoFmtWrite;

        let mut out = String::new();
        let _ = write!(out, "import report: {}", self.root);
        if self.detected.is_empty() {
            out.push_str("\ndetected: (none)");
        } else {
            out.push_str("\ndetected:");
            for item in &self.detected {
                let _ = write!(out, "\n  {} {} ({})", item.kind, item.path, item.name);
            }
        }
        if self.findings.is_empty() {
            out.push_str("\nfindings: (none)");
        } else {
            out.push_str("\nfindings:");
            for finding in &self.findings {
                let _ = write!(
                    out,
                    "\n  {} [{}] {} ({}): {}",
                    finding.code,
                    finding.severity,
                    finding.feature,
                    finding.milestone,
                    finding.evidence
                );
                let _ = write!(out, "\n    workaround: {}", finding.workaround);
            }
        }
        let _ = write!(
            out,
            "\nreadiness: {}/100 ({})",
            self.readiness.score, self.readiness.verdict
        );
        out
    }

    /// The report JSON as one object (A3: fixed key order, sorted arrays,
    /// schema-labeled for the append-only report contract).
    #[must_use]
    pub fn report_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|error| {
            serde_json::json!({
                "schema": REPORT_SCHEMA,
                "error": format!("report serialization failed: {error}"),
            })
        })
    }
}
