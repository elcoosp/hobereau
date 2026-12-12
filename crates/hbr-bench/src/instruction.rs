//! The deterministic Linux instruction-count gate (HM-65 A2): hot-path
//! instruction counts (callgrind `Ir` totals) compared against a
//! checked-in baseline with a threshold — "The instruction-count gate
//! fails a PR whose hot-path instruction count regresses beyond the
//! threshold on Linux CI."
//!
//! The split is deliberate: the compare engine and the baseline schema
//! live here (T1/T2-testable anywhere), while the callgrind capture —
//! building the `hot-path` binary, spawning `valgrind --tool=callgrind`,
//! parsing the `summary:` line — lives in `xtask` behind the injected
//! runner and rides Linux CI where valgrind is installed. A missing
//! baseline is an honest refusal (`HBR-2705`), never a guessed one.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{BenchError, BenchResult};

/// The baseline schema (additive and versioned, C.5).
pub const BASELINE_SCHEMA: &str = "bench-instructions-v1";

/// The default baseline location, relative to the repository root.
pub const DEFAULT_BASELINE: &str = "bench/baselines/instructions.json";

/// The gated hot paths — the deterministic workloads the `hot-path`
/// binary runs (`crates/hbr-bench/src/bin/hot_path.rs`). Workloads are
/// fixed-input and pure-compute so the `Ir` total is reproducible for a
/// pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HotPath {
    /// `hbr-diag` rendering: 256 diagnostics through `render_human`.
    DiagRender,
    /// `hbr-cas` pack store: 256 blobs appended to a fresh pack and read
    /// back (the HM-63 seam).
    PackPut,
    /// `hbr-pbxproj` parsing: the checked-in corpus `project.pbxproj`
    /// through the `OpenStep` parser (the HM-35 seam).
    PbxprojParse,
}

impl HotPath {
    /// Every gated hot path, in gate order.
    pub const ALL: [HotPath; 3] = [HotPath::DiagRender, HotPath::PackPut, HotPath::PbxprojParse];

    /// The stable hot-path name (`pack-put`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::DiagRender => "diag-render",
            Self::PackPut => "pack-put",
            Self::PbxprojParse => "pbxproj-parse",
        }
    }

    /// Parses the stable hot-path name.
    ///
    /// # Errors
    ///
    /// [`BenchError::BaselineMissing`] for an unknown name (the caller
    /// context is always the baseline).
    pub fn parse(name: &str) -> BenchResult<Self> {
        match name {
            "diag-render" => Ok(Self::DiagRender),
            "pack-put" => Ok(Self::PackPut),
            "pbxproj-parse" => Ok(Self::PbxprojParse),
            other => Err(BenchError::BaselineMissing {
                path: format!("{other} (not a known hot path)"),
            }),
        }
    }
}

/// The checked-in instruction baseline (`bench/baselines/
/// instructions.json`): one `Ir` total per hot path, stamped with the
/// toolchain it was measured on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    /// The baseline schema (`bench-instructions-v1`).
    pub schema: String,
    /// The toolchain the baseline was measured on (`rustc --version`).
    pub toolchain: String,
    /// The regression threshold, in percent over the baseline.
    pub threshold_pct: f64,
    /// The baseline `Ir` total per hot-path name.
    pub entries: BTreeMap<String, u64>,
}

impl Baseline {
    /// A fresh, empty baseline for the given toolchain.
    #[must_use]
    pub fn new(toolchain: &str) -> Self {
        Self {
            schema: BASELINE_SCHEMA.to_owned(),
            toolchain: toolchain.to_owned(),
            threshold_pct: 10.0,
            entries: BTreeMap::new(),
        }
    }

    /// Records one hot path's baseline count.
    pub fn insert(&mut self, path: HotPath, instructions: u64) {
        self.entries.insert(path.name().to_owned(), instructions);
    }

    /// Loads the baseline from disk.
    ///
    /// # Errors
    ///
    /// [`BenchError::BaselineMissing`] when the file is absent,
    /// [`BenchError::LedgerInvalid`] (the schema-family diagnostic) when
    /// it exists but does not parse.
    pub fn load(root: &Path) -> BenchResult<Self> {
        let path = root.join(DEFAULT_BASELINE);
        if !path.exists() {
            return Err(BenchError::BaselineMissing {
                path: DEFAULT_BASELINE.to_owned(),
            });
        }
        let text = std::fs::read_to_string(&path).map_err(|source| BenchError::LedgerInvalid {
            path: path.display().to_string(),
            detail: source.to_string(),
        })?;
        let baseline: Baseline =
            serde_json::from_str(&text).map_err(|detail| BenchError::LedgerInvalid {
                path: path.display().to_string(),
                detail: detail.to_string(),
            })?;
        if baseline.schema != BASELINE_SCHEMA {
            return Err(BenchError::LedgerInvalid {
                path: path.display().to_string(),
                detail: format!(
                    "baseline schema {:?} is not {BASELINE_SCHEMA}",
                    baseline.schema
                ),
            });
        }
        Ok(baseline)
    }

    /// Writes the baseline to disk atomically (`hbr-fs::write_atomic`).
    ///
    /// # Errors
    ///
    /// [`BenchError::LedgerInvalid`] when the write fails.
    ///
    /// # Panics
    ///
    /// Panics only if the baseline cannot serialize — impossible for
    /// the derived serde impl over map/string/number fields.
    pub fn save(&self, root: &Path) -> BenchResult<()> {
        let path = root.join(DEFAULT_BASELINE);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| BenchError::LedgerInvalid {
                path: parent.display().to_string(),
                detail: source.to_string(),
            })?;
        }
        let json = serde_json::to_string_pretty(self).expect("a baseline serializes");
        hbr_fs::write_atomic(&path, json.as_bytes()).map_err(|fs_error| BenchError::LedgerInvalid {
            path: path.display().to_string(),
            detail: fs_error.diagnostic().message().to_owned(),
        })
    }
}

/// One hot path's gate verdict.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Within the threshold (the delta may still be positive).
    WithinThreshold,
    /// Regressed beyond the threshold — the gate fails (A2).
    Regressed,
}

/// One hot path's gate row.
#[derive(Debug, Clone, PartialEq)]
pub struct GateRow {
    /// The hot path.
    pub path: HotPath,
    /// The baseline instruction count.
    pub baseline: u64,
    /// The observed instruction count.
    pub observed: u64,
    /// The signed percentage delta over the baseline.
    pub delta_pct: f64,
    /// The configured threshold percentage.
    pub threshold_pct: f64,
    /// The verdict.
    pub verdict: Verdict,
}

impl GateRow {
    /// The typed regression diagnostic for a regressed row (the CLI
    /// renders it and exits 1).
    #[must_use]
    pub fn error(&self) -> BenchError {
        BenchError::InstructionRegression {
            path: self.path.name().to_owned(),
            baseline: self.baseline,
            observed: self.observed,
            delta_pct: self.delta_pct,
            threshold_pct: self.threshold_pct,
        }
    }
}

/// The full gate report (one row per hot path).
#[derive(Debug, Clone, PartialEq)]
pub struct GateReport {
    /// One row per gated hot path.
    pub rows: Vec<GateRow>,
}

impl GateReport {
    /// `true` when every row is within the threshold — the gate passes.
    #[must_use]
    pub fn pass(&self) -> bool {
        self.rows
            .iter()
            .all(|row| row.verdict == Verdict::WithinThreshold)
    }
}

/// The shared compare: computes the delta and builds the row. Used by
/// [`check_path`] (which turns a regression into the typed error) and
/// [`run_gate`] (which records it).
fn compare_row(baseline: &Baseline, path: HotPath, observed: u64, threshold_pct: f64) -> GateRow {
    let base = baseline.entries.get(path.name()).copied().unwrap_or(0);
    // The delta is computed in integer per-mille first (u64 math, no
    // precision loss for any realistic count), then scaled to a
    // percentage; a saturated per-mille (an absurd delta) still exceeds
    // any threshold, so the verdict never flips on the clamp.
    let delta_permille = if base == 0 {
        0
    } else {
        observed
            .saturating_sub(base)
            .saturating_mul(1_000)
            .saturating_div(base)
    };
    let delta_pct = f64::from(u32::try_from(delta_permille).unwrap_or(u32::MAX)) / 10.0;
    let verdict = if delta_pct > threshold_pct {
        Verdict::Regressed
    } else {
        Verdict::WithinThreshold
    };
    GateRow {
        path,
        baseline: base,
        observed,
        delta_pct,
        threshold_pct,
        verdict,
    }
}

/// Compares one observed instruction count against one baseline count
/// (the A2 compare engine).
///
/// # Errors
///
/// [`BenchError::BaselineMissing`] when the baseline does not cover the
/// path, [`BenchError::InstructionRegression`] when the count regressed
/// beyond `threshold_pct`.
pub fn check_path(
    baseline: &Baseline,
    path: HotPath,
    observed: u64,
    threshold_pct: f64,
) -> BenchResult<GateRow> {
    if !baseline.entries.contains_key(path.name()) {
        return Err(BenchError::BaselineMissing {
            path: path.name().to_owned(),
        });
    }
    let row = compare_row(baseline, path, observed, threshold_pct);
    if row.verdict == Verdict::Regressed {
        return Err(BenchError::InstructionRegression {
            path: path.name().to_owned(),
            baseline: row.baseline,
            observed: row.observed,
            delta_pct: row.delta_pct,
            threshold_pct: row.threshold_pct,
        });
    }
    Ok(row)
}

/// Runs the gate over every hot path, comparing the runner-observed
/// counts against the baseline (A2). The runner is injected: production
/// builds the `hot-path` binary and captures it under callgrind (Linux
/// CI), tests inject synthetic counts. Regressed rows land in the
/// report (the CLI renders each one's [`GateRow::error`] diagnostic and
/// exits 1); only runner failures and missing baselines are errors —
/// the report is the verdict, not the first row.
///
/// # Errors
///
/// The first [`BenchError`] the runner produces, or a missing baseline
/// entry ([`BenchError::BaselineMissing`]).
pub fn run_gate(
    baseline: &Baseline,
    threshold_pct: f64,
    runner: &mut dyn FnMut(&HotPath) -> BenchResult<u64>,
) -> BenchResult<GateReport> {
    let mut rows = Vec::new();
    for path in HotPath::ALL {
        let observed = runner(&path)?;
        rows.push(compare_row(baseline, path, observed, threshold_pct));
    }
    Ok(GateReport { rows })
}

/// Parses the total instruction count out of a callgrind output file
/// (the `summary:` line of the `--callgrind-out-file` format).
///
/// # Errors
///
/// [`BenchError::RunnerUnavailable`] when the summary line is absent
/// (an unreadable or truncated capture is never silently zero).
pub fn parse_callgrind_summary(text: &str) -> BenchResult<u64> {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("summary:") {
            let value = rest.trim().replace(',', "");
            return value
                .parse::<u64>()
                .map_err(|detail| BenchError::RunnerUnavailable {
                    tool: "callgrind".to_owned(),
                    detail: format!("summary line does not parse: {detail}"),
                });
        }
    }
    Err(BenchError::RunnerUnavailable {
        tool: "callgrind".to_owned(),
        detail: "no summary line in the callgrind capture".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Baseline, HotPath, parse_callgrind_summary};
    use crate::BenchError;

    #[test]
    fn baseline_round_trips_through_json() {
        let mut baseline = Baseline::new("rustc 1.99.1");
        baseline.insert(HotPath::PackPut, 12_345);
        let json = serde_json::to_string(&baseline).expect("serializes");
        let back: Baseline = serde_json::from_str(&json).expect("parses");
        assert_eq!(back.entries.get("pack-put"), Some(&12_345));
        assert_eq!(back.schema, "bench-instructions-v1");
    }

    #[test]
    fn hot_path_names_round_trip() {
        for path in HotPath::ALL {
            assert_eq!(HotPath::parse(path.name()).expect("name"), path);
        }
    }

    #[test]
    fn callgrind_summary_with_and_without_commas() {
        assert_eq!(
            parse_callgrind_summary("slot 1\nsummary: 1,234,567\n").expect("parses"),
            1_234_567
        );
        assert_eq!(
            parse_callgrind_summary("summary: 987654\n").expect("parses"),
            987_654
        );
        let error = parse_callgrind_summary("no summary here").expect_err("missing");
        assert!(
            matches!(error, BenchError::RunnerUnavailable { .. }),
            "{error:?}"
        );
    }
}
