//! The HM-119 mutants-ratchet check (`cargo xtask mutants-check`): the
//! A3 ratchet (milestones/HM-119.md) — "Mutation score for hbr-fs,
//! hbr-cas and hbr-graph meets the ratchet file and cannot decrease" —
//! enforced on the repository side: the ratchet file's per-crate score
//! histories must be non-decreasing, the floors must equal the last
//! history entry per crate, and the CI lanes must name exactly the
//! scope crates (the weekly `mutants.yml` measures, the nightly
//! `chaos.yml` executes the ten thousand schedules and logs the seeds).

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::error::{XtaskError, XtaskResult, io_repo};

/// The ratchet path (repo-relative).
pub const RATCHET: &str = "tools/mutants/ratchet.toml";
/// The weekly mutation-score lane.
pub const MUTANTS_WORKFLOW: &str = ".github/workflows/mutants.yml";
/// The nightly chaos lane (A4).
pub const CHAOS_WORKFLOW: &str = ".github/workflows/chaos.yml";
/// The ratchet schema.
pub const SCHEMA: &str = "mutants-ratchet-v1";
/// The scope crates (A3 names exactly these three).
pub const SCOPE_CRATES: [&str; 3] = ["hbr-fs", "hbr-cas", "hbr-graph"];
/// The A4 schedule count the nightly must execute.
pub const NIGHTLY_SCHEDULES: usize = 10_000;

/// The ratchet file (`tools/mutants/ratchet.toml`).
#[derive(Deserialize)]
struct RatchetFile {
    schema: String,
    floors: BTreeMap<String, u64>,
    history: Vec<HistoryEntry>,
}

/// One measured-score entry (append-only; per-crate sequences are
/// non-decreasing).
#[derive(Deserialize)]
struct HistoryEntry {
    #[serde(rename = "crate")]
    crate_name: String,
    score: u64,
    #[serde(default)]
    note: String,
}

/// The check's outcome.
#[derive(Debug)]
pub struct MutantsReport {
    /// The current floors, crate to score.
    pub floors: BTreeMap<String, u64>,
    /// The history entries validated.
    pub history_entries: usize,
    /// The history entries carrying a human note (the ratchet's rationale
    /// column; rendered so the recorded rationale surfaces in the check
    /// output instead of rotting unread in the TOML).
    pub noted_entries: usize,
    /// The workflows the parity check verified.
    pub workflows: Vec<&'static str>,
}

/// The ratchet check: schema, scope, non-decreasing histories, floors
/// equal to the last history entry, scores in range, and the two CI
/// lanes naming the scope crates and the A4 schedule contract.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the ratchet or a workflow violates the
/// contract (the detail names the violation).
pub fn check(root: &Path) -> XtaskResult<MutantsReport> {
    let ratchet_path = root.join(RATCHET);
    let text = std::fs::read_to_string(&ratchet_path).map_err(|e| io_repo(&ratchet_path, e))?;
    let ratchet: RatchetFile = toml::from_str(&text).map_err(|e| XtaskError::Fuzz {
        check: String::from("mutants-ratchet"),
        detail: format!("{RATCHET} is not valid {SCHEMA} TOML: {e}"),
    })?;
    if ratchet.schema != SCHEMA {
        return Err(XtaskError::Fuzz {
            check: String::from("mutants-ratchet"),
            detail: format!(
                "{RATCHET} declares schema {:?}, expected {SCHEMA}",
                ratchet.schema
            ),
        });
    }
    let scope: std::collections::BTreeSet<&str> = SCOPE_CRATES.iter().copied().collect();
    if ratchet.floors.len() != SCOPE_CRATES.len()
        || !ratchet
            .floors
            .keys()
            .all(|crate_name| scope.contains(crate_name.as_str()))
    {
        return Err(XtaskError::Fuzz {
            check: String::from("mutants-ratchet"),
            detail: format!(
                "{RATCHET} floors must name exactly the scope crates {SCOPE_CRATES:?}, got {:?}",
                ratchet.floors.keys().collect::<Vec<_>>()
            ),
        });
    }
    // The per-crate histories: non-empty, in range, non-decreasing.
    let mut last_per_crate: BTreeMap<String, u64> = BTreeMap::new();
    for (index, entry) in ratchet.history.iter().enumerate() {
        if !scope.contains(entry.crate_name.as_str()) {
            return Err(XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!(
                    "{RATCHET} history entry {index} names {}, outside the scope crates",
                    entry.crate_name
                ),
            });
        }
        if entry.score > 100 {
            return Err(XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!(
                    "{RATCHET} history entry {index} for {} scores {}, above 100",
                    entry.crate_name, entry.score
                ),
            });
        }
        if let Some(last) = last_per_crate.get(&entry.crate_name)
            && entry.score < *last
        {
            return Err(XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!(
                    "{RATCHET} history for {} decreases: {last} -> {} (A3: the ratchet cannot decrease)",
                    entry.crate_name, entry.score
                ),
            });
        }
        last_per_crate.insert(entry.crate_name.clone(), entry.score);
    }
    for crate_name in SCOPE_CRATES {
        let last = last_per_crate
            .get(crate_name)
            .ok_or_else(|| XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!("{RATCHET} history has no entry for {crate_name}"),
            })?;
        let floor = ratchet
            .floors
            .get(crate_name)
            .ok_or_else(|| XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!("{RATCHET} floors have no entry for {crate_name}"),
            })?;
        if floor != last {
            return Err(XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!(
                    "{RATCHET} floor for {crate_name} is {floor} but the last history entry is {last}"
                ),
            });
        }
    }
    // Workflow parity: the weekly lane measures the scope crates against
    // the ratchet; the nightly lane executes the A4 schedules and logs
    // the seeds.
    let mutants = std::fs::read_to_string(root.join(MUTANTS_WORKFLOW))
        .map_err(|e| io_repo(&root.join(MUTANTS_WORKFLOW), e))?;
    if !mutants.contains("cargo-mutants") || !mutants.contains(RATCHET) {
        return Err(XtaskError::Fuzz {
            check: String::from("mutants-ratchet"),
            detail: format!("{MUTANTS_WORKFLOW} must run cargo-mutants against {RATCHET}"),
        });
    }
    for crate_name in SCOPE_CRATES {
        if !mutants.contains(crate_name) {
            return Err(XtaskError::Fuzz {
                check: String::from("mutants-ratchet"),
                detail: format!("{MUTANTS_WORKFLOW} does not measure {crate_name}"),
            });
        }
    }
    let chaos = std::fs::read_to_string(root.join(CHAOS_WORKFLOW))
        .map_err(|e| io_repo(&root.join(CHAOS_WORKFLOW), e))?;
    let schedules_marker = format!("schedules {NIGHTLY_SCHEDULES}");
    if !chaos.contains(&schedules_marker) {
        return Err(XtaskError::Fuzz {
            check: String::from("mutants-ratchet"),
            detail: format!(
                "{CHAOS_WORKFLOW} must execute at least {NIGHTLY_SCHEDULES} schedules ({schedules_marker:?} missing)"
            ),
        });
    }
    if !chaos.contains("upload-artifact") || !chaos.contains("seeds.ndjson") {
        return Err(XtaskError::Fuzz {
            check: String::from("mutants-ratchet"),
            detail: format!(
                "{CHAOS_WORKFLOW} must upload the seeds.ndjson log (A4: log their seeds)"
            ),
        });
    }
    Ok(MutantsReport {
        floors: ratchet.floors,
        history_entries: ratchet.history.len(),
        noted_entries: ratchet
            .history
            .iter()
            .filter(|entry| !entry.note.is_empty())
            .count(),
        workflows: vec!["mutants.yml", "chaos.yml"],
    })
}
