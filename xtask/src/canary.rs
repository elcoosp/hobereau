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

/// The baseline schema marker ([`Baseline::schema`]).
pub const BASELINE_SCHEMA: &str = "hbr-canary-baseline-v1";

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
        summary: "the macOS Keychain credential CLI (`security -h`, HM-79, \
                  the doctor secrets check)",
        argv: &["security", "-h"],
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

impl Baseline {
    /// Parses and validates a baseline document: the schema marker must be
    /// [`BASELINE_SCHEMA`] and every SDK entry must be a safe token
    /// ([`is_safe_sdk_token`]) — a stale schema or a hostile entry is a
    /// refusal, never a silently accepted baseline.
    ///
    /// # Errors
    ///
    /// [`XtaskError::Canary`] (`check: "inputs"`) when the JSON does not
    /// parse, carries another schema marker, or lists an unsafe SDK entry.
    pub fn from_json(text: &str) -> XtaskResult<Self> {
        let baseline: Self = serde_json::from_str(text).map_err(|error| {
            canary_error("inputs", format!("the baseline does not parse: {error}"))
        })?;
        if baseline.schema != BASELINE_SCHEMA {
            return Err(canary_error(
                "inputs",
                format!(
                    "the baseline schema {:?} is not {BASELINE_SCHEMA:?}",
                    baseline.schema
                ),
            ));
        }
        for sdk in &baseline.sdks {
            if !is_safe_sdk_token(sdk) {
                return Err(canary_error(
                    "inputs",
                    format!("the baseline lists an unsafe SDK entry: {sdk:?}"),
                ));
            }
        }
        Ok(baseline)
    }
}

/// Loads and validates the previous run's baseline file (`canary-baseline.json`).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the file cannot be read,
/// [`XtaskError::Canary`] when it does not validate (see
/// [`Baseline::from_json`]).
pub fn load_baseline(path: &Path) -> XtaskResult<Baseline> {
    let text = std::fs::read_to_string(path).map_err(|source| XtaskError::RepoFile {
        path: path.to_path_buf(),
        source,
    })?;
    Baseline::from_json(&text)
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

/// Makes sure the probe scratch directory exists: the real driver spawns
/// each tool with `current_dir` set to it, so a missing directory would
/// turn every probe into a spawn failure (and every capability into a
/// silent `Absent`).
fn ensure_probe_dir(tmp_dir: &Path, check: &str) -> XtaskResult<()> {
    std::fs::create_dir_all(tmp_dir).map_err(|error| {
        canary_error(
            check,
            format!(
                "the probe scratch dir is not writable: {} ({error})",
                tmp_dir.display()
            ),
        )
    })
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
/// [`XtaskError::Canary`] when the probe scratch directory cannot be
/// created (a probe spawned from a missing cwd would misclassify as
/// `Absent`); a failing probe itself is an `Absent` verdict, not an error.
pub fn classify_capabilities(
    driver: &dyn ToolDriver,
    tmp_dir: &Path,
    fresh_sdks: &[String],
) -> XtaskResult<Vec<CapabilityRow>> {
    ensure_probe_dir(tmp_dir, "inputs")?;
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
    ensure_probe_dir(tmp_dir, "sdk-inventory")?;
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
            if token.is_empty() {
                continue;
            }
            // Fail closed on a hostile inventory entry: the token becomes
            // a feature key and a baseline entry, so a path escape or a
            // stray separator is refused rather than recorded.
            if !is_safe_sdk_token(token) {
                return Err(canary_error(
                    "sdk-inventory",
                    format!(
                        "xcodebuild -showsdks printed an unsafe SDK entry: {token:?} \
                         (only ASCII letters, digits, '.', '_' and '-' are accepted)"
                    ),
                ));
            }
            if !sdks.iter().any(|existing| existing == token) {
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

/// `true` when `token` is a safe SDK inventory entry: non-empty, ASCII
/// letters, digits, `.`, `_` and `-` only, and no `..` segment. The SDK
/// inventory comes from tool output, so it is validated fail-closed before
/// it becomes a report feature key or a baseline entry.
#[must_use]
pub fn is_safe_sdk_token(token: &str) -> bool {
    !token.is_empty()
        && !token.contains("..")
        && !token.chars().all(|character| character == '.')
        && token.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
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
    drift.sort_by(|left, right| left.tool.cmp(&right.tool));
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
    drift.sort_by(|left, right| {
        left.sdk
            .cmp(&right.sdk)
            .then_with(|| left.change.name().cmp(right.change.name()))
    });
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
        refuse_symlink(out_dir, "the report dir")?;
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
        write_report_file(&json_path, json.as_bytes())?;
        let md_path = out_dir.join(REPORT_MD);
        write_report_file(&md_path, self.render_report_table().as_bytes())?;
        let baseline = Baseline {
            schema: String::from(BASELINE_SCHEMA),
            stamps: self.fresh_stamps.clone(),
            sdks: self.fresh_sdks.clone(),
        };
        let baseline_path = out_dir.join(BASELINE_JSON);
        let baseline_json =
            serde_json::to_string_pretty(&baseline).expect("the baseline serializes");
        write_report_file(&baseline_path, baseline_json.as_bytes())?;
        Ok(json_path)
    }
}

/// Refuses a destination that already exists as a symlink: a report write
/// must never follow a hostile link out of the output directory.
fn refuse_symlink(path: &Path, label: &str) -> XtaskResult<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(canary_error(
            "post",
            format!("{label} is a symlink; refusing to follow it"),
        )),
        Ok(metadata) if metadata.is_dir() && label != "the report dir" => Err(canary_error(
            "post",
            format!("{label} is a directory, not a report file"),
        )),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Writes one report file after refusing a symlinked destination (the
/// hostile-path-escape guard); the write goes through a sibling temp file
/// and a rename so a failed write never leaves a truncated report behind.
fn write_report_file(path: &Path, contents: &[u8]) -> XtaskResult<()> {
    refuse_symlink(path, &path.display().to_string())?;
    let mut temp = path.as_os_str().to_os_string();
    temp.push(".tmp");
    let temp_path = PathBuf::from(temp);
    refuse_symlink(&temp_path, &temp_path.display().to_string())?;
    std::fs::write(&temp_path, contents).map_err(|error| {
        canary_error(
            "post",
            format!("{} is not writable ({error})", path.display()),
        )
    })?;
    std::fs::rename(&temp_path, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp_path);
        canary_error(
            "post",
            format!("{} is not writable ({error})", path.display()),
        )
    })
}

fn settings_parity(settings: &OracleReport) -> &'static str {
    if settings.parity { "ok" } else { "drift" }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};

    use super::{
        BASELINE_SCHEMA, Baseline, CapabilityVerdict, CaptureStamps, GateVerdict, XtaskError,
        capture_sdk_inventory, classify_capabilities, is_safe_sdk_token, load_baseline, sdk_drift,
        sdk_family, tool_drift, version_gates,
    };

    static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

    fn scratch(label: &str) -> std::path::PathBuf {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("xtask-hm127-{label}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn stamps(xcode_version: &str, xcode_build: &str, sdk_version: &str) -> CaptureStamps {
        CaptureStamps {
            xcode_version: xcode_version.to_owned(),
            xcode_build: xcode_build.to_owned(),
            sdk_version: sdk_version.to_owned(),
        }
    }

    fn showsdks_driver(stdout: &[u8], exit: i32) -> FakeDriver {
        FakeDriver::new(vec![ScriptStep::new(
            &["xcodebuild", "-showsdks"],
            ToolResponse::plain(exit, stdout.to_vec(), b"stderr".to_vec()),
        )])
    }

    #[test]
    fn sdk_family_strips_the_version_suffix() {
        assert_eq!(sdk_family("macosx"), "macosx");
        assert_eq!(sdk_family("iphoneos26.2"), "iphoneos");
        assert_eq!(sdk_family("appletvsimulator26.4"), "appletvsimulator");
        assert_eq!(
            sdk_family("13.0"),
            "13.0",
            "a digit-first token keeps its shape"
        );
    }

    #[test]
    fn safe_sdk_tokens_refuse_path_escapes_and_separators() {
        for good in ["macosx", "iphoneos26.2", "xros-simulator_1"] {
            assert!(is_safe_sdk_token(good), "{good} is a safe token");
        }
        for bad in [
            "",
            ".",
            "..",
            "../etc/passwd",
            "a/b",
            "a\\b",
            "mac os",
            "mac:os",
        ] {
            assert!(!is_safe_sdk_token(bad), "{bad:?} is unsafe");
        }
    }

    #[test]
    fn tool_drift_is_sorted_and_lists_only_moved_stamps() {
        let same = stamps("Xcode 26.2", "20C75", "26.2");
        assert!(tool_drift(&same, &same).is_empty(), "unchanged → no drift");
        let fresh = stamps("Xcode 26.3", "20D1", "26.3");
        let rows = tool_drift(&same, &fresh);
        let tools: Vec<&str> = rows.iter().map(|row| row.tool.as_str()).collect();
        assert_eq!(
            tools,
            vec!["sdk_version", "xcode_build", "xcode_version"],
            "rows are sorted by stamp name"
        );
        assert_eq!(rows[2].baseline, "Xcode 26.2");
        assert_eq!(rows[2].fresh, "Xcode 26.3");
    }

    #[test]
    fn sdk_drift_merges_added_and_removed_sorted_by_sdk() {
        let baseline = vec![
            String::from("iphoneos17.0"),
            String::from("macosx"),
            String::from("watchos"),
        ];
        let fresh = vec![
            String::from("iphoneos18.0"),
            String::from("macosx"),
            String::from("watchos"),
        ];
        let rows = sdk_drift(&baseline, &fresh);
        let rendered: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.sdk.as_str(), row.change.name()))
            .collect();
        assert_eq!(
            rendered,
            vec![("iphoneos17.0", "removed"), ("iphoneos18.0", "added"),]
        );
    }

    #[test]
    fn version_gates_are_undecided_for_an_unreadable_version_line() {
        let (rows, verdict) = version_gates(&stamps("not a version", "", ""));
        assert!(!rows.is_empty(), "the table rows still render");
        match verdict {
            GateVerdict::Undecided { detail } => {
                assert!(detail.contains("no readable version line"), "{detail}");
            }
            other => panic!("expected Undecided, got {other:?}"),
        }
    }

    #[test]
    fn version_gates_name_the_policy_and_behavior_outside() {
        let (_, verdict) = version_gates(&stamps("Xcode 24.9", "", ""));
        match verdict {
            GateVerdict::Outside { behaviors } => {
                let expected: Vec<&str> = hbr_toolchain::version_gate::VALIDATED_BEHAVIORS
                    .iter()
                    .filter(|gate| (24, 9) < gate.min)
                    .map(|gate| gate.behavior)
                    .collect();
                assert_eq!(behaviors, expected, "below the 26+ floors: {behaviors:?}");
            }
            other => panic!("expected Outside, got {other:?}"),
        }
    }

    #[test]
    fn classify_capabilities_lists_each_unprobed_family_once() {
        let driver = FakeDriver::new(vec![
            ScriptStep::new(
                &["metal", "--version"],
                ToolResponse::plain(1, Vec::new(), b"missing".to_vec()),
            ),
            ScriptStep::new(
                &["pgr", "--version"],
                ToolResponse::plain(1, Vec::new(), b"missing".to_vec()),
            ),
            ScriptStep::new(
                &["security", "-h"],
                ToolResponse::plain(1, Vec::new(), b"missing".to_vec()),
            ),
        ]);
        let tmp = scratch("classify");
        let sdks = vec![
            String::from("macosx"),
            String::from("iphoneos26.2"),
            String::from("iphoneos26.2"),
            String::from("iphonesimulator26.2"),
        ];
        let rows = classify_capabilities(&driver, &tmp, &sdks).expect("classification");
        for feature in [
            "metal-toolchain-component",
            "peregrine-linker",
            "keychain-security-cli",
        ] {
            let row = rows
                .iter()
                .find(|row| row.feature == feature)
                .expect("probe row");
            assert_eq!(row.verdict, CapabilityVerdict::Absent, "{feature}");
        }
        let unprobed: Vec<&str> = rows
            .iter()
            .filter(|row| row.verdict == CapabilityVerdict::Unprobed)
            .map(|row| row.feature.as_str())
            .collect();
        assert_eq!(
            unprobed.len(),
            2,
            "one row per distinct SDK entry: {unprobed:?}"
        );
    }

    #[test]
    fn capture_sdk_inventory_parses_dedups_and_sorts() {
        let driver = showsdks_driver(
            b"macOS SDKs:\n    macOS 26.4 -sdk macosx26.4\n    macOS 26.4 -sdk macosx26.4\n\
              iOS SDKs:\n    iOS 26.4 -sdk iphoneos26.4\n",
            0,
        );
        let sdks = capture_sdk_inventory(&driver, &scratch("inv")).expect("inventory");
        assert_eq!(sdks, vec!["iphoneos26.4", "macosx26.4"]);
    }

    #[test]
    fn probe_scratch_dir_is_created_before_spawning() {
        let dir = scratch("probe-dir").join("nested").join("cwd");
        let driver = showsdks_driver(b"macOS SDKs:\n -sdk macosx\n", 0);
        capture_sdk_inventory(&driver, &dir).expect("the probe dir is created");
        assert!(
            dir.is_dir(),
            "the probe scratch dir exists before the spawn"
        );
    }

    #[test]
    fn capture_sdk_inventory_fails_closed_on_bad_probes() {
        let tmp = scratch("inv-bad");
        for (label, driver) in [
            ("non-zero", showsdks_driver(b"", 65)),
            ("empty", showsdks_driver(b"no sdks here\n", 0)),
            (
                "hostile",
                showsdks_driver(b"macOS SDKs:\n    -sdk ../../etc/passwd\n", 0),
            ),
            ("spawn", FakeDriver::new(Vec::new())),
        ] {
            let error =
                capture_sdk_inventory(&driver, &tmp).expect_err(&format!("{label} probe refuses"));
            match error {
                XtaskError::Canary { check, .. } => assert_eq!(check, "sdk-inventory", "{label}"),
                other => panic!("{label}: expected Canary, got {other:?}"),
            }
        }
    }

    #[test]
    fn baseline_validation_rejects_bad_schema_malformed_json_and_hostile_sdks() {
        let good = format!(
            r#"{{"schema":"{BASELINE_SCHEMA}","stamps":{{"xcode_version":"Xcode 26.1","xcode_build":"20B71","sdk_version":"26.1"}},"sdks":["macosx"]}}"#
        );
        let baseline = Baseline::from_json(&good).expect("a valid baseline parses");
        assert_eq!(baseline.sdks, vec!["macosx"]);
        for (label, text) in [
            ("malformed", "not json"),
            (
                "schema",
                r#"{"schema":"other","stamps":{"xcode_version":"","xcode_build":"","sdk_version":""},"sdks":[]}"#,
            ),
            (
                "hostile",
                r#"{"schema":"hbr-canary-baseline-v1","stamps":{"xcode_version":"","xcode_build":"","sdk_version":""},"sdks":["../etc/passwd"]}"#,
            ),
        ] {
            let error = Baseline::from_json(text).expect_err(label);
            match error {
                XtaskError::Canary { check, .. } => assert_eq!(check, "inputs", "{label}"),
                other => panic!("{label}: expected Canary, got {other:?}"),
            }
        }
    }

    #[test]
    fn load_baseline_maps_a_missing_file_to_repo_file() {
        let path = scratch("missing").join("canary-baseline.json");
        let error = load_baseline(&path).expect_err("missing baseline refuses");
        assert!(
            matches!(error, XtaskError::RepoFile { .. }),
            "expected RepoFile, got {error:?}"
        );
    }

    #[test]
    fn post_reports_the_unwritable_directory_as_a_canary_error() {
        let dir = scratch("post-file");
        let not_a_dir = dir.join("blocker");
        std::fs::write(&not_a_dir, b"x").expect("blocker written");
        let report = minimal_report();
        let error = report
            .post(&not_a_dir)
            .expect_err("a file is not a report dir");
        match error {
            XtaskError::Canary { check, .. } => assert_eq!(check, "post"),
            other => panic!("expected Canary, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn post_refuses_symlinked_targets_and_leaves_the_victim_untouched() {
        let dir = scratch("post-symlink");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"do not overwrite").expect("victim written");
        let out = dir.join("out");
        std::fs::create_dir_all(&out).expect("out dir");
        std::os::unix::fs::symlink(&victim, out.join(super::REPORT_JSON)).expect("symlink created");
        let report = minimal_report();
        let error = report
            .post(&out)
            .expect_err("a symlinked report target refuses");
        match error {
            XtaskError::Canary { check, detail } => {
                assert_eq!(check, "post");
                assert!(detail.contains("symlink"), "{detail}");
            }
            other => panic!("expected Canary, got {other:?}"),
        }
        assert_eq!(
            std::fs::read(&victim).expect("victim readable"),
            b"do not overwrite",
            "the symlink target is never followed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn post_refuses_a_symlinked_output_directory() {
        let dir = scratch("post-dir-symlink");
        let real = dir.join("real");
        std::fs::create_dir_all(&real).expect("real dir");
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).expect("dir symlink");
        let error = minimal_report()
            .post(&link)
            .expect_err("a symlinked output dir refuses");
        match error {
            XtaskError::Canary { check, .. } => assert_eq!(check, "post"),
            other => panic!("expected Canary, got {other:?}"),
        }
        assert!(
            !real.join(super::REPORT_JSON).exists(),
            "nothing was written through the symlink"
        );
    }

    #[cfg(unix)]
    #[test]
    fn post_reports_an_unwritable_directory() {
        use std::os::unix::fs::PermissionsExt as _;
        let out = scratch("post-readonly");
        let perms = std::fs::Permissions::from_mode(0o555);
        std::fs::set_permissions(&out, perms).expect("chmod");
        let result = minimal_report().post(&out);
        let restore = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&out, restore).expect("chmod restore");
        let error = result.expect_err("a read-only directory refuses");
        match error {
            XtaskError::Canary { check, .. } => assert_eq!(check, "post"),
            other => panic!("expected Canary, got {other:?}"),
        }
    }

    #[test]
    fn post_creates_the_output_directory_and_writes_the_trio() {
        let out = scratch("post-ok").join("nested/report");
        let posted = minimal_report().post(&out).expect("post succeeds");
        assert_eq!(posted, out.join(super::REPORT_JSON));
        for name in [super::REPORT_JSON, super::REPORT_MD, super::BASELINE_JSON] {
            assert!(out.join(name).is_file(), "{name} is written");
        }
        assert!(
            !out.join(format!("{}.tmp", super::REPORT_JSON)).exists(),
            "no temp file survives a successful post"
        );
    }

    fn minimal_report() -> super::DriftReport {
        serde_json::from_str(
            r#"{
              "schema": "hbr-canary-report/v1",
              "command": "canary",
              "baseline_stamps": {"xcode_version": "Xcode 26.1", "xcode_build": "20B71", "sdk_version": "26.1"},
              "fresh_stamps": {"xcode_version": "Xcode 26.2", "xcode_build": "20C75", "sdk_version": "26.2"},
              "tool_drift": [],
              "sdk_drift": [],
              "settings": {
                "schema": "hbr-oracle-report/v1", "command": "oracle-diff",
                "tuples_checked": 0, "tuples": [], "keys_compared": 0, "matched": 0,
                "ratcheted": 0, "allowlisted": 0, "regressions": [], "improvements": [],
                "coverage_percent": 100, "parity": true
              },
              "argv": {
                "schema": "hbr-argv-oracle-report/v1", "command": "argv-oracle-diff",
                "tuples_checked": 0, "tus_checked": 0, "tuples": [],
                "oracle_only": [], "ours_only": [], "improvements": [], "conformance": true
              },
              "capabilities": [],
              "version_gates": [],
              "gate_verdict": "Inside",
              "fresh_sdks": [],
              "drift": false
            }"#,
        )
        .expect("the minimal report fixture parses")
    }
}
