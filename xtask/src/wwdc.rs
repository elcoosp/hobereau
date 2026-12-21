//! The annual platform-adoption playbook harness (HM-128): the machine
//! half of `docs/playbooks/annual-cycle.md`. The playbook's
//! `cycle-files` block lists every data file that changes per cycle —
//! the preflight rule dates, the xcodebuild compatibility surface, the
//! corpus tool-version expectations and the code-held version-gating
//! table — and this module turns that inventory into a gate: every
//! listed file carries an `sdk-stamp: M.m` marker recording the Xcode
//! its content was last validated against, and [`check`] fails when a
//! listed file is missing, unstamped or stamped lower than the SDK
//! version in use (probed through the real [`ToolDriver`] seam — the
//! same `xcodebuild` driver seam the canary lane rides, scripted fake
//! on Linux, the real tool on a macOS host).
//!
//! The lane is a gate, unlike the report-only canary: executing the
//! playbook ships one PR raising every stale file, and the check stays
//! red until the stamps match the SDK in use (HM-128 A2). The corpus
//! leg validates the pinned manifest (`corpus::load_manifest`) — the
//! T2-provable half of the playbook's "corpus green" contract; the R0
//! run itself stays macOS-nightly-only (HM-33 A1).
//!
//! # Example
//!
//! ```no_run
//! use hbr_exec::RealDriver;
//! use xtask::wwdc;
//!
//! let root = std::path::Path::new(".");
//! let plan = wwdc::run(root, &RealDriver::new(),
//!     &std::path::Path::new("build/wwdc-probe"))?;
//! print!("{}", plan.render_report_table());
//! wwdc::check(&plan)?;
//! # Ok::<(), xtask::error::XtaskError>(())
//! ```

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_exec::{ToolDriver, ToolRequest};
use hbr_toolchain::version_gate::parse_xcode_version;

use crate::corpus;
use crate::error::{XtaskError, XtaskResult};

/// The playbook document the inventory is parsed from (repo-relative).
pub const PLAYBOOK_PATH: &str = "docs/playbooks/annual-cycle.md";

/// The fenced code block inside the playbook that carries the inventory
/// (`cycle-files` ... fence).
pub const INVENTORY_FENCE: &str = "cycle-files";

/// The stamp marker searched inside every inventoried file; the value is
/// the Xcode `(major, minor)` the file's content was last validated
/// against.
pub const STAMP_MARKER: &str = "sdk-stamp:";

/// The report schema stamp (`hbr-wwdc-cycle-report-v1`): additive and
/// versioned per the append-only JSON-schema contract.
pub const REPORT_SCHEMA: &str = "hbr-wwdc-cycle-report-v1";

/// One inventoried data file: its repo-relative path and what changes
/// inside it per cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleFile {
    /// The repo-relative path (never absolute, never climbing `..`).
    pub path: PathBuf,
    /// What the cycle updates inside the file (the playbook's role text).
    pub role: String,
}

/// The stamp verdict for one inventoried file, relative to the SDK
/// version in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StampVerdict {
    /// The stamp matches the SDK version in use: the file is adopted.
    Fresh,
    /// The file is stamped lower than the SDK version in use: the cycle
    /// owes it an update. `stamped` records the file's stamp.
    Stale {
        /// The `(major, minor)` the file is stamped at.
        stamped: (u16, u16),
    },
    /// The file carries no parsable `sdk-stamp` marker: the harness
    /// refuses to trust content whose validation provenance is missing.
    Unstamped,
}

/// One inventoried file's cycle row: the file, the stamp it carries (if
/// any) and the verdict against the SDK version in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleRow {
    /// The inventoried file.
    pub file: CycleFile,
    /// The stamp the file carries (`None` when unstamped).
    pub stamped: Option<(u16, u16)>,
    /// The verdict against the SDK version in use.
    pub verdict: StampVerdict,
}

/// The annual-cycle plan: the SDK version in use, one row per inventoried
/// file and the corpus-manifest verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CyclePlan {
    /// The `(major, minor)` the SDK in use parses to.
    pub sdk_in_use: (u16, u16),
    /// The raw first line the version probe printed (for the report).
    pub sdk_in_use_raw: String,
    /// One row per inventoried file, in playbook order.
    pub rows: Vec<CycleRow>,
    /// The corpus-manifest verdict (the T2 half of "corpus green").
    pub corpus_green: bool,
    /// The corpus validation detail when [`CyclePlan::corpus_green`] is
    /// `false` (the parse/validation error text), empty otherwise.
    pub corpus_detail: String,
}

impl CyclePlan {
    /// `true` when every inventoried file is fresh and the corpus
    /// manifest validates: the cycle is fully adopted.
    #[must_use]
    pub fn is_green(&self) -> bool {
        self.corpus_green
            && self
                .rows
                .iter()
                .all(|row| row.verdict == StampVerdict::Fresh)
    }

    /// The rows the cycle's one PR must update (stale and unstamped), in
    /// playbook order.
    #[must_use]
    pub fn pr_rows(&self) -> Vec<&CycleRow> {
        self.rows
            .iter()
            .filter(|row| row.verdict != StampVerdict::Fresh)
            .collect()
    }

    /// The human-readable cycle report: the SDK in use, one line per
    /// inventoried file, the corpus verdict and the one-PR summary.
    #[must_use]
    pub fn render_report_table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "annual platform-adoption cycle report");
        let _ = writeln!(out, "====================================");
        let _ = writeln!(
            out,
            "  SDK in use: {} ({}; parsed {}.{})",
            self.sdk_in_use_raw,
            wwdc_probe_label(),
            self.sdk_in_use.0,
            self.sdk_in_use.1
        );
        for row in &self.rows {
            let verdict = match &row.verdict {
                StampVerdict::Fresh => String::from("fresh"),
                StampVerdict::Stale { stamped } => {
                    format!("stale (stamped {}.{})", stamped.0, stamped.1)
                }
                StampVerdict::Unstamped => String::from("unstamped"),
            };
            let _ = writeln!(
                out,
                "  {:<10} {} — {}",
                verdict,
                row.file.path.display(),
                row.file.role
            );
        }
        let corpus = if self.corpus_green {
            String::from("green (the pinned manifest validates)")
        } else {
            format!("not green ({})", self.corpus_detail)
        };
        let _ = writeln!(out, "  corpus: {corpus}");
        let updates = self.pr_rows();
        if updates.is_empty() {
            let _ = writeln!(
                out,
                "  one PR: none required — every inventoried file is adopted"
            );
        } else {
            let _ = writeln!(
                out,
                "  one PR: {} file(s) to update — {}",
                updates.len(),
                updates
                    .iter()
                    .map(|row| row.file.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        out
    }

    /// The JSON report (`hbr-wwdc-cycle-report-v1`): the same verdict the
    /// human table renders, machine-readable for the cycle's PR tooling.
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": REPORT_SCHEMA,
            "sdk_in_use": format!("{}.{}", self.sdk_in_use.0, self.sdk_in_use.1),
            "sdk_in_use_raw": self.sdk_in_use_raw.trim(),
            "rows": self.rows.iter().map(|row| serde_json::json!({
                "path": row.file.path.display().to_string(),
                "role": row.file.role,
                "stamped": row.stamped
                    .map(|(major, minor)| format!("{major}.{minor}")),
                "verdict": match row.verdict {
                    StampVerdict::Fresh => "fresh",
                    StampVerdict::Stale { .. } => "stale",
                    StampVerdict::Unstamped => "unstamped",
                },
            })).collect::<Vec<_>>(),
            "corpus_green": self.corpus_green,
            "corpus_detail": self.corpus_detail,
        })
    }
}

/// The label the report renders for the version probe (the same
/// `xcodebuild -version` shape the canary's stamps record).
fn wwdc_probe_label() -> &'static str {
    "`xcodebuild -version` through the driver seam"
}

/// Parses the playbook's `cycle-files` fence block: one `path | role` row per
/// line. The block must exist, carry at least one row and name
/// repo-relative paths that never climb `..`; duplicate paths fail (the
/// inventory names each per-cycle file once).
///
/// # Errors
///
/// [`XtaskError::Wwdc`] (`inventory`) when the fence is missing, a row
/// has no `|` separator, a path is absolute, climbs `..`, is duplicated,
/// or the block carries no rows.
pub fn parse_inventory(playbook: &str) -> XtaskResult<Vec<CycleFile>> {
    let fence_open = format!("```{INVENTORY_FENCE}");
    let mut inside = false;
    let mut files: Vec<CycleFile> = Vec::new();
    for line in playbook.lines() {
        let trimmed = line.trim();
        if !inside {
            if trimmed == fence_open {
                inside = true;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            break;
        }
        if trimmed.is_empty() {
            continue;
        }
        let Some((path, role)) = trimmed.split_once('|') else {
            return Err(inventory_error(format!(
                "an inventory row carries no '|' separator: {trimmed}"
            )));
        };
        let path = path.trim();
        let role = role.trim();
        if path.is_empty() || role.is_empty() {
            return Err(inventory_error(format!(
                "an inventory row has an empty path or role: {trimmed}"
            )));
        }
        let path_buf = PathBuf::from(path);
        if path_buf.is_absolute() || path.contains("..") {
            return Err(inventory_error(format!(
                "an inventory path must be repo-relative: {path}"
            )));
        }
        if files.iter().any(|file| file.path == path_buf) {
            return Err(inventory_error(format!(
                "the inventory lists {path} twice; each per-cycle file is named once"
            )));
        }
        files.push(CycleFile {
            path: path_buf,
            role: role.to_owned(),
        });
    }
    if !inside {
        return Err(inventory_error(format!(
            "the playbook carries no ```{INVENTORY_FENCE} block"
        )));
    }
    if files.is_empty() {
        return Err(inventory_error(String::from(
            "the cycle-files block lists no files",
        )));
    }
    Ok(files)
}

/// Extracts the `sdk-stamp: M.m` marker from a file's text: the first
/// line carrying the marker, parsed with the same version parser the
/// canary stamps use (`hbr-toolchain`'s `parse_xcode_version`). `None`
/// when no line carries a parsable marker — a present-but-unparsable
/// stamp is unstamped (the harness never guesses).
#[must_use]
pub fn extract_stamp(text: &str) -> Option<(u16, u16)> {
    for line in text.lines() {
        if let Some(index) = line.find(STAMP_MARKER) {
            return parse_xcode_version(&line[index + STAMP_MARKER.len()..]);
        }
    }
    None
}

/// Probes the SDK version in use: one `xcodebuild -version` through the
/// driver seam (the real tool on a macOS host, the scripted fake in
/// tests), parsed with `hbr-toolchain`'s `parse_xcode_version`.
///
/// # Errors
///
/// [`XtaskError::Wwdc`] (`sdk-in-use`) when the probe cannot run, exits
/// non-zero, or prints no parsable `Xcode M.m` first line — the lane
/// never guesses a version it cannot read (the `HBR-0318` convention).
pub fn sdk_in_use(driver: &dyn ToolDriver, tmp_dir: &Path) -> XtaskResult<(u16, u16)> {
    probe_sdk_version(driver, tmp_dir).map(|(version, _)| version)
}

/// The probe with its raw first output line (the report renders the raw
/// line the tool printed, not just the parsed tuple).
///
/// # Errors
///
/// [`XtaskError::Wwdc`] (`sdk-in-use`) under the same conditions as
/// [`sdk_in_use`].
fn probe_sdk_version(driver: &dyn ToolDriver, tmp_dir: &Path) -> XtaskResult<((u16, u16), String)> {
    let request = ToolRequest::new(&["xcodebuild", "-version"], tmp_dir, "wwdc-xcode-version");
    let response = driver.run(&request).map_err(|diagnostic| {
        probe_error(format!(
            "xcodebuild -version could not be run: {}",
            diagnostic.message()
        ))
    })?;
    if response.exit != 0 {
        return Err(probe_error(format!(
            "xcodebuild -version exited {} (stderr: {})",
            response.exit,
            String::from_utf8_lossy(&response.stderr).trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    let raw = stdout.lines().next().unwrap_or_default().trim().to_owned();
    let Some(version) = parse_xcode_version(&stdout) else {
        return Err(probe_error(format!(
            "xcodebuild -version printed no parsable version line (stdout first line: {raw:?})"
        )));
    };
    Ok((version, raw))
}

/// Runs the annual-cycle plan: parses the playbook inventory, probes the
/// SDK version in use through the driver seam, reads every listed file's
/// stamp and validates the corpus manifest.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the playbook or a listed file cannot be
/// read, [`XtaskError::Wwdc`] (`inventory`) when a listed file does not
/// exist, [`XtaskError::Wwdc`] (`sdk-in-use`) when the version probe
/// fails. A stale or unstamped file is a verdict the plan carries, not
/// an error — [`check`] turns it into the gate failure.
pub fn run(root: &Path, driver: &dyn ToolDriver, tmp_dir: &Path) -> XtaskResult<CyclePlan> {
    let playbook_path = root.join(PLAYBOOK_PATH);
    let playbook =
        std::fs::read_to_string(&playbook_path).map_err(|source| XtaskError::RepoFile {
            path: playbook_path.clone(),
            source,
        })?;
    let inventory = parse_inventory(&playbook)?;
    let (sdk_in_use_version, sdk_in_use_raw) = probe_sdk_version(driver, tmp_dir)?;
    let mut rows: Vec<CycleRow> = Vec::new();
    for file in inventory {
        let file_path = root.join(&file.path);
        if !file_path.is_file() {
            return Err(inventory_error(format!(
                "the inventory lists {} which does not exist (playbook rot: \
                 the file moved or was deleted without updating the playbook)",
                file.path.display()
            )));
        }
        let text = std::fs::read_to_string(&file_path).map_err(|source| XtaskError::RepoFile {
            path: file_path.clone(),
            source,
        })?;
        let stamped = extract_stamp(&text);
        let verdict = match stamped {
            Some(version) if version < sdk_in_use_version => {
                StampVerdict::Stale { stamped: version }
            }
            Some(_) => StampVerdict::Fresh,
            None => StampVerdict::Unstamped,
        };
        rows.push(CycleRow {
            file,
            stamped,
            verdict,
        });
    }
    let (corpus_green, corpus_detail) = match corpus::load_manifest(root, None) {
        Ok(_) => (true, String::new()),
        Err(error) => (false, error.to_string()),
    };
    Ok(CyclePlan {
        sdk_in_use: sdk_in_use_version,
        sdk_in_use_raw,
        rows,
        corpus_green,
        corpus_detail,
    })
}

/// The gate: the plan must be fully green — every inventoried file fresh
/// and the corpus manifest validated. Stale and unstamped files fail
/// with the offending paths named (HM-128 A2).
///
/// # Errors
///
/// [`XtaskError::Wwdc`] (`stale`) when any inventoried file is stale or
/// unstamped, or the corpus manifest does not validate.
pub fn check(plan: &CyclePlan) -> XtaskResult<()> {
    let mut failures: Vec<String> = Vec::new();
    for row in &plan.rows {
        match &row.verdict {
            StampVerdict::Fresh => {}
            StampVerdict::Stale { stamped } => failures.push(format!(
                "{} is stamped {}.{} but the SDK in use is {}.{}",
                row.file.path.display(),
                stamped.0,
                stamped.1,
                plan.sdk_in_use.0,
                plan.sdk_in_use.1
            )),
            StampVerdict::Unstamped => failures.push(format!(
                "{} carries no parsable sdk-stamp marker",
                row.file.path.display()
            )),
        }
    }
    if !plan.corpus_green {
        failures.push(format!(
            "the corpus manifest does not validate: {}",
            plan.corpus_detail
        ));
    }
    if failures.is_empty() {
        return Ok(());
    }
    Err(wwdc_stale_error(&failures.join("; ")))
}

/// The probe error constructor (`check: "sdk-in-use"`).
fn probe_error(detail: String) -> XtaskError {
    XtaskError::Wwdc {
        check: String::from("sdk-in-use"),
        detail,
    }
}

/// The inventory error constructor (`check: "inventory"`).
fn inventory_error(detail: String) -> XtaskError {
    XtaskError::Wwdc {
        check: String::from("inventory"),
        detail,
    }
}

/// The staleness error constructor (`check: "stale"`).
fn wwdc_stale_error(detail: &str) -> XtaskError {
    XtaskError::Wwdc {
        check: String::from("stale"),
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_stamp, parse_inventory};

    /// A malformed inventory (no `|`) refuses instead of guessing.
    #[test]
    fn inventory_row_without_separator_fails() {
        let playbook = "```cycle-files\njust-a-path\n```";
        assert!(parse_inventory(playbook).is_err());
    }

    /// An absolute path or a `..` climb refuses (repo-relative only).
    #[test]
    fn inventory_rejects_non_repo_relative_paths() {
        assert!(parse_inventory("```cycle-files\n/etc/passwd | a role\n```").is_err());
        assert!(parse_inventory("```cycle-files\n../outside/data.toml | a role\n```").is_err());
    }

    /// A duplicate path refuses: each per-cycle file is named once.
    #[test]
    fn inventory_rejects_duplicate_paths() {
        let playbook = "```cycle-files\ndata/a.toml | one\ndata/a.toml | two\n```";
        assert!(parse_inventory(playbook).is_err());
    }

    /// A missing fence refuses; an empty block refuses.
    #[test]
    fn inventory_requires_a_nonempty_fence() {
        assert!(parse_inventory("no block at all").is_err());
        assert!(parse_inventory("```cycle-files\n```").is_err());
    }

    /// The stamp marker parses in every native comment syntax (TOML `#`,
    /// Rust `//`, Markdown `<!-- -->`); a present-but-unparsable stamp
    /// is unstamped (never guessed).
    #[test]
    fn stamp_marker_parses_every_comment_syntax() {
        assert_eq!(
            extract_stamp("# sdk-stamp: 26.2\n[[rule]]\n"),
            Some((26, 2))
        );
        assert_eq!(
            extract_stamp("// sdk-stamp: 27.0\npub const X: u16 = 1;\n"),
            Some((27, 0))
        );
        assert_eq!(
            extract_stamp("<!-- sdk-stamp: 25.4 -->\n# A doc\n"),
            Some((25, 4))
        );
        assert_eq!(extract_stamp("# no stamp here\n"), None);
        assert_eq!(extract_stamp("# sdk-stamp: not-a-version\n"), None);
    }
}
