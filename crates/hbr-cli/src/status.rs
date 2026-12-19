//! The no-args status screen (HM-116 scope): `hobereau` with no
//! subcommand answers the first-run question — what version is this, what
//! project is here, where is the cache, is the daemon up — and never
//! networks. The plain screen rides stderr (the A.11 human channel); the
//! schema-versioned `hobereau-status-v1` object rides stdout under
//! `--json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolDriver;

use crate::project;

/// The status document: version, project, cache and daemon sections with
/// the network policy statement. Every section is a fact read at run time
/// — a missing project or cache renders `"none"`, never a guess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    /// The version report (crate version, baked git sha, schema versions).
    pub version: serde_json::Value,
    /// The project summary when a manifest lowers here.
    pub project: Option<ProjectSummary>,
    /// The cache directory and its entry count when it exists.
    pub cache: Option<CacheSummary>,
    /// The daemon socket state.
    pub daemon: DaemonSummary,
}

/// The project section: the lowered target and scheme counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSummary {
    /// The project name (the manifest `[project] name`).
    pub name: String,
    /// The lowered target count.
    pub targets: usize,
}

/// The cache section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheSummary {
    /// The cache root.
    pub dir: PathBuf,
    /// The content entries under the store (top-level entries counted,
    /// not a deep walk — the screen answers in milliseconds).
    pub entries: usize,
}

/// The daemon section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonSummary {
    /// `true` when a socket file exists under the runtime dir.
    pub socket_present: bool,
    /// The socket directory the daemon would use for this root.
    pub socket_dir: PathBuf,
}

/// Reads the status facts for `root` under `env`: the version report, the
/// project lowering (a failed load is a `None`, never an error — the
/// screen must answer in a directory with no project), the cache dir from
/// the layered configuration and the daemon runtime dir.
#[must_use]
pub fn status_report(root: &Path, env: &BTreeMap<String, String>) -> StatusReport {
    let version = crate::version::version_report();
    let driver: Arc<dyn ToolDriver> = Arc::new(hbr_exec::RealDriver::new());
    let project = project::load_project(root, env, &driver)
        .ok()
        .map(|loaded| ProjectSummary {
            name: loaded.manifest.project.name.clone(),
            targets: loaded.targets.len(),
        });
    // The cache dir from the layered configuration; an unresolvable
    // configuration (a broken manifest) leaves the cache section out —
    // the screen still answers the rest.
    let cache = crate::config::resolve(root, env, &BTreeMap::new())
        .ok()
        .filter(|resolved| resolved.cache_dir.exists())
        .map(|resolved| {
            let entries = std::fs::read_dir(&resolved.cache_dir).map_or(0, |entries| {
                entries.filter_map(std::result::Result::ok).count()
            });
            CacheSummary {
                dir: resolved.cache_dir,
                entries,
            }
        });
    let daemon = daemon_summary(root, env);
    StatusReport {
        version,
        project,
        cache,
        daemon,
    }
}

/// The daemon facts for one root: the socket dir from the real
/// `hbr_daemon::DaemonEnv` and whether a socket file exists in it.
fn daemon_summary(root: &Path, env: &BTreeMap<String, String>) -> DaemonSummary {
    let daemon_env = hbr_daemon::DaemonEnv::from_map(env);
    let socket_dir = daemon_env.socket_dir_for(root);
    let socket_present = std::fs::read_dir(&socket_dir).is_ok_and(|entries| {
        entries
            .filter_map(std::result::Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains(".sock"))
    });
    DaemonSummary {
        socket_present,
        socket_dir,
    }
}

/// The schema-versioned JSON document (`hobereau-status-v1`).
#[must_use]
pub fn status_json(report: &StatusReport) -> serde_json::Value {
    serde_json::json!({
        "schema": "hobereau-status-v1",
        "version": report.version,
        "project": report.project.as_ref().map(|project| serde_json::json!({
            "name": project.name,
            "targets": project.targets,
        })),
        "cache": report.cache.as_ref().map(|cache| serde_json::json!({
            "dir": cache.dir.display().to_string(),
            "entries": cache.entries,
        })),
        "daemon": {
            "socket_present": report.daemon.socket_present,
            "socket_dir": report.daemon.socket_dir.display().to_string(),
        },
        "network": "none by default; `hobereau upgrade` is the only networked command",
    })
}

/// The plain-text screen (the delight surface): short lines, no escape
/// sequences, no network.
#[must_use]
pub fn status_screen(report: &StatusReport) -> String {
    let mut lines = Vec::new();
    let version = report.version["version"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    let sha = report.version["git_sha"].as_str().unwrap_or("");
    if sha.is_empty() {
        lines.push(format!("hobereau {version}"));
    } else {
        lines.push(format!("hobereau {version} ({sha})"));
    }
    match &report.project {
        Some(project) => {
            lines.push(format!(
                "project: {} — {} target(s); build with `hobereau build`",
                project.name, project.targets
            ));
        }
        None => {
            lines.push("project: none here — run `hobereau init` to create a manifest".to_owned());
        }
    }
    match &report.cache {
        Some(cache) => {
            lines.push(format!(
                "cache: {} entries at {}",
                cache.entries,
                cache.dir.display()
            ));
        }
        None => {
            lines.push("cache: empty (created on the first build)".to_owned());
        }
    }
    if report.daemon.socket_present {
        lines.push("daemon: socket present".to_owned());
    } else {
        lines.push("daemon: not running (auto-spawns on demand)".to_owned());
    }
    lines.push(
        "network: none by default — `hobereau upgrade` is the only networked command".to_owned(),
    );
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen renders every section and states the network policy.
    #[test]
    fn screen_renders_the_policy_line() {
        let env = BTreeMap::new();
        let root = std::env::temp_dir().join("hbr-cli-status-screen-test");
        let _ = std::fs::create_dir_all(&root);
        let report = status_report(&root, &env);
        let screen = status_screen(&report);
        assert!(screen.contains("network: none by default"), "{screen}");
        assert!(screen.contains("hobereau 0"), "{screen}");
    }
}
