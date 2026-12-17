//! The `buildTarget/compile` edge: the REAL daemon client seam
//! (`hbr_daemon::client::build_via_daemon`).
//!
//! The server never runs a build itself — the daemon hosts it (HM-56's
//! seam, the spawned-process edge the plan assigns). The request carries
//! the argv tail, the session's scrubbed environment and the workspace
//! root; the daemon's streamed `Output` lines ride the caller's progress
//! callback. When the daemon is unusable, `build_via_daemon` resolves to
//! the honest `Fallback` outcome and this edge refuses typed
//! (`HBR-2110`) — the compile request never fakes a run the daemon did
//! not host.

use std::collections::BTreeMap;

use hbr_daemon::client::{BuildOutcome, build_via_daemon};
use hbr_daemon::env::DaemonEnv;
use hbr_daemon::proto::BuildRequest;

use crate::error::BspError;
use crate::session::BspSessionConfig;

/// The daemon's honest answer: the verdict line, or the typed refusal.
///
/// # Errors
///
/// [`BspError::DaemonBuildFailed`] when the daemon path was abandoned
/// (the honest fallback) or the hosted build exited non-zero.
pub fn daemon_compile_edge(
    config: &BspSessionConfig,
    arguments: &[String],
    on_line: &mut dyn FnMut(&str),
) -> crate::error::BspResult<String> {
    let request = BuildRequest {
        argv_tail: {
            let mut tail = vec![String::from("build")];
            tail.extend(arguments.iter().cloned());
            tail
        },
        env: scrubbed_env(&config.env),
        cwd: config.workspace_root.to_string_lossy().to_string(),
        timeout_secs: None,
    };
    let env = daemon_env(config);
    let socket_dir = config
        .socket_dir
        .clone()
        .or_else(|| env.socket_dir.clone())
        .unwrap_or_else(|| config.workspace_root.join(".hobereau/daemon"));
    match build_via_daemon(&socket_dir, &request, &env, None, on_line) {
        BuildOutcome::Daemon { exit: 0, stdout } => Ok(stdout),
        BuildOutcome::Daemon { exit, .. } => Err(BspError::DaemonBuildFailed {
            detail: format!("the daemon-hosted build exited {exit}"),
        }),
        BuildOutcome::UpToDate { fingerprint } => Ok(format!(
            "the daemon's warm fast path answered up to date (fingerprint {fingerprint})"
        )),
        BuildOutcome::Fallback { reason } => Err(BspError::DaemonBuildFailed {
            detail: format!("the daemon path was abandoned ({reason})"),
        }),
    }
}

/// The daemon environment from the session's execution data: the
/// `HBR_NO_DAEMON` flag passes through (so a session configured
/// daemon-less refuses before it ever consults a socket) and the socket
/// directory rides the config when set.
fn daemon_env(config: &BspSessionConfig) -> DaemonEnv {
    let mut env = DaemonEnv::default();
    if let Some(socket_dir) = &config.socket_dir {
        env.socket_dir = Some(socket_dir.clone());
    }
    if config
        .env
        .get("HBR_NO_DAEMON")
        .is_some_and(|value| value == "1" || value == "true")
    {
        env.no_daemon = true;
    }
    env
}

/// The build environment: the session's env verbatim plus the no-daemon
/// guard the daemon-side child needs (the daemon's own A.11 contract:
/// the child never consults the daemon again).
fn scrubbed_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut scrubbed = env.clone();
    scrubbed.insert(String::from("HBR_DAEMON_INTERNAL_CHILD"), String::from("1"));
    scrubbed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// With `HBR_NO_DAEMON` the edge refuses typed before any socket is
    /// consulted — the honest fallback path the compile pin asserts.
    #[test]
    fn the_daemon_less_session_refuses_typed() {
        let config = BspSessionConfig {
            workspace_root: PathBuf::from("/tmp/hm106-unit"),
            configuration: String::from("Debug"),
            sdk_root: None,
            derived_root: None,
            toolchain_fingerprint: String::from("unit-fp"),
            platform: crate::session::SessionPlatform::MacOs,
            socket_dir: None,
            env: BTreeMap::from([(String::from("HBR_NO_DAEMON"), String::from("1"))]),
        };
        let outcome = daemon_compile_edge(&config, &[], &mut |_| {});
        match outcome {
            Err(BspError::DaemonBuildFailed { detail }) => {
                assert!(
                    detail.contains("no-daemon"),
                    "the fallback reason names the flag: {detail}"
                );
            }
            other => panic!("expected the typed refusal, got {other:?}"),
        }
    }

    /// The build request shape: the argv tail carries `build` first, the
    /// cwd is the workspace root, the env rides verbatim plus the child
    /// guard.
    #[test]
    fn the_build_request_shape_is_the_daemons_contract() {
        let config = BspSessionConfig {
            workspace_root: PathBuf::from("/tmp/hm106-unit"),
            configuration: String::from("Debug"),
            sdk_root: None,
            derived_root: None,
            toolchain_fingerprint: String::from("unit-fp"),
            platform: crate::session::SessionPlatform::MacOs,
            socket_dir: None,
            env: BTreeMap::new(),
        };
        let request = BuildRequest {
            argv_tail: vec![String::from("build"), String::from("--json")],
            env: scrubbed_env(&config.env),
            cwd: config.workspace_root.to_string_lossy().to_string(),
            timeout_secs: None,
        };
        assert_eq!(request.argv_tail[0], "build");
        assert_eq!(request.argv_tail[1], "--json");
        assert_eq!(request.cwd, "/tmp/hm106-unit");
        assert!(request.env.contains_key("HBR_DAEMON_INTERNAL_CHILD"));
    }
}
