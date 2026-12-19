//! The `tui` command (HM-104, A.11 v0.8): the terminal dashboard wired
//! over the `hbr-tui` crate — proportional journal replay (A4), the
//! daemon attach leg over the real client seam, the plain/json/ninja
//! fallbacks (A2) and the cancel key exiting with the documented
//! interrupted code (A3, A.11's "130 interrupted").

use std::io::{IsTerminal, Write as IoWrite};
use std::path::Path;

use crate::error::{CliError, CliResult};
use hbr_daemon::DaemonEnv;
use hbr_events::{BuildId, JournalReader};
use hbr_tui::{
    DashboardModel, INTERRUPTED_EXIT_CODE, Interactive, ProgressMode, SessionHooks, SessionVerdict,
    attach_status, choose_mode, render_json, render_ninja, render_plain, replay_delays,
};

/// One parsed `tui` invocation.
pub struct TuiInvocation {
    /// The recorded journal to replay (NDJSON), or none.
    pub replay: Option<String>,
    /// Attach to the running daemon's status.
    pub attach: bool,
    /// The replay speed multiplier (10 = 10x).
    pub speed: f64,
    /// The progress output mode.
    pub progress: ProgressMode,
}

/// The outcome of one `tui` invocation: the final JSON value (the
/// one-final-object contract; the human line rides stderr through the
/// caller's drain) and the §7 exit code — 0 normally, the documented
/// interrupted code 130 when the cancel key ended the session (A3).
pub struct TuiOutcome {
    /// The final JSON value.
    pub value: serde_json::Value,
    /// The exit code.
    pub exit: i32,
}

/// Runs one `tui` invocation.
///
/// # Errors
///
/// [`CliError::Usage`] when neither source is named or the journal is
/// empty, [`CliError::Failure`] with the typed `HBR-23xx` diagnostic
/// for journal, terminal, attach and speed refusals.
pub fn tui_command(
    invocation: &TuiInvocation,
    env: &std::collections::BTreeMap<String, String>,
    out: &mut dyn IoWrite,
) -> CliResult<TuiOutcome> {
    if invocation.attach {
        return attach(env).map(|value| TuiOutcome { value, exit: 0 });
    }
    let Some(journal) = invocation.replay.as_deref() else {
        return Err(CliError::Usage {
            detail: "tui needs one source: --replay <journal> or --attach".to_owned(),
        });
    };
    let entries = JournalReader::read_all(Path::new(journal)).map_err(|error| {
        tui_error(&hbr_tui::TuiError::JournalUnreadable {
            detail: error.to_string(),
        })
    })?;
    let Some(first) = entries.first() else {
        return Err(CliError::Usage {
            detail: format!("the journal carries no entries: {journal}"),
        });
    };
    let build_id = first.build_id.clone();
    let mut model = DashboardModel::new(build_id.clone());
    model.apply_all(&entries);
    match choose_mode(invocation.progress, std::io::stdout().is_terminal()) {
        ProgressMode::Tui => replay_interactive(&entries, invocation.speed, &build_id, out),
        // The non-TTY modes pace the replay proportionally (A4) and
        // render the settled state once — the fallback A2 names, with
        // zero escape sequences in the bytes.
        mode => {
            pace_replay(&entries, invocation.speed)?;
            let text = match mode {
                ProgressMode::Json => render_json(&model),
                ProgressMode::Ninja => render_ninja(&model),
                _ => render_plain(&model),
            };
            let _ = out.write_all(text.as_bytes());
            Ok(TuiOutcome {
                value: serde_json::json!({
                    "tui-replay-v1": {
                        "build_id": build_id.as_str(),
                        "entries": entries.len(),
                        "mode": format!("{mode:?}").to_lowercase(),
                    }
                }),
                exit: 0,
            })
        }
    }
}

/// The `--attach` leg: a real status query against the running daemon's
/// socket through the `hbr-tui` client seam; the refusal is typed
/// (`HBR-2303`).
fn attach(env: &std::collections::BTreeMap<String, String>) -> CliResult<serde_json::Value> {
    let knobs = DaemonEnv::from_map(env);
    let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    let socket_dir = knobs.socket_dir_for(&root);
    attach_status(&socket_dir, &knobs).map_err(|error| tui_error(&error))
}

/// The interactive replay: the proportional pacing (A4) drives a real
/// crossterm session; every key window feeds the keybindings; the
/// cancel key settles the verdict that maps to the interrupted code
/// (A3). The terminal is restored on every path before returning.
fn replay_interactive(
    entries: &[hbr_events::Entry],
    speed: f64,
    build_id: &BuildId,
    out: &mut dyn IoWrite,
) -> CliResult<TuiOutcome> {
    let delays = replay_delays(entries, speed).map_err(|error| tui_error(&error))?;
    let mut session = Interactive::open(build_id).map_err(|error| tui_error(&error))?;
    let outcome = (|| -> Result<SessionVerdict, hbr_tui::TuiError> {
        let mut hooks = SessionHooks {
            // The replay carries no live build: the cancel key settles
            // the session verdict itself (the scheduler-token wiring is
            // the pin-tested A3 path on a live build).
            cancel_build: &mut || {},
            retry_failed: &mut || {},
        };
        for (entry, delay) in entries.iter().zip(delays) {
            session.poll_keys(delay, &mut hooks)?;
            session.feed(entry)?;
            if matches!(
                session.verdict(),
                SessionVerdict::Cancelled | SessionVerdict::Completed | SessionVerdict::Failed
            ) {
                break;
            }
        }
        Ok(session.verdict())
    })();
    let verdict = outcome.map_err(|error| tui_error(&error));
    // Restore the terminal before any return.
    let _ = out.write_all(b"\n");
    let _ = session.finish();
    let verdict = verdict?;
    Ok(TuiOutcome {
        value: serde_json::json!({
            "tui-replay-v1": {
                "build_id": build_id.as_str(),
                "entries": entries.len(),
                "verdict": format!("{verdict:?}").to_lowercase(),
            }
        }),
        exit: tui_exit_code(verdict),
    })
}

/// Paces a non-interactive replay proportionally (A4) with the real
/// sleeper.
fn pace_replay(entries: &[hbr_events::Entry], speed: f64) -> CliResult<()> {
    let delays = replay_delays(entries, speed).map_err(|error| tui_error(&error))?;
    for delay in delays {
        std::thread::sleep(delay);
    }
    Ok(())
}

/// Maps a `hbr-tui` error onto the CLI surface through its typed
/// `HBR-23xx` diagnostic.
fn tui_error(error: &hbr_tui::TuiError) -> CliError {
    CliError::Failure(error.diagnostic())
}

/// The exit code a settled `tui` verdict maps to (the §7 codes; A.11's
/// append-only "130 interrupted" for the cancel verdict).
#[must_use]
pub fn tui_exit_code(verdict: SessionVerdict) -> i32 {
    match verdict {
        SessionVerdict::Cancelled => INTERRUPTED_EXIT_CODE,
        SessionVerdict::Failed => 1,
        SessionVerdict::Completed | SessionVerdict::Quit => 0,
    }
}
