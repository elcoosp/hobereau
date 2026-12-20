//! The public-API snapshot + semver gate (HM-125 A1, `cargo xtask
//! api-snapshot` / `cargo xtask api-gate`, the G8 gate).
//!
//! The published crates (`docs/api-stability.md`: `hbr-cli` and
//! `hbr-plugin-sdk`) carry a `cargo public-api` listing checked in under
//! `docs/api-snapshots/<crate>.txt`. The gate refuses a missing snapshot,
//! refuses drift between the checked-in listing and the current public
//! API (the listing may only change deliberately, through the reviewed
//! `api-snapshot` regeneration), and — once the first release tag exists
//! — runs `cargo semver-checks` against that tag. Before the first
//! release the state is explicit: the checked-in snapshot is the v0.9
//! baseline.
//!
//! All spawns go through the [`hbr_exec`] runner seam (HM-07 A1: no
//! process spawns outside the seam), so the T2 tests inject a fake runner
//! and the gate itself is the real run. Like the gates runner, the real
//! runner passes the inherited process env: these children are `cargo`
//! itself, not Apple tools, so the §6 [`hbr_exec::EnvPolicy`] whitelist
//! does not apply (the HM-07 drift note).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{XtaskError, XtaskResult};
use hbr_diag::{Code, Diagnostic};
use hbr_exec::{RealDriver, ToolDriver, ToolRequest, ToolResponse};

/// The published-crate surface (`docs/api-stability.md`, HM-125): the
/// crates whose public API is snapshotted and semver-gated. The rest of
/// the workspace is implementation crates until a milestone names them
/// published.
pub const PUBLISHED_CRATES: &[&str] = &["hbr-cli", "hbr-plugin-sdk"];

/// Where the checked-in snapshots live (the ratchet files).
pub const SNAPSHOTS_DIR: &str = "docs/api-snapshots";

/// The tool runner seam (the release.rs shape): every spawn is one
/// [`ToolRequest`] in, one [`ToolResponse`] (or spawn diagnostic) out.
pub type Runner<'a> = &'a mut dyn FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic>;

/// Why the api-snapshot machinery refused. Every variant renders the
/// plain-language remediation in its [`std::fmt::Display`] and maps onto the
/// [`XtaskError::Api`] carrier (the gate-failed diagnostic code) at the
/// dispatch boundary.
#[derive(Debug)]
pub enum ApiSnapshotError {
    /// A published crate has no checked-in snapshot (the ratchet cannot
    /// start silently).
    Missing {
        /// The published crate the snapshot is missing for.
        crate_name: String,
    },
    /// The current public API differs from the checked-in snapshot.
    Stale {
        /// The drifted crate.
        crate_name: String,
        /// The added/removed public items (capped).
        detail: String,
    },
    /// A required tool (`cargo public-api`, `cargo semver-checks`) is not
    /// installed. The gate reports this as not-run rather than faking a
    /// pass; `api-snapshot` refuses because it cannot write an honest
    /// listing without the tool.
    Tool {
        /// The tool that is missing.
        tool: String,
        /// What the command needs.
        detail: String,
    },
    /// A repository file (snapshot, manifest) could not be read or
    /// written.
    Repo {
        /// The offending path.
        path: PathBuf,
        /// The failure detail.
        detail: String,
    },
}

impl fmt::Display for ApiSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiSnapshotError::Missing { crate_name } => write!(
                f,
                "public-API snapshot missing for {crate_name}: run cargo xtask \
                 api-snapshot to write docs/api-snapshots/{crate_name}.txt and review it"
            ),
            ApiSnapshotError::Stale { crate_name, detail } => write!(
                f,
                "public-API snapshot stale for {crate_name}: {detail}; a public-API \
                 change on a published crate is a release note — review it, then run \
                 cargo xtask api-snapshot to regenerate docs/api-snapshots/"
            ),
            ApiSnapshotError::Tool { tool, detail } => {
                write!(f, "required tool missing: {tool}: {detail}")
            }
            ApiSnapshotError::Repo { path, detail } => {
                write!(f, "snapshot file failed: {}: {detail}", path.display())
            }
        }
    }
}

impl ApiSnapshotError {
    /// The diagnostic code: the api checks fold onto the gate-failed code
    /// (`HBR-1004`) following the HM-32/HM-33/HM-65/HM-117/HM-118/HM-123
    /// infra precedent — the xtask block owns only `HBR-1001..1005` and
    /// codes are never reused or renumbered, so no new code is appended;
    /// the allocation question rides the PR drift section.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic::new(
            Code::new(hbr_diag::codes::XTASK_GATE_FAILED),
            self.to_string(),
            "fix the reported api-gate failure and re-run cargo xtask api-gate; \
             never merge red",
        )
        .with_context("origin", "xtask")
    }
}

/// One api-gate verdict: what was checked, what the tools said.
#[derive(Debug, PartialEq, Eq)]
pub struct ApiGateReport {
    /// Published crates whose presence + shape was checked.
    pub crates_checked: usize,
    /// The freshness verdict (`fresh`, `stale: <crate>`, `not-run: ...`).
    pub freshness: String,
    /// The semver verdict (`no previous release tag: ...`,
    /// `semver-checks passed against <tag>`, `not-run: ...`).
    pub semver: String,
}

impl ApiGateReport {
    /// The one-line summary the dispatch prints.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "api-gate ok: {} published crate(s) snapshotted; freshness: {}; \
             semver: {}",
            self.crates_checked, self.freshness, self.semver
        )
    }
}

/// The real runner: drives every spawn through the `hbr-exec`
/// [`RealDriver`] with the inherited process env (the gates-runner
/// precedent documented in the module notes).
///
/// # Errors
///
/// A spawn failure rides the returned [`Diagnostic`] (the seam's own
/// typed refusal), never a panic.
pub fn real_runner() -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    let driver = RealDriver::new();
    move |request: &ToolRequest| {
        let env: BTreeMap<String, String> = std::env::vars().collect();
        let request = ToolRequest {
            env,
            ..request.clone()
        };
        driver.run(&request)
    }
}

fn run_tool(
    argv: &[&str],
    root: &Path,
    tag: &str,
    runner: Runner<'_>,
) -> Result<String, ApiSnapshotError> {
    let request = ToolRequest::new(argv, root, tag);
    let response = runner(&request).map_err(|diagnostic| ApiSnapshotError::Tool {
        tool: argv.first().copied().unwrap_or("tool").to_owned(),
        detail: diagnostic.message().to_owned(),
    })?;
    if response.exit != 0 {
        let stderr = String::from_utf8_lossy(&response.stderr);
        return Err(ApiSnapshotError::Tool {
            tool: argv.first().copied().unwrap_or("tool").to_owned(),
            detail: stderr.lines().next().unwrap_or("non-zero exit").to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&response.stdout).to_string())
}

fn tool_available(argv: &[&str], root: &Path, tag: &str, runner: Runner<'_>) -> bool {
    run_tool(argv, root, tag, runner).is_ok()
}

/// One `cargo public-api` listing item: a public item (`pub ...`) or an
/// impl block line (`impl ...`, generics included).
fn is_listing_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("pub ") || trimmed.starts_with("impl")
}

/// Reads the checked-in snapshot for one published crate and checks its
/// shape (every non-blank line is a public item).
fn read_snapshot(dir: &Path, crate_name: &str) -> Result<Vec<String>, ApiSnapshotError> {
    let path = dir.join(format!("{crate_name}.txt"));
    let text = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiSnapshotError::Missing {
                crate_name: crate_name.to_owned(),
            }
        } else {
            ApiSnapshotError::Repo {
                path: path.clone(),
                detail: e.to_string(),
            }
        }
    })?;
    let items: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if items.is_empty() {
        return Err(ApiSnapshotError::Repo {
            path,
            detail: "the snapshot lists no public items".to_owned(),
        });
    }
    // The listing shape is the tool's: public items (`pub ...`) and the
    // trait/impl blocks that render the API (`impl ...`, including the
    // blanket and derived impls).
    if let Some(bad) = items.iter().find(|l| !is_listing_item(l)) {
        return Err(ApiSnapshotError::Repo {
            path,
            detail: format!("non-public-API line: {bad}"),
        });
    }
    Ok(items)
}

/// Checks that every published crate has a checked-in snapshot with the
/// tool's listing shape. Pure (no spawns): the T2 tests run it against
/// real and tampered snapshot dirs.
///
/// # Errors
///
/// [`ApiSnapshotError::Missing`] for the first published crate without a
/// readable snapshot; [`ApiSnapshotError::Repo`] when the file is empty
/// or carries a non-public-API line.
pub fn check_snapshots(root: &Path, dir: &Path) -> Result<(), ApiSnapshotError> {
    let _ = root;
    for crate_name in PUBLISHED_CRATES {
        read_snapshot(dir, crate_name)?;
    }
    Ok(())
}

/// Regenerates every published crate's public-API listing through the
/// real `cargo public-api` tool and compares it with the checked-in
/// snapshot set. The first drift wins (the gate names one crate per run).
///
/// # Errors
///
/// [`ApiSnapshotError::Tool`] when `cargo public-api` is missing or
/// fails; [`ApiSnapshotError::Stale`] with the added/removed items when
/// the current API differs from the checked-in listing;
/// [`ApiSnapshotError::Repo`] when a snapshot is unreadable.
pub fn verify_snapshots_fresh(
    root: &Path,
    dir: &Path,
    runner: Runner<'_>,
) -> Result<(), ApiSnapshotError> {
    for crate_name in PUBLISHED_CRATES {
        let checked = read_snapshot(dir, crate_name)?;
        let current = run_tool(
            &["cargo", "public-api", "--package", crate_name],
            root,
            "api-snapshot",
            runner,
        )?;
        let current_items: Vec<String> = current
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let mut added: Vec<&String> = current_items
            .iter()
            .filter(|item| !checked.contains(item))
            .collect();
        let mut removed: Vec<&String> = checked
            .iter()
            .filter(|item| !current_items.contains(item))
            .collect();
        if !added.is_empty() || !removed.is_empty() {
            added.sort();
            removed.sort();
            let cap = |items: &[&String]| -> String {
                let shown: Vec<String> = items
                    .iter()
                    .take(8)
                    .map(|item| item.trim().to_owned())
                    .collect();
                let more = if items.len() > 8 {
                    format!(" (+{} more)", items.len() - 8)
                } else {
                    String::new()
                };
                shown.join("; ") + &more
            };
            return Err(ApiSnapshotError::Stale {
                crate_name: (*crate_name).to_owned(),
                detail: format!("added: [{}]; removed: [{}]", cap(&added), cap(&removed)),
            });
        }
    }
    Ok(())
}

/// The previous release: the highest `v*` tag (`git tag --list 'v*'`
/// through the runner seam). `None` before the first release — the state
/// the v0.9 freeze starts from.
///
/// # Errors
///
/// [`ApiSnapshotError::Tool`] when `git` fails.
pub fn latest_release_tag(
    root: &Path,
    runner: Runner<'_>,
) -> Result<Option<String>, ApiSnapshotError> {
    let out = run_tool(&["git", "tag", "--list", "v*"], root, "api-tags", runner)?;
    let best = out
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let digits = l.strip_prefix('v')?;
            let mut parts = digits.split('.');
            let major: u64 = parts.next()?.parse().ok()?;
            let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
            let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
            Some((major, minor, patch, l.to_owned()))
        })
        .max_by_key(|(major, minor, patch, _)| (*major, *minor, *patch))
        .map(|(_, _, _, tag)| tag);
    Ok(best)
}

/// Runs `cargo semver-checks` for every published crate against
/// `baseline_tag` (the previous release). A non-zero exit or a missing
/// tool is the typed refusal (the gate fails closed — a semver break is
/// never a warning).
///
/// # Errors
///
/// [`ApiSnapshotError::Tool`] when the tool is missing or reports a
/// breaking change.
pub fn verify_semver(
    root: &Path,
    baseline_tag: &str,
    runner: Runner<'_>,
) -> Result<(), ApiSnapshotError> {
    if !tool_available(
        &["cargo", "semver-checks", "--version"],
        root,
        "api-semver-probe",
        runner,
    ) {
        return Err(ApiSnapshotError::Tool {
            tool: "cargo-semver-checks".to_owned(),
            detail: "install it (cargo install cargo-semver-checks --locked) or run \
                     the G8 gate on CI, which installs both tools"
                .to_owned(),
        });
    }
    for crate_name in PUBLISHED_CRATES {
        run_tool(
            &[
                "cargo",
                "semver-checks",
                "--package",
                crate_name,
                "--baseline-rev",
                baseline_tag,
            ],
            root,
            "api-semver",
            runner,
        )?;
    }
    Ok(())
}

/// The G8 gate (`cargo xtask api-gate`): presence + shape always run;
/// the freshness regeneration and the semver check run when their tools
/// are installed and report not-run explicitly when they are not (never a
/// faked pass).
///
/// # Errors
///
/// [`XtaskError::Api`] when a snapshot is missing, stale, or the semver
/// check fails; the not-run states are reported in the verdict, not as
/// errors.
pub fn api_gate(root: &Path, runner: Runner<'_>) -> XtaskResult<ApiGateReport> {
    check_snapshots(root, &root.join(SNAPSHOTS_DIR)).map_err(|error| to_xtask(&error))?;
    let mut freshness = String::from("not-run: cargo-public-api absent");
    if tool_available(
        &["cargo", "public-api", "--version"],
        root,
        "api-probe",
        runner,
    ) {
        match verify_snapshots_fresh(root, &root.join(SNAPSHOTS_DIR), runner) {
            Ok(()) => freshness = String::from("fresh"),
            Err(error) => return Err(to_xtask(&error)),
        }
    }
    let mut semver = String::from("not-run: cargo-semver-checks absent");
    let baseline = latest_release_tag(root, runner).map_err(|error| to_xtask(&error))?;
    match baseline {
        None => {
            semver = String::from(
                "no previous release tag: the checked-in snapshot is the v0.9 \
                 baseline (first freeze)",
            );
        }
        Some(tag) => {
            if tool_available(
                &["cargo", "semver-checks", "--version"],
                root,
                "api-semver-probe",
                runner,
            ) {
                match verify_semver(root, &tag, runner) {
                    Ok(()) => semver = format!("semver-checks passed against {tag}"),
                    Err(error) => return Err(to_xtask(&error)),
                }
            }
        }
    }
    Ok(ApiGateReport {
        crates_checked: PUBLISHED_CRATES.len(),
        freshness,
        semver,
    })
}

/// Regenerates the checked-in snapshots from the real tool (`cargo xtask
/// api-snapshot`): the deliberate-update path the gate refuses to take on
/// its own.
///
/// # Errors
///
/// [`XtaskError::Api`] when the tool is missing or a snapshot cannot be
/// written.
pub fn update_snapshots(root: &Path, runner: Runner<'_>) -> XtaskResult<usize> {
    let dir = root.join(SNAPSHOTS_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| {
        to_xtask(&ApiSnapshotError::Repo {
            path: dir.clone(),
            detail: e.to_string(),
        })
    })?;
    if !tool_available(
        &["cargo", "public-api", "--version"],
        root,
        "api-probe",
        runner,
    ) {
        return Err(to_xtask(&ApiSnapshotError::Tool {
            tool: "cargo-public-api".to_owned(),
            detail: "install it (cargo install cargo-public-api --locked; a nightly \
                     rustdoc toolchain is required) or run on CI, which installs both \
                     tools"
                .to_owned(),
        }));
    }
    let mut written = 0;
    for crate_name in PUBLISHED_CRATES {
        let listing = run_tool(
            &["cargo", "public-api", "--package", crate_name],
            root,
            "api-snapshot",
            runner,
        )
        .map_err(|error| to_xtask(&error))?;
        let path = dir.join(format!("{crate_name}.txt"));
        std::fs::write(&path, &listing).map_err(|e| {
            to_xtask(&ApiSnapshotError::Repo {
                path: path.clone(),
                detail: e.to_string(),
            })
        })?;
        written += 1;
    }
    Ok(written)
}

/// The dispatch-boundary fold: every api refusal rides the single
/// [`XtaskError::Api`] variant (the gate-failed code, the HM-123
/// precedent).
fn to_xtask(error: &ApiSnapshotError) -> XtaskError {
    XtaskError::Api {
        check: "api-gate".to_owned(),
        detail: error.to_string(),
    }
}
