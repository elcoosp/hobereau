//! The `docs/CLAIMS.md` parser and validator (HM-65 A1): "Every number
//! in docs/CLAIMS.md has a script path and a ledger row; the docs check
//! fails otherwise."
//!
//! CLAIMS.md is a markdown table — `| claim | value | script | ledger
//! row |` — where `script` is a repo-relative path that must exist and
//! `ledger row` is a claim id that must resolve to a recorded row in
//! `bench/ledger.jsonl`. The validator is called by `cargo xtask
//! docs-check` (so a PR with an unbacked claim fails the docs gate) and
//! by `cargo xtask bench claims` standalone.

use std::path::Path;

use crate::error::{BenchError, BenchResult};

/// The CLAIMS file location, relative to the repository root.
pub const DEFAULT_CLAIMS: &str = "docs/CLAIMS.md";

/// The CLAIMS table header (the exact column order the parser expects).
pub const CLAIMS_HEADER: &str = "| claim | value | script | ledger row |";

/// One parsed CLAIMS row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimRow {
    /// The claim id (also the ledger row's claim key).
    pub claim: String,
    /// The recorded value as printed (`113x`, `268 ms`).
    pub value: String,
    /// The repo-relative script that measures the claim.
    pub script: String,
    /// The ledger row claim id backing the number.
    pub ledger: String,
}

/// The claims-validation report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimsReport {
    /// Number of claim rows validated.
    pub claims: usize,
    /// Number of ledger rows the claims resolved to (may count one row
    /// for several claims).
    pub ledger_rows_matched: usize,
}

/// Parses the CLAIMS markdown table.
///
/// # Errors
///
/// [`BenchError::ClaimUnbacked`] for a row with the wrong column count
/// (the header row itself is validated, A1's contract).
pub fn parse_claims(text: &str) -> BenchResult<Vec<ClaimRow>> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line == CLAIMS_HEADER {
            continue;
        }
        // Separator rows are all dashes/pipes; data rows are pipes
        // around four cells.
        if line.starts_with('|') && !line.chars().all(|c| matches!(c, '|' | '-' | ' ' | ':')) {
            let cells: Vec<&str> = line.split('|').collect();
            // cells[0] and cells[4] are the pipe-delimited empties.
            if cells.len() != 6 {
                return Err(BenchError::ClaimUnbacked {
                    claim: format!("(line: {line})"),
                    detail: format!("expected 4 cells, found {}", cells.len() - 2),
                });
            }
            rows.push(ClaimRow {
                claim: cells[1].trim().to_owned(),
                value: cells[2].trim().to_owned(),
                script: cells[3].trim().to_owned(),
                ledger: cells[4].trim().to_owned(),
            });
        }
    }
    Ok(rows)
}

/// Validates the delivered CLAIMS file against the checkout (A1): every
/// claim cites a script path that exists and a ledger row that was
/// recorded.
///
/// # Errors
///
/// [`BenchError::ClaimUnbacked`] for the first claim whose script is
/// missing or whose ledger row was never recorded.
pub fn validate_claims(root: &Path) -> BenchResult<ClaimsReport> {
    let claims_path = root.join(DEFAULT_CLAIMS);
    let rows = if claims_path.exists() {
        let text =
            std::fs::read_to_string(&claims_path).map_err(|source| BenchError::LedgerInvalid {
                path: claims_path.display().to_string(),
                detail: source.to_string(),
            })?;
        parse_claims(&text)?
    } else {
        // No CLAIMS file = no published numbers = nothing to enforce
        // (the FENCE: "No public performance claims before rows exist").
        Vec::new()
    };
    let ledger_path = root.join(crate::ledger::DEFAULT_LEDGER);
    let ledger_rows = if ledger_path.exists() {
        crate::ledger::read_ledger(&ledger_path)?
    } else {
        Vec::new()
    };
    let mut matched: Vec<&str> = Vec::new();
    for row in &rows {
        let script = root.join(&row.script);
        if !script.exists() {
            return Err(BenchError::ClaimUnbacked {
                claim: row.claim.clone(),
                detail: format!("the script {} does not exist", row.script),
            });
        }
        if row.ledger.is_empty() {
            return Err(BenchError::ClaimUnbacked {
                claim: row.claim.clone(),
                detail: "the ledger-row cell is empty".to_owned(),
            });
        }
        if !ledger_rows.iter().any(|lr| lr.claim == row.ledger) {
            return Err(BenchError::ClaimUnbacked {
                claim: row.claim.clone(),
                detail: format!("no ledger row with claim id {}", row.ledger),
            });
        }
        if !matched.contains(&row.ledger.as_str()) {
            matched.push(&row.ledger);
        }
    }
    Ok(ClaimsReport {
        claims: rows.len(),
        ledger_rows_matched: matched.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::{CLAIMS_HEADER, ClaimRow, parse_claims};
    use crate::BenchError;

    const SAMPLE: &str = "# CLAIMS\n\n| claim | value | script | ledger row |\n\
        |---|---|---|---|\n\
        | pack append | 268 ms | crates/hbr-cas/benches/pack.rs | cas-pack-append |\n";

    #[test]
    fn parser_extracts_rows_and_skips_the_header() {
        let rows = parse_claims(SAMPLE).expect("parses");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            ClaimRow {
                claim: "pack append".to_owned(),
                value: "268 ms".to_owned(),
                script: "crates/hbr-cas/benches/pack.rs".to_owned(),
                ledger: "cas-pack-append".to_owned(),
            }
        );
    }

    #[test]
    fn a_malformed_row_is_an_error() {
        let text = format!("{CLAIMS_HEADER}\n| too | few | cells |\n");
        let error = parse_claims(&text).expect_err("3 cells");
        assert!(
            matches!(error, BenchError::ClaimUnbacked { .. }),
            "{error:?}"
        );
    }
}
