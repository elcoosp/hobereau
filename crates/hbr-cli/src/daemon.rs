//! The HM-56 daemon bridge in the CLI: the build command consults the
//! resident daemon first (auto-spawning it when missing, restarting a
//! stale one transparently) and falls back to the identical in-process
//! build on any daemon failure; `daemon status|stop|logs` are the A.11
//! v0.3 surface.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use hbr_daemon::client::{self, BuildOutcome};
use hbr_daemon::{BuildRequest, DaemonEnv};
use hbr_diag::Diagnostic;

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// The `daemon` subcommands (A.11 v0.3: "daemon profile" names the
/// command; HM-56 delivers `status | stop | logs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonCommand {
    /// The status document (`daemon-status-v1`).
    Status,
    /// Ask the daemon to exit (socket and lock removed).
    Stop,
    /// The last N lifecycle lines from the daemon's ring.
    Logs(usize),
}

/// The root a daemon command addresses: `--repo` or the cwd, canonicalized
/// so the client and a daemon started elsewhere agree on the runtime dir.
fn daemon_root(repo: Option<&PathBuf>) -> PathBuf {
    let root = repo
        .cloned()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    std::fs::canonicalize(&root).unwrap_or(root)
}

/// Runs one `daemon` subcommand and returns the final JSON value (the
/// one-final-object contract; the human line rides stderr through the
/// caller's drain).
///
/// # Errors
///
/// [`CliError::Failure`] with the typed daemon diagnostic when the
/// surface cannot be served.
pub fn run_daemon_command(
    repo: Option<&PathBuf>,
    env: &BTreeMap<String, String>,
    command: DaemonCommand,
) -> CliResult<serde_json::Value> {
    let knobs = DaemonEnv::from_map(env);
    let socket_dir = knobs.socket_dir_for(&daemon_root(repo));
    let socket_path = socket_dir.join(client::SOCKET_FILE);
    let outcome = match command {
        DaemonCommand::Status => client::status(&socket_path, &socket_dir, &knobs),
        DaemonCommand::Stop => client::stop(&socket_path, &socket_dir, &knobs).map(|()| {
            serde_json::json!({
                "daemon-stop-v1": {
                    "stopped": true,
                    "socket": socket_path.display().to_string(),
                }
            })
        }),
        DaemonCommand::Logs(tail) => {
            client::logs(&socket_path, &socket_dir, &knobs, tail).map(|lines| {
                serde_json::json!({
                    "daemon-logs-v1": {
                        "lines": lines,
                        "tail": tail,
                    }
                })
            })
        }
    };
    outcome.map_err(|error| CliError::Failure(error.diagnostic()))
}

/// The build command's daemon consult (A1): returns `Some(exit)` when the
/// daemon hosted the build (the child's verbatim stdout already written),
/// `None` when the caller must run the identical in-process build.
///
/// The consult is skipped entirely under `HBR_NO_DAEMON` and when a test
/// injected a driver (the in-process surface owns those).
pub fn consult_build(
    pipeline: &Pipeline,
    argv_tail: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let knobs = DaemonEnv::from_map(&pipeline.env);
    if knobs.no_daemon {
        return None;
    }
    let root = std::fs::canonicalize(&pipeline.root).unwrap_or_else(|_| pipeline.root.clone());
    let socket_dir = knobs.socket_dir_for(&root);
    let request = BuildRequest {
        argv_tail: argv_tail.to_vec(),
        env: pipeline.env.clone(),
        cwd: std::env::current_dir()
            .map_or_else(|_| ".".to_owned(), |path| path.display().to_string()),
        timeout_secs: None,
    };
    let outcome = client::build_via_daemon(&socket_dir, &request, &knobs, None, &mut |line| {
        // The daemon's live event stream (the child's stderr progress
        // lines) forwards verbatim: the daemon-hosted stderr is
        // byte-identical to the in-process run's.
        let _ = writeln!(err, "{line}");
    });
    match outcome {
        BuildOutcome::Daemon { exit, stdout } => {
            // The child's stdout bytes go through UNCHANGED: the A.11
            // one-final-JSON contract and the byte-identical A1 outputs
            // ride this verbatim write.
            let _ = out.write_all(stdout.as_bytes());
            let _ = out.flush();
            Some(exit)
        }
        BuildOutcome::UpToDate { fingerprint } => {
            // HM-58 A1: the warm fast path hit — the daemon answered up to
            // date with zero stat calls and no build child. The CLI treats
            // it as a successful no-op build (exit 0, empty stdout) and
            // echoes the fingerprint on stderr for the operator.
            let _ = writeln!(err, "hobereau: up to date (fingerprint={fingerprint})");
            Some(0)
        }
        BuildOutcome::Fallback { reason } => {
            let _ = writeln!(err, "hobereau: building in-process ({reason})");
            None
        }
    }
}

/// The daemon consult's diagnostic shape for the serve-mode failures (the
/// `hobereaud` process prints them the same way the CLI would).
#[must_use]
pub fn daemon_diagnostic(error: &hbr_daemon::DaemonError) -> Diagnostic {
    error.diagnostic()
}
