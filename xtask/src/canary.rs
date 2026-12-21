//! The Xcode beta canary (HM-127): run the settings and argv oracles
//! against the newest Xcode the captures record, compare the fresh data
//! against the validated baselines, and post a drift report — report
//! only, human triage, never a gate failure (the FENCE: no auto-merge of
//! drift fixes).
//!
//! The canary composes the REAL oracle engines: the settings half is
//! [`crate::oracle::diff`] over [`crate::oracle::resolve_tuple_settings`]
//! (the real `hbr-model` resolution seam) and the argv half is
//! [`crate::argv_oracle::diff`] over [`crate::argv_oracle::planned_invocations`]
//! (the real `hbr-compile` synthesis seam) — the same engines the
//! session gates run, fed with the captures the nightly macOS job
//! records against the newest Xcode. On Linux every tool call rides the
//! [`ToolDriver`] seam with scripted fixtures (the T2 tier); the T3 tier
//! (the real beta host) runs the identical module through
//! `.github/workflows/canary.yml`.
//!
//! Beyond the two oracles the drift report carries what the capture
//! stamps and SDK inventory expose: tool-output drift (the recorded
//! `xcodebuild -version` lines moved), SDK-structure drift (a platform
//! appeared or vanished), the capability probes' classification of the
//! toolchain's features (unprobed ones listed, A2) and the version-gate
//! rows rendered from `hbr-toolchain`'s table (A3 — the doctor's warn
//! decision uses the same table).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_exec::{ToolDriver, ToolRequest};
use serde::{Deserialize, Serialize};

use crate::argv_oracle::{ArgvCapture, ArgvRatchet, ArgvReport};
use crate::error::{XtaskError, XtaskResult};
use crate::oracle::{Capture, CaptureStamps, OracleReport, Ratchet};

/// The drift report schema (`hbr-canary-report/v1`): additive like every
/// first-party schema; the A2/A3 sections joined in HM-127's own JSON.
pub const REPORT_SCHEMA: &str = "hbr-canary-report/v1";

/// The report files `post` writes into the output directory.
pub const REPORT_JSON: &str = "canary-report.json";
/// The human-readable report file `post` writes.
pub const REPORT_MD: &str = "canary-report.md";
/// The next run's baseline file `post` writes (the fresh stamps and the
/// fresh SDK inventory — the nightly job uploads it as the artifact the
/// following run downloads).
pub const BASELINE_JSON: &str = "canary-baseline.json";

/// One registered capability probe (A2: "Capability probes classify new
/// toolchain features"): a stable feature key, its summary and the one
/// scripted tool call that detects it through the [`ToolDriver`] seam.
#[derive(Clone, Copy, Debug)]
pub struct Capability {
    /// The stable feature key (kebab-case, matches the report rows).
    pub feature: &'static str,
    /// What the capability is and which record documents the probe.
    pub summary: &'static str,
    /// The scripted argv the probe runs.
    pub argv: &'static [&'static str],
    /// The probe label the request carries (traceability).
    pub label: &'static str,
}

/// The registered capability probes (the doctor's scripted tool checks
/// are the same probes: each entry's argv matches one doctor probe call,
/// so the canary classifies exactly what the doctor later acts on).
pub const PROBED_CAPABILITIES: &[Capability] = &[
    Capability {
        feature: "metal-toolchain-component",
        summary: "the Metal toolchain component (`metal --version`, ADR-0025, \
                  the doctor metal check)",
        argv: &["metal", "--version"],
        label: "canary-capability-metal",
    },
    Capability {
        feature: "peregrine-linker",
        summary: "the peregrine linker cache (`pgr --version`, the doctor \
                  peregrine check)",
        argv: &["pgr", "--version"],
        label: "canary-capability-peregrine",
    },
    Capability {
        feature: "keychain-security-cli",
        summary: "the macOS Keychain credential CLI (`security --version`, \
                  HM-79, the doctor secrets check)",
        argv: &["security", "--version"],
        label: "canary-capability-security",
    },
];

/// A capability's classification (A2): probed present, probed absent, or
/// unprobed — the toolchain advertises it and no registered probe covers
/// it (the report lists unprobed ones for human triage).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapabilityVerdict {
    /// The probe's scripted call exited 0 — the capability is present.
    Present,
    /// The probe failed or exited non-zero — not usable on this host.
    Absent,
    /// No registered probe covers this feature — needs a probe.
    Unprobed,
}

impl CapabilityVerdict {
    /// The stable lowercase name used in renders.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            CapabilityVerdict::Present => "present",
            CapabilityVerdict::Absent => "absent",
            CapabilityVerdict::Unprobed => "unprobed",
        }
    }
}

/// One capability row of the drift report (A2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRow {
    /// The feature key.
    pub feature: String,
    /// What the capability is (or, for an unprobed one, what was seen).
    pub summary: String,
    /// The classification.
    pub verdict: CapabilityVerdict,
}

/// One tool-output drift row: a recorded stamp line moved between the
/// baseline and the fresh captures (A1's "tool outputs").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDrift {
    /// The stamp that moved (`xcode_version`, `xcode_build`,
    /// `sdk_version`).
    pub tool: String,
    /// The baseline value.
    pub baseline: String,
    /// The fresh value.
    pub fresh: String,
}

/// One SDK-structure change (A1's "SDK structure").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdkChange {
    /// The platform appeared in the fresh inventory.
    Added,
    /// The platform vanished from the fresh inventory.
    Removed,
}

impl SdkChange {
    /// The stable lowercase name used in renders.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            SdkChange::Added => "added",
            SdkChange::Removed => "removed",
        }
    }
}

/// One SDK-structure drift row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdkDrift {
    /// The `-showsdks` inventory entry (`macosx`, `iphoneos18.2`, …).
    pub sdk: String,
    /// What changed.
    pub change: SdkChange,
}

/// One rendered version-gate row (A3): the behavior's validated window
/// straight from `hbr-toolchain`'s table — the doctor's warn decision
/// reads the same rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionGateRow {
    /// The behavior key.
    pub behavior: String,
    /// The record that validated the window.
    pub summary: String,
    /// The lowest validated `(major, minor)` (inclusive).
    pub min: (u16, u16),
    /// The highest validated `(major, minor)` (inclusive), or `null`
    /// when the record names no ceiling.
    pub max: Option<(u16, u16)>,
}

/// The version-gate verdict for the fresh captures' Xcode (A3): inside
/// every window, outside named windows, or undecided (no readable
/// version line — the lane never guesses).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateVerdict {
    /// Every behavior's window covers the fresh version and the support
    /// policy majors hold.
    Inside,
    /// The fresh version excludes the named behaviors (or the policy).
    Outside {
        /// The excluded behavior keys, in table order.
        behaviors: Vec<String>,
    },
    /// The fresh stamps carry no readable version line.
    Undecided {
        /// What was read instead.
        detail: String,
    },
}

/// The drift report (A1's evidence): the two real oracle reports, the
/// tool/SDK drift rows, the capability classification (A2) and the
/// version-gate rows (A3). `drift` marks anything to triage; a drifted
/// report is still a successful run — the canary never fails the main
/// pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftReport {
    /// The report schema ([`REPORT_SCHEMA`]).
    pub schema: String,
    /// The command label (`canary`).
    pub command: String,
    /// The validated baseline stamps the drift is measured from.
    pub baseline_stamps: CaptureStamps,
    /// The fresh captures' stamps.
    pub fresh_stamps: CaptureStamps,
    /// Tool-output drift rows (sorted by stamp name).
    pub tool_drift: Vec<ToolDrift>,
    /// SDK-structure drift rows (sorted by SDK name).
    pub sdk_drift: Vec<SdkDrift>,
    /// The settings-oracle report (the real parity engine's own shape).
    pub settings: OracleReport,
    /// The argv-oracle report (the real conformance engine's own shape).
    pub argv: ArgvReport,
    /// The capability classification rows (A2; sorted by feature).
    pub capabilities: Vec<CapabilityRow>,
    /// The version-gate table rows (A3, in table order).
    pub version_gates: Vec<VersionGateRow>,
    /// The version-gate verdict over the fresh Xcode.
    pub gate_verdict: GateVerdict,
    /// The fresh SDK inventory (sorted, deduplicated) — the evidence
    /// `post` renders into the next run's baseline.
    pub fresh_sdks: Vec<String>,
    /// `true` when any section carries something to triage.
    pub drift: bool,
}

/// The next run's baseline: the last posted run's fresh stamps and SDK
/// inventory (the file `post` writes and the nightly job uploads).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    /// The baseline schema marker (`hbr-canary-baseline-v1`).
    pub schema: String,
    /// The validated run's stamps.
    pub stamps: CaptureStamps,
    /// The validated run's SDK inventory (sorted).
    pub sdks: Vec<String>,
}

/// The canary's inputs: the fresh captures the nightly job (or the
/// scripted fixtures) recorded, the checked-in ratchets both oracles
/// compare against, and the validated baseline the drift is measured
/// from.
pub struct CanaryInputs<'a> {
    /// The fresh settings captures (`tools/oracle/captures` on the job).
    pub settings_captures: &'a [Capture],
    /// The fresh argv captures (`tools/argv-oracle/captures`).
    pub argv_captures: &'a [ArgvCapture],
    /// The settings ratchet (shrink-only, HM-39).
    pub settings_ratchet: &'a Ratchet,
    /// The argv ratchet (shrink-only, HM-40).
    pub argv_ratchet: &'a ArgvRatchet,
    /// The module-cache fingerprint the planned side carries (rides the
    /// allowlisted flag; its value never enters a comparison).
    pub fingerprint: &'a str,
    /// The validated baseline stamps.
    pub baseline_stamps: &'a CaptureStamps,
    /// The validated baseline SDK inventory.
    pub baseline_sdks: &'a [String],
}

fn canary_error(check: &str, detail: String) -> XtaskError {
    XtaskError::Canary {
        check: check.to_owned(),
        detail,
    }
}

/// Probes one capability through the driver seam: exit 0 = present, a
/// non-zero exit or a spawn failure = absent (the canary lane never
/// fails on a probe — the classification is the report).
fn probe_capability(driver: &dyn ToolDriver, capability: &Capability, tmp_dir: &Path) -> bool {
    let request = ToolRequest::new(capability.argv, tmp_dir, capability.label);
    driver
        .run(&request)
        .is_ok_and(|response| response.exit == 0)
}

/// The SDK platform family of an inventory entry: the token before the
/// first digit (`macosx` from `macosx`, `iphoneos` from `iphoneos18.2`).
fn sdk_family(sdk: &str) -> &str {
    match sdk.find(|character: char| character.is_ascii_digit()) {
        Some(index) if index > 0 => &sdk[..index],
        _ => sdk,
    }
}

/// Runs the registered capability probes and classifies the fresh SDK
/// inventory (A2): probed features carry their presence verdict; SDK
/// platform families no registered probe covers are listed as unprobed.
///
/// # Errors
///
/// Never in practice: the classification reads only scripted probe
/// verdicts and the inventory list it is handed (a failing probe is an
/// `Absent` verdict, not an error).
pub fn classify_capabilities(
    driver: &dyn ToolDriver,
    tmp_dir: &Path,
    fresh_sdks: &[String],
) -> XtaskResult<Vec<CapabilityRow>> {
    let mut rows: Vec<CapabilityRow> = Vec::new();
    for capability in PROBED_CAPABILITIES {
        let verdict = if probe_capability(driver, capability, tmp_dir) {
            CapabilityVerdict::Present
        } else {
            CapabilityVerdict::Absent
        };
        rows.push(CapabilityRow {
            feature: capability.feature.to_owned(),
            summary: capability.summary.to_owned(),
            verdict,
        });
    }
    // The macOS lane is the only one the probe registry covers (the
    // supported-matrix lane, ADR-0031); every other platform family the
    // fresh inventory advertises is an unprobed capability.
    let mut families: BTreeSet<String> = BTreeSet::new();
    for sdk in fresh_sdks {
        let family = sdk_family(sdk);
        if family != "macosx" {
            families.insert(format!("{family} (SDK {sdk})"));
        }
    }
    for family in families {
        rows.push(CapabilityRow {
            feature: family.clone(),
            summary: format!(
                "the fresh SDK inventory lists the {family} platform; no capability \
                 probe covers it (the registered probes cover the macOS lane)"
            ),
            verdict: CapabilityVerdict::Unprobed,
        });
    }
    Ok(rows)
}

/// Probes the fresh SDK inventory through the driver seam: one scripted
/// `xcodebuild -showsdks` call, the `-sdk <name>` entries collected
/// (sorted, deduplicated). A failed or empty probe refuses (P2: never
/// silently skip) — the T3 job's `xcodebuild` answers with the real
/// list.
///
/// # Errors
///
/// [`XtaskError::Canary`] when the probe cannot be spawned, exits
/// non-zero, or prints no `-sdk` entries (the lane refuses rather than
/// comparing against an empty inventory).
pub fn capture_sdk_inventory(driver: &dyn ToolDriver, tmp_dir: &Path) -> XtaskResult<Vec<String>> {
    let request = ToolRequest::new(&["xcodebuild", "-showsdks"], tmp_dir, "canary-showsdks");
    let response = driver.run(&request).map_err(|diagnostic| {
        canary_error(
            "sdk-inventory",
            format!(
                "xcodebuild -showsdks could not be run: {}",
                diagnostic.message()
            ),
        )
    })?;
    if response.exit != 0 {
        return Err(canary_error(
            "sdk-inventory",
            format!(
                "xcodebuild -showsdks exited {} (stderr: {})",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        ));
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    let mut sdks: Vec<String> = Vec::new();
    for line in stdout.lines() {
        if let Some(index) = line.find("-sdk ") {
            let token = line[index + 5..].split_whitespace().next().unwrap_or("");
            if !token.is_empty() && !sdks.iter().any(|existing| existing == token) {
                sdks.push(token.to_owned());
            }
        }
    }
    sdks.sort();
    if sdks.is_empty() {
        return Err(canary_error(
            "sdk-inventory",
            String::from("xcodebuild -showsdks printed no -sdk entries"),
        ));
    }
    Ok(sdks)
}

/// The tool-output drift: every stamp line that moved between the
/// baseline and the fresh captures (sorted by stamp name).
#[must_use]
pub fn tool_drift(baseline: &CaptureStamps, fresh: &CaptureStamps) -> Vec<ToolDrift> {
    let mut drift = Vec::new();
    for (tool, baseline, fresh) in [
        (
            "xcode_version",
            &baseline.xcode_version,
            &fresh.xcode_version,
        ),
        ("xcode_build", &baseline.xcode_build, &fresh.xcode_build),
        ("sdk_version", &baseline.sdk_version, &fresh.sdk_version),
    ] {
        if baseline != fresh {
            drift.push(ToolDrift {
                tool: tool.to_owned(),
                baseline: baseline.clone(),
                fresh: fresh.clone(),
            });
        }
    }
    drift
}

/// The SDK-structure drift: the sorted set difference between the
/// baseline and the fresh inventories (added and removed platforms).
#[must_use]
pub fn sdk_drift(baseline: &[String], fresh: &[String]) -> Vec<SdkDrift> {
    let baseline: BTreeSet<&String> = baseline.iter().collect();
    let fresh: BTreeSet<&String> = fresh.iter().collect();
    let mut drift: Vec<SdkDrift> = Vec::new();
    for sdk in fresh.difference(&baseline) {
        drift.push(SdkDrift {
            sdk: (*sdk).clone(),
            change: SdkChange::Added,
        });
    }
    for sdk in baseline.difference(&fresh) {
        drift.push(SdkDrift {
            sdk: (*sdk).clone(),
            change: SdkChange::Removed,
        });
    }
    drift
}

/// The version-gate rows (the table render, A3) and the verdict over the
/// fresh stamps' version line — the same table the doctor's
/// `xcode_version` check decides from.
#[must_use]
pub fn version_gates(fresh_stamps: &CaptureStamps) -> (Vec<VersionGateRow>, GateVerdict) {
    let rows: Vec<VersionGateRow> = hbr_toolchain::version_gate::VALIDATED_BEHAVIORS
        .iter()
        .map(|gate| VersionGateRow {
            behavior: gate.behavior.to_owned(),
            summary: gate.summary.to_owned(),
            min: gate.min,
            max: gate.max,
        })
        .collect();
    let version = hbr_toolchain::version_gate::parse_xcode_version(&fresh_stamps.xcode_version);
    let verdict = match version {
        Some(version) => {
            let outside = hbr_toolchain::version_gate::behaviors_outside(version);
            if outside.is_empty() && !hbr_toolchain::version_gate::policy_outside(version) {
                GateVerdict::Inside
            } else {
                GateVerdict::Outside {
                    behaviors: outside.into_iter().map(str::to_owned).collect(),
                }
            }
        }
        None => GateVerdict::Undecided {
            detail: format!(
                "no readable version line in {:?}",
                fresh_stamps.xcode_version.trim()
            ),
        },
    };
    (rows, verdict)
}

/// Runs the canary (A1: "The canary job runs the settings and argv
/// oracles against the newest Xcode and posts a drift report without
/// failing the main pipeline"): both real oracle engines over the fresh
/// captures, the stamps/SDK drift, the capability classification (A2)
/// and the version-gate rows (A3). Drift is data — every oracle report
/// (even a non-parity one) is a successful run; only infra failures
/// (unreadable captures, an unusable SDK probe) are errors.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when a tuple or TU cannot be resolved
/// through the real seams (the oracles refuse rather than skip),
/// [`XtaskError::Canary`] when the SDK-inventory probe fails.
pub fn run(
    root: &Path,
    driver: &dyn ToolDriver,
    tmp_dir: &Path,
    inputs: &CanaryInputs<'_>,
) -> XtaskResult<DriftReport> {
    if inputs.settings_captures.is_empty() && inputs.argv_captures.is_empty() {
        return Err(canary_error(
            "inputs",
            String::from(
                "no fresh captures to run the oracles over (record captures \
                 against the newest Xcode first)",
            ),
        ));
    }
    // The real settings oracle: the real parity engine over the real
    // `hbr-model` resolution seam.
    let settings = crate::oracle::diff(
        inputs.settings_captures,
        inputs.settings_ratchet,
        &mut |capture| crate::oracle::resolve_tuple_settings(root, capture),
    )?;
    // The real argv oracle: the real conformance engine over the real
    // `hbr-compile` synthesis seam.
    let argv =
        crate::argv_oracle::diff(inputs.argv_captures, inputs.argv_ratchet, &mut |capture| {
            crate::argv_oracle::planned_invocations(root, capture, inputs.fingerprint)
        })?;
    let fresh_sdks = capture_sdk_inventory(driver, tmp_dir)?;
    let capabilities = classify_capabilities(driver, tmp_dir, &fresh_sdks)?;
    let tool = tool_drift(inputs.baseline_stamps, inputs.fresh_stamps());
    let sdk = sdk_drift(inputs.baseline_sdks, &fresh_sdks);
    let (version_gates_rows, gate_verdict) = version_gates(inputs.fresh_stamps());
    let oracle_drift = !settings.regressions.is_empty()
        || !settings.improvements.is_empty()
        || !argv.oracle_only.is_empty()
        || !argv.improvements.is_empty();
    let gate_drift = matches!(gate_verdict, GateVerdict::Outside { .. });
    let capture_drift = !tool.is_empty() || !sdk.is_empty();
    Ok(DriftReport {
        schema: REPORT_SCHEMA.to_owned(),
        command: String::from("canary"),
        baseline_stamps: inputs.baseline_stamps.clone(),
        fresh_stamps: inputs.fresh_stamps().clone(),
        tool_drift: tool,
        sdk_drift: sdk,
        settings,
        argv,
        capabilities,
        version_gates: version_gates_rows,
        gate_verdict,
        fresh_sdks,
        drift: oracle_drift || gate_drift || capture_drift,
    })
}

impl CanaryInputs<'_> {
    /// The fresh stamps the drift is measured from: the first settings
    /// capture's stamps (sorted by tuple id for determinism), falling
    /// back to the first argv capture's. Empty capture sets are refused
    /// at [`run`]'s callers — the CLI refuses before running.
    #[must_use]
    pub fn fresh_stamps(&self) -> &CaptureStamps {
        if let Some(first) = self.settings_captures.first() {
            &first.stamps
        } else if let Some(first) = self.argv_captures.first() {
            &first.stamps
        } else {
            // An empty capture set is refused by `run`; the fallback
            // keeps the accessor total for direct callers.
            self.baseline_stamps
        }
    }
}

impl DriftReport {
    /// The report as a JSON value (the golden rendering).
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// The deterministic human render: one section per drift kind, the
    /// oracle tables' summaries, the capability rows and the gate
    /// verdict — the text `canary-report.md` carries.
    #[must_use]
    pub fn render_report_table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "canary report ({})", self.schema);
        let _ = writeln!(
            out,
            "  baseline xcode: {}",
            self.baseline_stamps.xcode_version
        );
        let _ = writeln!(out, "  fresh xcode:    {}", self.fresh_stamps.xcode_version);
        let _ = writeln!(
            out,
            "  verdict: {}",
            if self.drift { "drift" } else { "no drift" }
        );
        let _ = writeln!(out, "tool outputs:");
        if self.tool_drift.is_empty() {
            let _ = writeln!(out, "  (unchanged)");
        }
        for row in &self.tool_drift {
            let _ = writeln!(out, "  {} {} -> {}", row.tool, row.baseline, row.fresh);
        }
        let _ = writeln!(out, "sdk structure:");
        if self.sdk_drift.is_empty() {
            let _ = writeln!(out, "  (unchanged)");
        }
        for row in &self.sdk_drift {
            let _ = writeln!(out, "  {} {}", row.change.name(), row.sdk);
        }
        let _ = writeln!(
            out,
            "settings oracle: parity {}",
            settings_parity(&self.settings)
        );
        let _ = writeln!(
            out,
            "  compared {} keys ({} matched, {} ratcheted, {} allowlisted), {} regression(s), {} improvement(s)",
            self.settings.keys_compared,
            self.settings.matched,
            self.settings.ratcheted,
            self.settings.allowlisted,
            self.settings.regressions.len(),
            self.settings.improvements.len(),
        );
        for row in &self.settings.regressions {
            let _ = writeln!(
                out,
                "  regression {} {} (oracle {:?}, ours {:?})",
                row.tuple, row.key, row.theirs, row.ours
            );
        }
        for row in &self.settings.improvements {
            let _ = writeln!(out, "  improvement {} {}", row.tuple, row.key);
        }
        let _ = writeln!(
            out,
            "argv oracle: conformance {}",
            if self.argv.conformance { "ok" } else { "drift" }
        );
        let _ = writeln!(
            out,
            "  checked {} tuples / {} TUs, {} oracle-only flag(s), {} improvement(s)",
            self.argv.tuples_checked,
            self.argv.tus_checked,
            self.argv.oracle_only.len(),
            self.argv.improvements.len(),
        );
        for row in &self.argv.oracle_only {
            let _ = writeln!(out, "  oracle-only {} {} {}", row.tuple, row.tu, row.flag);
        }
        for row in &self.argv.improvements {
            let _ = writeln!(out, "  improvement {} {} {}", row.tuple, row.tu, row.flag);
        }
        let _ = writeln!(out, "capabilities:");
        for row in &self.capabilities {
            let _ = writeln!(out, "  {} {}", row.verdict.name(), row.feature);
        }
        let _ = writeln!(out, "version gates:");
        for row in &self.version_gates {
            let _ = writeln!(
                out,
                "  {} min {}.{:02} max {}",
                row.behavior,
                row.min.0,
                row.min.1,
                row.max.map_or_else(
                    || String::from("none"),
                    |max| format!("{}.{}", max.0, max.1),
                ),
            );
        }
        match &self.gate_verdict {
            GateVerdict::Inside => {
                let _ = writeln!(out, "  verdict: inside the validated range");
            }
            GateVerdict::Outside { behaviors } => {
                let _ = writeln!(out, "  verdict: outside ({})", behaviors.join(", "));
            }
            GateVerdict::Undecided { detail } => {
                let _ = writeln!(out, "  verdict: undecided ({detail})");
            }
        }
        out
    }

    /// Posts the report (A1's "posts a drift report without failing the
    /// main pipeline"): writes the JSON report, the human render and the
    /// next run's baseline into `out_dir`, returning the JSON path. A
    /// drifted report posts the same way — the lane is report only.
    ///
    /// # Panics
    ///
    /// Never in practice: the renders serialize plain strings and
    /// numbers, which cannot fail; a panic would be a `serde_json`
    /// defect.
    ///
    /// # Errors
    ///
    /// [`XtaskError::Canary`] when the output directory or a report file
    /// cannot be written.
    pub fn post(&self, out_dir: &Path) -> XtaskResult<PathBuf> {
        std::fs::create_dir_all(out_dir).map_err(|error| {
            canary_error(
                "post",
                format!(
                    "the report dir is not writable: {} ({error})",
                    out_dir.display()
                ),
            )
        })?;
        let json_path = out_dir.join(REPORT_JSON);
        let json = serde_json::to_string_pretty(&self.to_json_value())
            .expect("the drift report serializes");
        std::fs::write(&json_path, json).map_err(|error| {
            canary_error(
                "post",
                format!("{} is not writable ({error})", json_path.display()),
            )
        })?;
        let md_path = out_dir.join(REPORT_MD);
        std::fs::write(&md_path, self.render_report_table()).map_err(|error| {
            canary_error(
                "post",
                format!("{} is not writable ({error})", md_path.display()),
            )
        })?;
        let baseline = Baseline {
            schema: String::from("hbr-canary-baseline-v1"),
            stamps: self.fresh_stamps.clone(),
            sdks: self.fresh_sdks.clone(),
        };
        let baseline_path = out_dir.join(BASELINE_JSON);
        std::fs::write(
            &baseline_path,
            serde_json::to_string_pretty(&baseline).expect("the baseline serializes"),
        )
        .map_err(|error| {
            canary_error(
                "post",
                format!("{} is not writable ({error})", baseline_path.display()),
            )
        })?;
        Ok(json_path)
    }
}

fn settings_parity(settings: &OracleReport) -> &'static str {
    if settings.parity { "ok" } else { "drift" }
}
