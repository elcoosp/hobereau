//! The versioned SLO budget file and its tolerance gate (HM-121 A1):
//! `bench/slo.toml`, schema `bench-slo-v1` — the budgets the pinned
//! runner is held to, evaluated against the recorded ledger rows.
//!
//! Every budget cites the ledger claim that backs it (`HM-65`'s ledger
//! is the evidence store), the metric it measures, the ceiling, the
//! tolerance (the noise control: a recorded value is a CI-blocking
//! exceedance only beyond `budget * (1 + tolerance_pct / 100)`) and the
//! minimum sample count the noise policy requires before a verdict is
//! trusted at all. A row recorded off the pinned runner never
//! satisfies a budget ([`SloVerdict::RunnerMismatch`]), a thin sample
//! set refuses ([`SloVerdict::InsufficientSamples`]) and an unrecorded
//! claim reports [`SloVerdict::Unmeasured`] — none of which block CI by
//! themselves (the milestone's risk row: the runner lane is
//! non-blocking until stable); only [`SloVerdict::Exceeded`] blocks.
//!
//! The same module audits the published speedups (HM-121 A3): every
//! speedup in `README.md` and `docs/` must map to a `speedup_ratio`
//! ledger row recorded on the pinned runner — the CLAIMS table through
//! its ledger cell, prose through a `(ledger: <claim>)` citation on the
//! same line.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{BenchError, BenchResult, ledger_io};
use crate::ledger::{LedgerRow, Metric};

/// The SLO file schema (additive and versioned, C.5).
pub const SLO_SCHEMA: &str = "bench-slo-v1";

/// The default SLO file location, relative to the repository root.
pub const DEFAULT_SLO: &str = "bench/slo.toml";

/// The prose citation convention (`(ledger: <claim>)`) a published
/// speedup token must carry on its line (HM-121 A3).
pub const LEDGER_CITATION_PREFIX: &str = "(ledger:";

/// One SLO budget: the ceiling a recorded claim is held to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SloBudget {
    /// The stable budget id (`noop-warm-daemon-hit`).
    pub id: String,
    /// The ledger claim the budget evaluates.
    pub claim: String,
    /// The measured quantity (the ledger metric key, `wall_ns`).
    pub metric: Metric,
    /// The ceiling: the recorded value must stay at or under
    /// `budget * (1 + tolerance_pct / 100)`.
    pub budget: f64,
    /// The tolerance percentage (the noise control; `10.0` allows a
    /// 10% overshoot before the gate fails).
    pub tolerance_pct: f64,
    /// The minimum sample count the noise policy requires (a row below
    /// it refuses the verdict instead of passing).
    #[serde(default)]
    pub min_samples: usize,
}

/// The versioned SLO file (`bench/slo.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SloFile {
    /// The schema (`bench-slo-v1`).
    pub schema: String,
    /// The pinned runner identity the budgets are enforced on (matched
    /// against the ledger rows' machine stamp).
    pub pinned_runner: String,
    /// The budgets, in file order (the TOML array-of-tables is named
    /// `budget` — `[[budget]]` — the singular the file spells).
    #[serde(default, rename = "budget")]
    pub budgets: Vec<SloBudget>,
}

/// The verdict one budget received against the ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SloVerdict {
    /// The recorded value on the pinned runner is inside the ceiling.
    Pass,
    /// The recorded value exceeds the ceiling — this blocks CI (A1).
    Exceeded,
    /// The claim has no ledger row at all (non-blocking until stable).
    Unmeasured,
    /// Rows exist, but none on the pinned runner (non-blocking).
    RunnerMismatch,
    /// The best pinned-runner row is thinner than the noise policy
    /// requires (non-blocking).
    InsufficientSamples,
}

/// One budget's evaluation outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct SloRow {
    /// The budget id.
    pub id: String,
    /// The claim the budget cites.
    pub claim: String,
    /// The verdict.
    pub verdict: SloVerdict,
    /// The recorded value the verdict was computed from (`None` for
    /// [`SloVerdict::Unmeasured`]).
    pub observed: Option<f64>,
    /// The budget ceiling value.
    pub budget: f64,
    /// The budget's tolerance percentage.
    pub tolerance_pct: f64,
}

impl SloRow {
    /// `true` when this verdict blocks CI (A1: only an exceedance past
    /// the tolerance fails the lane).
    #[must_use]
    pub fn blocks_ci(&self) -> bool {
        self.verdict == SloVerdict::Exceeded
    }

    /// The typed error for a CI-blocking verdict (`None` for the
    /// non-blocking verdicts).
    ///
    /// # Errors
    ///
    /// Returns the [`BenchError::SloExceeded`] diagnostic for an
    /// exceeded budget.
    pub fn error(&self) -> BenchResult<()> {
        match self.verdict {
            SloVerdict::Pass
            | SloVerdict::Unmeasured
            | SloVerdict::RunnerMismatch
            | SloVerdict::InsufficientSamples => Ok(()),
            SloVerdict::Exceeded => {
                let observed = self.observed.unwrap_or_default();
                let delta_pct = if self.budget > 0.0 {
                    (observed - self.budget) / self.budget * 100.0
                } else {
                    f64::INFINITY
                };
                Err(BenchError::SloExceeded {
                    id: self.id.clone(),
                    observed,
                    budget: self.budget,
                    delta_pct,
                    tolerance_pct: self.tolerance_pct,
                })
            }
        }
    }
}

/// The published-speedup audit outcome (HM-121 A3).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpeedupAudit {
    /// CLAIMS speedup rows audited (they map through the ledger cell).
    pub claims_speedups: usize,
    /// Prose speedup tokens audited across `README.md` and `docs/`.
    pub prose_speedups: usize,
    /// The violations found (empty means every published speedup maps
    /// to a pinned-hardware row).
    pub violations: Vec<String>,
}

impl SpeedupAudit {
    /// Folds the violations into the typed [`BenchError::SpeedupUnpinned`]
    /// (the first violation rides the diagnostic; the report carries
    /// the full list).
    ///
    /// # Errors
    ///
    /// [`BenchError::SpeedupUnpinned`] when any violation was recorded.
    pub fn into_error(self) -> BenchResult<Self> {
        if let Some(violation) = self.violations.first() {
            Err(BenchError::SpeedupUnpinned {
                claim: "(speedup audit)".to_owned(),
                detail: violation.clone(),
            })
        } else {
            Ok(self)
        }
    }
}

/// The full SLO report: the budget verdicts and the speedup audit.
#[derive(Debug, Clone, PartialEq)]
pub struct SloReport {
    /// One row per budget, in file order.
    pub rows: Vec<SloRow>,
    /// The published-speedup audit.
    pub speedups: SpeedupAudit,
}

impl SloReport {
    /// `true` when the report blocks CI (A1: any exceeded budget, or
    /// any published-speedup violation).
    #[must_use]
    pub fn blocks_ci(&self) -> bool {
        self.rows.iter().any(SloRow::blocks_ci) || !self.speedups.violations.is_empty()
    }

    /// The human-readable report (the golden-pinned T2 rendering).
    #[must_use]
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "slo report: {} budgets", self.rows.len());
        for row in &self.rows {
            let _ = match row.verdict {
                SloVerdict::Pass => writeln!(
                    out,
                    "pass {} ({}) observed {} <= ceiling {} (+{:.0}% tol)",
                    row.id,
                    row.claim,
                    fmt_value(row.observed),
                    fmt_value(Some(row.budget * (1.0 + row.tolerance_pct / 100.0))),
                    row.tolerance_pct
                ),
                SloVerdict::Exceeded => writeln!(
                    out,
                    "EXCEEDED {} ({}) observed {} > ceiling {} (+{:.0}% tol)",
                    row.id,
                    row.claim,
                    fmt_value(row.observed),
                    fmt_value(Some(row.budget)),
                    row.tolerance_pct
                ),
                SloVerdict::Unmeasured => writeln!(
                    out,
                    "unmeasured {} ({}) non-blocking until the row is recorded",
                    row.id, row.claim
                ),
                SloVerdict::RunnerMismatch => writeln!(
                    out,
                    "runner-mismatch {} ({}) no row on the pinned runner (non-blocking)",
                    row.id, row.claim
                ),
                SloVerdict::InsufficientSamples => writeln!(
                    out,
                    "insufficient-samples {} ({}) the noise policy refuses (non-blocking)",
                    row.id, row.claim
                ),
            };
        }
        let _ = writeln!(
            out,
            "speedup audit: {} CLAIMS speedups, {} prose speedups, {} violations",
            self.speedups.claims_speedups,
            self.speedups.prose_speedups,
            self.speedups.violations.len()
        );
        for violation in &self.speedups.violations {
            let _ = writeln!(out, "VIOLATION {violation}");
        }
        let _ = writeln!(
            out,
            "verdict: {}",
            if self.blocks_ci() { "FAIL" } else { "ok" }
        );
        out
    }
}

/// Renders a value for the report (`None` renders `n/a`).
fn fmt_value(value: Option<f64>) -> String {
    match value {
        Some(value) if value >= 1.0 => format!("{value:.1}"),
        Some(value) => format!("{value:.3}"),
        None => "n/a".to_owned(),
    }
}

/// Parses the SLO file text and validates the `bench-slo-v1` contract:
/// the schema string, a named pinned runner, unique budget ids, a
/// positive finite budget, a tolerance in `0..=100` and a non-empty
/// claim per budget.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] for an unparsable file or any contract
/// violation (the first violation rides the detail).
pub fn parse_slo(text: &str) -> BenchResult<SloFile> {
    let file: SloFile = toml::from_str(text).map_err(|detail| BenchError::SloInvalid {
        path: DEFAULT_SLO.to_owned(),
        detail: detail.to_string(),
    })?;
    validate_slo(&file)?;
    Ok(file)
}

/// Validates a parsed SLO file against the schema contract.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] for the first violation.
pub fn validate_slo(file: &SloFile) -> BenchResult<()> {
    if file.schema != SLO_SCHEMA {
        return Err(BenchError::SloInvalid {
            path: DEFAULT_SLO.to_owned(),
            detail: format!("schema {:?} is not {SLO_SCHEMA}", file.schema),
        });
    }
    if file.pinned_runner.trim().is_empty() {
        return Err(BenchError::SloInvalid {
            path: DEFAULT_SLO.to_owned(),
            detail: "pinned_runner is empty".to_owned(),
        });
    }
    let mut seen = Vec::new();
    for budget in &file.budgets {
        if budget.id.trim().is_empty() || budget.claim.trim().is_empty() {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!("budget {:?} has an empty id or claim", budget.id),
            });
        }
        if seen.contains(&budget.id) {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!("duplicate budget id {:?}", budget.id),
            });
        }
        seen.push(budget.id.clone());
        if !budget.budget.is_finite() || budget.budget <= 0.0 {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!("budget {} is not a positive finite value", budget.id),
            });
        }
        if !(0.0..=100.0).contains(&budget.tolerance_pct) {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!(
                    "budget {} tolerance {} is outside 0..=100",
                    budget.id, budget.tolerance_pct
                ),
            });
        }
        if budget.min_samples == 0 {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!("budget {} min_samples must be at least 1", budget.id),
            });
        }
    }
    Ok(())
}

/// Reads and parses the delivered SLO file.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] when the file is unreadable or malformed.
pub fn read_slo(root: &Path) -> BenchResult<SloFile> {
    let path = root.join(DEFAULT_SLO);
    let text = std::fs::read_to_string(&path).map_err(|source| BenchError::SloInvalid {
        path: path.display().to_string(),
        detail: source.to_string(),
    })?;
    parse_slo(&text)
}

/// Evaluates every budget against the ledger rows (HM-121 A1).
///
/// The verdict takes the LAST ledger row of the claim recorded on the
/// pinned runner (the ledger is append-only: the last row is the
/// current recorded state). A metric disagreement between the budget
/// and the row is a schema violation, not a verdict.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] when a budget's claim resolves only to
/// rows of a different metric.
pub fn evaluate(slo_file: &SloFile, rows: &[LedgerRow]) -> BenchResult<Vec<SloRow>> {
    let mut verdicts = Vec::new();
    for budget in &slo_file.budgets {
        verdicts.push(evaluate_budget(budget, slo_file, rows)?);
    }
    Ok(verdicts)
}

/// Evaluates one budget (the [`evaluate`] per-budget step).
///
/// # Errors
///
/// [`BenchError::SloInvalid`] on a metric disagreement.
pub fn evaluate_budget(
    budget: &SloBudget,
    slo_file: &SloFile,
    rows: &[LedgerRow],
) -> BenchResult<SloRow> {
    let mut verdict = SloRow {
        id: budget.id.clone(),
        claim: budget.claim.clone(),
        verdict: SloVerdict::Unmeasured,
        observed: None,
        budget: budget.budget,
        tolerance_pct: budget.tolerance_pct,
    };
    let mut any_row = false;
    for row in rows.iter().filter(|row| row.claim == budget.claim) {
        any_row = true;
        if row.metric != budget.metric {
            return Err(BenchError::SloInvalid {
                path: DEFAULT_SLO.to_owned(),
                detail: format!(
                    "budget {} measures {} but claim {} recorded {}",
                    budget.id,
                    budget.metric.as_str(),
                    budget.claim,
                    row.metric.as_str()
                ),
            });
        }
        if !row.hardware {
            // A software row is evidence the claim runs, never a
            // pinned-hardware measurement (A3's contract, mirrored
            // here so a software row cannot satisfy a budget).
            continue;
        }
        let Some(stamps) = &row.stamps else {
            continue;
        };
        if stamps.machine != slo_file.pinned_runner {
            continue;
        }
        if row
            .samples
            .is_none_or(|samples| samples < budget.min_samples)
        {
            // The noise policy refuses: a thin sample set cannot
            // separate signal from noise (scope: "Noise controls").
            if verdict.verdict != SloVerdict::Pass && verdict.verdict != SloVerdict::Exceeded {
                verdict.verdict = SloVerdict::InsufficientSamples;
            }
            // The best-effort observed value still rides the report.
            verdict.observed = Some(row.value);
            continue;
        }
        // The last qualifying row wins (the append-only ledger's
        // current state).
        verdict.verdict = if row.value > budget.budget * (1.0 + budget.tolerance_pct / 100.0) {
            SloVerdict::Exceeded
        } else {
            SloVerdict::Pass
        };
        verdict.observed = Some(row.value);
    }
    if !any_row {
        verdict.verdict = SloVerdict::Unmeasured;
    } else if verdict.verdict == SloVerdict::Unmeasured {
        verdict.verdict = SloVerdict::RunnerMismatch;
        verdict.claim.clone_from(&budget.claim);
    }
    Ok(verdict)
}

/// Audits the published speedups against the pinned-hardware ledger
/// rows (HM-121 A3): CLAIMS speedup rows map through their ledger cell,
/// prose speedup tokens (`2.2x`) through a `(ledger: <claim>)`
/// citation on the same line. Every mapping must resolve to a
/// `speedup_ratio` row with `hardware: true` and the pinned runner's
/// machine stamp.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] when the CLAIMS file or a docs file is
/// unreadable.
pub fn speedup_audit(
    root: &Path,
    slo_file: &SloFile,
    rows: &[LedgerRow],
) -> BenchResult<SpeedupAudit> {
    let mut audit = SpeedupAudit::default();
    let claims_path = root.join(crate::claims::DEFAULT_CLAIMS);
    if claims_path.exists() {
        let text = std::fs::read_to_string(&claims_path)
            .map_err(|source| ledger_io(&claims_path, &source))?;
        let claim_rows = crate::claims::parse_claims(&text)?;
        for claim_row in claim_rows {
            if !claim_row.claim.to_ascii_lowercase().contains("speedup") {
                continue;
            }
            audit.claims_speedups += 1;
            audit.check_speedup_row(&claim_row.ledger, &claim_row.claim, slo_file, rows);
        }
    }
    for path in prose_files(root)? {
        let text = std::fs::read_to_string(&path).map_err(|source| ledger_io(&path, &source))?;
        audit.scan_prose(&path, root, &text, slo_file, rows);
    }
    Ok(audit)
}

impl SpeedupAudit {
    /// Checks one CLAIMS-backed speedup mapping.
    fn check_speedup_row(
        &mut self,
        ledger_claim: &str,
        published: &str,
        slo_file: &SloFile,
        rows: &[LedgerRow],
    ) {
        let Some(row) = rows.iter().find(|row| row.claim == ledger_claim) else {
            self.violations.push(format!(
                "CLAIMS speedup {published:?} cites ledger row {ledger_claim:?} which was never recorded"
            ));
            return;
        };
        self.check_row_mapping(row, published, slo_file, ledger_claim);
    }

    /// Checks one row mapping against the pinned-hardware contract.
    fn check_row_mapping(
        &mut self,
        row: &LedgerRow,
        published: &str,
        slo_file: &SloFile,
        ledger_claim: &str,
    ) {
        if row.metric != Metric::SpeedupRatio {
            self.violations.push(format!(
                "published speedup {published:?} maps to row {ledger_claim:?} of metric {} (expected speedup_ratio)",
                row.metric.as_str()
            ));
            return;
        }
        if !row.hardware {
            self.violations.push(format!(
                "published speedup {published:?} maps to row {ledger_claim:?} which was not recorded on hardware"
            ));
            return;
        }
        match &row.stamps {
            Some(stamps) if stamps.machine == slo_file.pinned_runner => {}
            Some(stamps) => self.violations.push(format!(
                "published speedup {published:?} maps to row {ledger_claim:?} recorded on {:?}, not the pinned runner {:?}",
                stamps.machine, slo_file.pinned_runner
            )),
            None => self.violations.push(format!(
                "published speedup {published:?} maps to row {ledger_claim:?} which carries no machine stamps"
            )),
        }
    }

    /// Scans one prose file for uncited speedup tokens.
    fn scan_prose(
        &mut self,
        path: &Path,
        root: &Path,
        text: &str,
        slo_file: &SloFile,
        rows: &[LedgerRow],
    ) {
        let rel = path.strip_prefix(root).map_or_else(
            |_| path.display().to_string(),
            |rel| rel.display().to_string(),
        );
        for (line_no, line) in text.lines().enumerate() {
            for (token, token_end) in speedup_tokens(line) {
                // A token immediately followed by `)` is flag
                // documentation (`(10 = 10x)`, the --speed multiplier),
                // not a performance claim.
                if line[token_end..].starts_with(')') {
                    continue;
                }
                self.prose_speedups += 1;
                let cited = match line.find(LEDGER_CITATION_PREFIX) {
                    Some(start) => {
                        let rest = &line[start + LEDGER_CITATION_PREFIX.len()..];
                        let end = rest.find(')').unwrap_or(rest.len());
                        Some(rest[..end].trim().to_owned())
                    }
                    None => None,
                };
                let Some(claim) = cited else {
                    self.violations.push(format!(
                        "{rel}:{} speedup {token:?} carries no (ledger: <claim>) citation",
                        line_no + 1
                    ));
                    continue;
                };
                let Some(row) = rows.iter().find(|row| row.claim == claim) else {
                    self.violations.push(format!(
                        "{rel}:{} speedup {token:?} cites {claim:?} which was never recorded",
                        line_no + 1
                    ));
                    continue;
                };
                self.check_row_mapping(
                    row,
                    &format!("{rel}:{} {token}", line_no + 1),
                    slo_file,
                    &claim,
                );
            }
        }
    }
}

/// The speedup tokens on one line with their end offsets: maximal word
/// runs shaped `digits[.digits]x` (`113x`, `2.2x`) whose character
/// before the `x` is a digit — version ranges (`0.x`, `6.x`) and
/// letter-leading words (`x86_64`) never match. The offset lets the
/// scanner tell a claim from flag documentation (a token immediately
/// followed by `)` is a parenthetical multiplier, not a claim).
fn speedup_tokens(line: &str) -> Vec<(String, usize)> {
    let mut tokens = Vec::new();
    let mut start = 0;
    for (index, ch) in line.char_indices() {
        if !ch.is_ascii_alphanumeric() && ch != '.' {
            if start < index
                && let Some(token) = word_token(&line[start..index])
            {
                tokens.push((token, index));
            }
            start = index + ch.len_utf8();
        }
    }
    if start < line.len()
        && let Some(token) = word_token(&line[start..])
    {
        tokens.push((token, line.len()));
    }
    tokens
}

/// The word-shaped speedup token (`113x`, `2.2x`) or `None`.
fn word_token(word: &str) -> Option<String> {
    let x_pos = word.rfind(['x', 'X'])?;
    if x_pos + 1 != word.len() || x_pos == 0 {
        return None;
    }
    let head = &word[..x_pos];
    let digit_before_x = head.as_bytes()[x_pos - 1].is_ascii_digit();
    if !digit_before_x
        || !head
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    Some(word.to_owned())
}

/// The prose files the audit scans: `README.md` and every `.md` under
/// `docs/` except `docs/CLAIMS.md` (the CLAIMS table is audited through
/// its ledger cells above; a file-level token scan there would audit
/// every row twice), `docs/adr/` (append-only decision records, C.8 —
/// their "never claimed" narratives are not published claims),
/// `docs/archive/` (the historical v1 documents) and `docs/site/` (the
/// generated mirror — auditing it would double-report its source pages).
fn prose_files(root: &Path) -> BenchResult<Vec<std::path::PathBuf>> {
    const EXCLUDED_DIRS: [&str; 3] = ["adr", "archive", "site"];
    let mut files = Vec::new();
    let readme = root.join("README.md");
    if readme.exists() {
        files.push(readme);
    }
    let docs = root.join("docs");
    let mut stack = vec![docs.clone()];
    if docs.exists() {
        while let Some(dir) = stack.pop() {
            let entries = std::fs::read_dir(&dir).map_err(|source| ledger_io(&dir, &source))?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let excluded = path.file_name().is_some_and(|name| {
                        EXCLUDED_DIRS.contains(&name.to_string_lossy().as_ref())
                    });
                    if !excluded {
                        stack.push(path);
                    }
                } else if path.extension().is_some_and(|ext| ext == "md")
                    && path != claims_path(root)
                {
                    files.push(path);
                }
            }
        }
    }
    Ok(files)
}

/// The CLAIMS file path (the exclusion marker for the prose scan).
fn claims_path(root: &Path) -> std::path::PathBuf {
    root.join(crate::claims::DEFAULT_CLAIMS)
}

/// Evaluates the delivered repository: the SLO file against the ledger,
/// plus the published-speedup audit (HM-121 A1 + A3) — the engine
/// `cargo xtask bench slo` calls.
///
/// # Errors
///
/// [`BenchError::SloInvalid`] for an unreadable or malformed file,
/// [`BenchError::LedgerInvalid`] for a damaged ledger.
pub fn evaluate_file(root: &Path) -> BenchResult<SloReport> {
    let slo_file = read_slo(root)?;
    let ledger_path = root.join(crate::ledger::DEFAULT_LEDGER);
    let rows = if ledger_path.exists() {
        crate::ledger::read_ledger(&ledger_path)?
    } else {
        Vec::new()
    };
    let verdicts = evaluate(&slo_file, &rows)?;
    let speedups = speedup_audit(root, &slo_file, &rows)?;
    Ok(SloReport {
        rows: verdicts,
        speedups,
    })
}

#[cfg(test)]
mod tests {
    use super::{LEDGER_CITATION_PREFIX, SloBudget, SloFile, SloRow, SloVerdict, speedup_tokens};
    use crate::error::BenchError;
    use crate::ledger::{LedgerRow, Metric};
    use crate::stamp::MachineStamp;

    const SAMPLE: &str = "schema = \"bench-slo-v1\"\n\
        pinned_runner = \"arm64 (pinned)\"\n\n\
        [[budget]]\n\
        id = \"noop-warm\"\n\
        claim = \"noop-warm-daemon-hit-wall-ns\"\n\
        metric = \"wall_ns\"\n\
        budget = 1000.0\n\
        tolerance_pct = 50.0\n\
        min_samples = 5\n";

    fn pinned_row(claim: &str, value: f64, samples: usize) -> LedgerRow {
        LedgerRow {
            schema: crate::ledger::LEDGER_SCHEMA.to_owned(),
            claim: claim.to_owned(),
            app: "hello-macos".to_owned(),
            scenario: "no-op".to_owned(),
            metric: Metric::WallNs,
            value,
            mad: None,
            samples: Some(samples),
            hardware: true,
            stamps: Some(MachineStamp {
                machine: "arm64 (pinned)".to_owned(),
                os: "Darwin".to_owned(),
                xcode: "Xcode 16.2".to_owned(),
                toolchain: "rustc 1.99.1".to_owned(),
            }),
            script: "tools/bench/scenarios/no-op.sh".to_owned(),
            source: "test".to_owned(),
            commit: None,
        }
    }

    fn sample_slo() -> SloFile {
        super::parse_slo(SAMPLE).expect("parses")
    }

    #[test]
    fn parse_rejects_a_wrong_schema() {
        let wrong = SAMPLE.replace("bench-slo-v1", "bench-slo-v0");
        let error = super::parse_slo(&wrong).expect_err("schema");
        assert!(matches!(error, BenchError::SloInvalid { .. }), "{error:?}");
    }

    #[test]
    fn parse_rejects_a_duplicate_budget_id() {
        let dup = format!(
            "{SAMPLE}\n[[budget]]\nid = \"noop-warm\"\nclaim = \"x\"\nmetric = \"wall_ns\"\nbudget = 1.0\ntolerance_pct = 1.0\n"
        );
        let error = super::parse_slo(&dup).expect_err("duplicate");
        assert!(matches!(error, BenchError::SloInvalid { .. }), "{error:?}");
    }

    #[test]
    fn parse_rejects_an_out_of_range_tolerance() {
        let bad = SAMPLE.replace("tolerance_pct = 50.0", "tolerance_pct = 150.0");
        let error = super::parse_slo(&bad).expect_err("tolerance");
        assert!(matches!(error, BenchError::SloInvalid { .. }), "{error:?}");
    }

    #[test]
    fn evaluate_passes_within_the_tolerance_and_exceeds_beyond_it() {
        let slo_file = sample_slo();
        let inside = super::evaluate(
            &slo_file,
            &[pinned_row("noop-warm-daemon-hit-wall-ns", 1_400.0, 5)],
        )
        .expect("evaluates");
        assert_eq!(inside[0].verdict, SloVerdict::Pass);
        assert_eq!(inside[0].observed, Some(1_400.0));
        let beyond = super::evaluate(
            &slo_file,
            &[pinned_row("noop-warm-daemon-hit-wall-ns", 2_000.0, 5)],
        )
        .expect("evaluates");
        assert_eq!(beyond[0].verdict, SloVerdict::Exceeded);
        assert!(beyond[0].blocks_ci());
        let error = beyond[0].error().expect_err("exceeded");
        assert!(matches!(error, BenchError::SloExceeded { .. }), "{error:?}");
    }

    #[test]
    fn evaluate_refuses_thin_samples_and_foreign_runners() {
        let slo_file = sample_slo();
        let thin = super::evaluate(
            &slo_file,
            &[pinned_row("noop-warm-daemon-hit-wall-ns", 900.0, 2)],
        )
        .expect("evaluates");
        assert_eq!(thin[0].verdict, SloVerdict::InsufficientSamples);
        assert!(!thin[0].blocks_ci());
        let mut foreign = pinned_row("noop-warm-daemon-hit-wall-ns", 900.0, 5);
        if let Some(stamps) = foreign.stamps.as_mut() {
            stamps.machine = "x86_64".to_owned();
        }
        let mismatched = super::evaluate(&slo_file, &[foreign]).expect("evaluates");
        assert_eq!(mismatched[0].verdict, SloVerdict::RunnerMismatch);
    }

    #[test]
    fn evaluate_reports_unmeasured_when_no_row_exists() {
        let slo_file = sample_slo();
        let verdicts = super::evaluate(&slo_file, &[]).expect("evaluates");
        assert_eq!(verdicts[0].verdict, SloVerdict::Unmeasured);
        assert!(verdicts[0].observed.is_none());
    }

    #[test]
    fn a_software_row_never_satisfies_a_budget() {
        let slo_file = sample_slo();
        let mut row = pinned_row("noop-warm-daemon-hit-wall-ns", 900.0, 5);
        row.hardware = false;
        row.stamps = None;
        let verdicts = super::evaluate(&slo_file, &[row]).expect("evaluates");
        assert_eq!(verdicts[0].verdict, SloVerdict::RunnerMismatch);
    }

    #[test]
    fn a_metric_disagreement_is_a_schema_violation() {
        let slo_file = sample_slo();
        let mut row = pinned_row("noop-warm-daemon-hit-wall-ns", 900.0, 5);
        row.metric = Metric::WallMs;
        let error = super::evaluate(&slo_file, &[row]).expect_err("metric");
        assert!(matches!(error, BenchError::SloInvalid { .. }), "{error:?}");
    }

    #[test]
    fn speedup_tokens_match_numbers_and_ratios_only() {
        assert_eq!(
            speedup_tokens("pack append is 113x faster"),
            [("113x".to_owned(), 19)]
        );
        assert_eq!(
            speedup_tokens("reads 2.2x the speed"),
            [("2.2x".to_owned(), 10)]
        );
        // Version ranges and hex literals never match.
        assert_eq!(
            speedup_tokens("Swift toolchain 6.x and 0.x SDKs, arch x86_64, 0x10 hex"),
            [] as [(std::string::String, usize); 0]
        );
        // A token inside a parenthetical is flag documentation, not a
        // claim: the scanner keeps it but the caller skips `)`-followers.
        assert_eq!(
            speedup_tokens("the multiplier (10 = 10x)"),
            [("10x".to_owned(), 24)]
        );
        assert_eq!(
            speedup_tokens("no tokens here"),
            [] as [(std::string::String, usize); 0]
        );
    }

    #[test]
    fn the_citation_prefix_is_the_documented_convention() {
        assert_eq!(LEDGER_CITATION_PREFIX, "(ledger:");
        let row = SloRow {
            id: "x".to_owned(),
            claim: "c".to_owned(),
            verdict: SloVerdict::Pass,
            observed: Some(1.0),
            budget: 2.0,
            tolerance_pct: 10.0,
        };
        assert!(!row.blocks_ci());
    }

    #[test]
    fn slo_budget_parses_deterministically() {
        // The SLO file is a write-once artifact: the parser is the only
        // producer, so the contract is parse determinism (the workspace
        // toml crate is parse-only, C.3 — the file is never re-serialized).
        let first = sample_slo();
        let second = sample_slo();
        assert_eq!(first, second);
        assert_eq!(first.budgets.len(), 1);
        assert_eq!(first.budgets[0].metric, Metric::WallNs);
        let _ = SloBudget {
            id: "x".to_owned(),
            claim: "c".to_owned(),
            metric: Metric::Bytes,
            budget: 1.0,
            tolerance_pct: 0.0,
            min_samples: 1,
        };
    }
}
