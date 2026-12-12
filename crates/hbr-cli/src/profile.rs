//! The `hobereau profile` command (HM-64, A.11 v0.3 surface, additive):
//! a recorded journal becomes the `profile-report-v1` document — the
//! critical path, the cache savings and the what-if replay from
//! `hbr-events`' profile layer — plus the self-contained `--html` report
//! and the `profile-diff-v1` comparison (`--diff A`).
//!
//! The command dispatches before the pipeline stage (like `cas`): it
//! answers any journal path, in a directory that carries no manifest.

use hbr_events::{ProfileReport, diff_profile};
use serde_json::{Value, json};

use crate::error::{CliError, CliResult};

/// Reads the journal at `path`, profiles it, and returns the report
/// document (`profile-report-v1`). `jobs` overrides the what-if job
/// count (the default is 1 — the pin's serial replay); `html` writes
/// the self-contained HTML report to the given path.
///
/// # Errors
///
/// [`CliError::ProfileJournalInvalid`] (`HBR-0911`) when the journal
/// cannot be read or cannot yield a coherent profile.
pub fn profile_report(path: &str, jobs: usize, html: Option<&str>) -> CliResult<Value> {
    let journal = std::path::PathBuf::from(path);
    let entries = hbr_events::JournalReader::read_all(&journal).map_err(|error| {
        CliError::ProfileJournalInvalid {
            path: path.to_owned(),
            detail: error.to_string(),
        }
    })?;
    let report =
        ProfileReport::from_entries(&entries).map_err(|error| CliError::ProfileJournalInvalid {
            path: path.to_owned(),
            detail: error.to_string(),
        })?;
    if let Some(html_path) = html {
        let document = report.export_html();
        std::fs::write(html_path, document).map_err(|error| CliError::ProfileJournalInvalid {
            path: html_path.to_owned(),
            detail: format!("the HTML report cannot be written: {error}"),
        })?;
    }
    let what_if = report.what_if(jobs);
    Ok(json!({
        "schema": "profile-report-v1",
        "build_id": report.build_id,
        "builds": report.builds,
        "actions": report.actions,
        "ran": report.ran,
        "hits": report.hits,
        "run_ms": report.run_ms,
        "cache_savings_ms": report.cache_savings_ms,
        "critical_path": {
            "total_ms": report.critical_path.total_ms,
            "actions": report.critical_path.actions,
        },
        "what_if": {
            "jobs": what_if.jobs,
            "projected_ms": what_if.projected_ms,
        },
        "hit_rate_by_domain": report.hit_rate_by_domain,
        "slowest": report.slowest,
        "html_written": html.is_some(),
    }))
}

/// Profiles two journals and returns the diff document
/// (`profile-diff-v1`, the scope's "profile diff A B"): `path` is B
/// (after), `before` is A.
///
/// # Errors
///
/// [`CliError::ProfileJournalInvalid`] for either journal.
pub fn profile_diff(path: &str, before: &str, jobs: usize) -> CliResult<Value> {
    let read = |journal: &str| -> CliResult<ProfileReport> {
        let entries = hbr_events::JournalReader::read_all(&std::path::PathBuf::from(journal))
            .map_err(|error| CliError::ProfileJournalInvalid {
                path: journal.to_owned(),
                detail: error.to_string(),
            })?;
        ProfileReport::from_entries(&entries).map_err(|error| CliError::ProfileJournalInvalid {
            path: journal.to_owned(),
            detail: error.to_string(),
        })
    };
    let after_report = read(path)?;
    let before_report = read(before)?;
    let _ = jobs; // the what-if projection is the serial default in the diff
    let diff = diff_profile(&before_report, &after_report);
    Ok(json!({
        "schema": "profile-diff-v1",
        "before": before_report.build_id,
        "after": after_report.build_id,
        "critical_path_total_ms": diff.critical_path_total_ms,
        "cache_savings_ms": diff.cache_savings_ms,
        "run_ms": diff.run_ms,
        "hits": diff.hits,
    }))
}

/// The env-carried form the pre-pipeline dispatch calls (the command
/// needs no repo pipeline — the journal path comes from argv).
///
/// # Errors
///
/// [`CliError::ProfileJournalInvalid`] for either journal (read or
/// analysis failure).
pub fn profile_command(
    path: &str,
    jobs: usize,
    html: Option<&str>,
    diff: Option<&str>,
) -> CliResult<Value> {
    if let Some(before) = diff {
        return profile_diff(path, before, jobs);
    }
    profile_report(path, jobs, html)
}
