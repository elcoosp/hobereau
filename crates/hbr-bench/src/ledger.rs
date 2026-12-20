//! The append-only bench ledger (HM-65): `bench/ledger.jsonl`, one
//! newline-delimited JSON row per recorded measurement (schema
//! `bench-ledger-v1`).
//!
//! Rows are append-only evidence: a claim in `docs/CLAIMS.md` cites a
//! ledger row (HM-65 A1), and hardware rows must carry the full
//! machine/OS/Xcode/toolchain stamp set at append time (HM-65 A3) — a
//! number without a machine identity is never recorded. Like the corpus
//! ledger (HM-33) the file carries no wall-clock: the identity of a row
//! is its claim id, its stamps and its provenance string.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{BenchError, BenchResult, ledger_io};
use crate::stamp::MachineStamp;

/// The ledger row schema (additive and versioned, C.5).
pub const LEDGER_SCHEMA: &str = "bench-ledger-v1";

/// The default ledger location, relative to the repository root.
pub const DEFAULT_LEDGER: &str = "bench/ledger.jsonl";

/// The measured quantity of a ledger row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    /// Wall time in milliseconds (the scenario scripts' `wall_ms`).
    WallMs,
    /// Wall time in nanoseconds (the micro-budget rows: the daemon's
    /// warm/cold no-op hits).
    WallNs,
    /// Deterministic instruction count (callgrind `Ir`, the Linux gate).
    InstructionCount,
    /// A dimensionless speedup ratio (`2.5` = 2.5x).
    SpeedupRatio,
    /// A cache/byte savings percentage (`0..=100`).
    SavingsPct,
    /// A byte count.
    Bytes,
}

impl Metric {
    /// The stable metric key (`wall_ms`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WallMs => "wall_ms",
            Self::WallNs => "wall_ns",
            Self::InstructionCount => "instruction_count",
            Self::SpeedupRatio => "speedup_ratio",
            Self::SavingsPct => "savings_pct",
            Self::Bytes => "bytes",
        }
    }

    /// Parses the stable metric key.
    ///
    /// # Errors
    ///
    /// [`BenchError::LedgerInvalid`] for an unknown key.
    pub fn parse(key: &str) -> BenchResult<Self> {
        match key {
            "wall_ms" => Ok(Self::WallMs),
            "wall_ns" => Ok(Self::WallNs),
            "instruction_count" => Ok(Self::InstructionCount),
            "speedup_ratio" => Ok(Self::SpeedupRatio),
            "savings_pct" => Ok(Self::SavingsPct),
            "bytes" => Ok(Self::Bytes),
            other => Err(BenchError::LedgerInvalid {
                path: DEFAULT_LEDGER.to_owned(),
                detail: format!("unknown metric {other:?}"),
            }),
        }
    }
}

/// One recorded measurement (HM-65 A1/A3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerRow {
    /// The row schema (`bench-ledger-v1`).
    pub schema: String,
    /// The claim id the CLAIMS file cites.
    pub claim: String,
    /// The measured unit (`hello-macos` for scenario runs, the owning
    /// crate name for engine benches).
    pub app: String,
    /// The scenario the row ran (`clean`, `no-op`, ...).
    pub scenario: String,
    /// The measured quantity.
    pub metric: Metric,
    /// The recorded value (the median for hardware rows).
    pub value: f64,
    /// The MAD of the samples (hardware rows; `None` for single-run
    /// deterministic counts).
    pub mad: Option<f64>,
    /// The sample count (hardware rows).
    pub samples: Option<usize>,
    /// `true` when the row came off real hardware (stamps then required).
    pub hardware: bool,
    /// The machine/OS/Xcode/toolchain stamps (required for hardware
    /// rows, HM-65 A3).
    pub stamps: Option<MachineStamp>,
    /// The script that measured the row (repo-relative).
    pub script: String,
    /// The provenance string (`session-51`, `ci:bench-gate`).
    pub source: String,
    /// The commit the row was recorded at (HM-121 A2: a ledger series
    /// is rows of one claim carrying commit ids, in file order).
    /// Optional and additive (C.5): rows recorded before HM-121 carry
    /// no commit and stay byte-identical on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// Validates a row against the ledger contract (schema, finite value,
/// A3 stamps on hardware rows).
///
/// # Errors
///
/// [`BenchError::LedgerInvalid`] for a schema/field violation,
/// [`BenchError::StampMissing`] when a hardware row lacks a stamp.
pub fn validate_row(row: &LedgerRow) -> BenchResult<()> {
    if row.schema != LEDGER_SCHEMA {
        return Err(BenchError::LedgerInvalid {
            path: DEFAULT_LEDGER.to_owned(),
            detail: format!("row schema {:?} is not {LEDGER_SCHEMA}", row.schema),
        });
    }
    for (field, value) in [
        ("claim", row.claim.as_str()),
        ("app", row.app.as_str()),
        ("scenario", row.scenario.as_str()),
        ("script", row.script.as_str()),
        ("source", row.source.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(BenchError::LedgerInvalid {
                path: DEFAULT_LEDGER.to_owned(),
                detail: format!("row field {field} is empty"),
            });
        }
    }
    if !row.value.is_finite() {
        return Err(BenchError::LedgerInvalid {
            path: DEFAULT_LEDGER.to_owned(),
            detail: format!("row value {} is not finite", row.value),
        });
    }
    if row.hardware {
        let Some(stamps) = &row.stamps else {
            return Err(BenchError::StampMissing {
                claim: row.claim.clone(),
                field: "all".to_owned(),
            });
        };
        stamps.check_complete(&row.claim)?;
    }
    Ok(())
}

/// Reads the ledger file (one JSON row per line).
///
/// # Errors
///
/// [`BenchError::LedgerInvalid`] for an unreadable file or a damaged
/// line (the line number rides the detail).
pub fn read_ledger(path: &Path) -> BenchResult<Vec<LedgerRow>> {
    let text = std::fs::read_to_string(path).map_err(|source| ledger_io(path, &source))?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: LedgerRow =
            serde_json::from_str(line).map_err(|detail| BenchError::LedgerInvalid {
                path: path.display().to_string(),
                detail: format!("line {}: {detail}", index + 1),
            })?;
        validate_row(&row)?;
        rows.push(row);
    }
    Ok(rows)
}

/// Appends one validated row to the ledger (create when absent).
///
/// # Errors
///
/// [`BenchError::LedgerInvalid`] when the file cannot be opened or the
/// write fails, [`BenchError::StampMissing`] when a hardware row lacks
/// its stamps (A3).
pub fn append_row(path: &Path, row: &LedgerRow) -> BenchResult<()> {
    use std::io::Write as _;
    validate_row(row)?;
    let line = ledger_row_json(row);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|source| ledger_io(path, &source))?;
    writeln!(file, "{line}").map_err(|source| ledger_io(path, &source))?;
    Ok(())
}

/// The row as one compact JSON line (the ledger and the CLI rendering).
///
/// # Panics
///
/// Panics only if a ledger row cannot serialize — impossible for the
/// derived serde impl over finite values.
#[must_use]
pub fn ledger_row_json(row: &LedgerRow) -> String {
    serde_json::to_string(row).expect("a ledger row serializes")
}

#[cfg(test)]
mod tests {
    use super::{LEDGER_SCHEMA, LedgerRow, Metric, validate_row};
    use crate::BenchError;
    use crate::stamp::MachineStamp;

    /// A valid software-row fixture (no stamps required).
    pub(crate) fn software_row() -> LedgerRow {
        LedgerRow {
            schema: LEDGER_SCHEMA.to_owned(),
            claim: "test-claim".to_owned(),
            app: "hello-macos".to_owned(),
            scenario: "clean".to_owned(),
            metric: Metric::WallMs,
            value: 100.0,
            mad: None,
            samples: None,
            hardware: false,
            stamps: None,
            script: "tools/bench/scenarios/clean.sh".to_owned(),
            source: "test".to_owned(),
            commit: None,
        }
    }

    #[test]
    fn wrong_schema_is_rejected() {
        let mut row = software_row();
        row.schema = "bench-ledger-v0".to_owned();
        let error = validate_row(&row).expect_err("schema");
        assert!(
            matches!(error, BenchError::LedgerInvalid { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn empty_claim_is_rejected() {
        let mut row = software_row();
        row.claim = "  ".to_owned();
        let error = validate_row(&row).expect_err("claim");
        assert!(
            matches!(error, BenchError::LedgerInvalid { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn non_finite_value_is_rejected() {
        let mut row = software_row();
        row.value = f64::NAN;
        let error = validate_row(&row).expect_err("value");
        assert!(
            matches!(error, BenchError::LedgerInvalid { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn hardware_row_with_partial_stamps_names_the_field() {
        let mut row = software_row();
        row.hardware = true;
        row.stamps = Some(MachineStamp {
            machine: "arm64".to_owned(),
            os: "Darwin".to_owned(),
            xcode: String::new(),
            toolchain: "rustc 1.99.1".to_owned(),
        });
        let error: BenchError = validate_row(&row).expect_err("xcode empty");
        let BenchError::StampMissing { claim, field } = error else {
            panic!("{error:?}");
        };
        assert_eq!(claim, "test-claim");
        assert_eq!(field, "xcode");
    }

    #[test]
    fn metric_parse_is_the_as_str_inverse() {
        for key in [
            "wall_ms",
            "instruction_count",
            "speedup_ratio",
            "savings_pct",
            "bytes",
        ] {
            assert_eq!(Metric::parse(key).expect("known key").as_str(), key);
        }
        assert!(Metric::parse("nope").is_err());
    }
}
