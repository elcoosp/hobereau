//! The non-TTY progress renderers (HM-104 scope:
//! `--progress auto|tui|plain|json|ninja`) and the mode chooser behind
//! A2: a non-TTY resolves `auto` to plain line mode, and none of these
//! renderers ever emits an escape sequence.

use hbr_events::BuildId;

use crate::error::TuiError;
use crate::model::{ActionStatus, ActionView, DashboardModel, ModelState};

/// The progress output mode (HM-104 scope line: `--progress
/// auto|tui|plain|json|ninja`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressMode {
    /// Detect by the TTY answer: a TTY renders the dashboard, a non-TTY
    /// falls back to plain lines (A2).
    Auto,
    /// The full ratatui dashboard.
    Tui,
    /// Plain line mode without escape sequences.
    Plain,
    /// One schema-versioned JSON object.
    Json,
    /// `[k/n]` progress lines (ninja style).
    Ninja,
}

/// The progress JSON schema tag (append-only contract: additive fields
/// only).
pub const PROGRESS_SCHEMA: &str = "hbr-tui-progress-v1";

/// Parses the mode as the argv surface spells it; an unknown value is
/// refused with a fix, never dropped (P2).
///
/// # Errors
///
/// [`TuiError::ModeInvalid`] for anything outside
/// `auto|tui|plain|json|ninja`.
pub fn parse_progress_mode(text: &str) -> Result<ProgressMode, TuiError> {
    match text {
        "auto" => Ok(ProgressMode::Auto),
        "tui" => Ok(ProgressMode::Tui),
        "plain" => Ok(ProgressMode::Plain),
        "json" => Ok(ProgressMode::Json),
        "ninja" => Ok(ProgressMode::Ninja),
        other => Err(TuiError::ModeInvalid {
            text: other.to_owned(),
        }),
    }
}

/// Resolves the requested mode against the TTY answer (A2: "Non-TTY
/// output falls back to plain line mode without escape sequences.").
#[must_use]
pub fn choose_mode(requested: ProgressMode, is_tty: bool) -> ProgressMode {
    match (requested, is_tty) {
        (ProgressMode::Auto, true) => ProgressMode::Tui,
        (ProgressMode::Auto, false) => ProgressMode::Plain,
        (mode, _) => mode,
    }
}

/// The bracketed status marker one action renders with in plain and
/// ninja mode.
fn marker(view: &ActionView) -> String {
    match view.status {
        ActionStatus::Running => "[run]".to_owned(),
        ActionStatus::Finished => format!("[ok {}ms]", view.dur_ms.unwrap_or(0)),
        ActionStatus::Cached => "[cached]".to_owned(),
    }
}

fn state_line(model: &DashboardModel) -> String {
    let (total, cached, failed) = model.totals();
    let state = match model.state() {
        ModelState::Waiting => "waiting".to_owned(),
        ModelState::Running => "running".to_owned(),
        ModelState::Done(true) => "done ok".to_owned(),
        ModelState::Done(false) => "done failed".to_owned(),
    };
    format!(
        "{state} ({total} actions: {} done, {cached} cached, {failed} failed)",
        model.done()
    )
}

/// The plain line mode (A2): one deterministic block, ASCII only, no
/// escape sequences — the same panels the dashboard shows.
#[must_use]
pub fn render_plain(model: &DashboardModel) -> String {
    let mut lines = vec![
        format!("== hobereau build {} ==", model.build_id()),
        format!("state: {}", state_line(model)),
        format!("cache: {}", model.cache_summary()),
    ];
    if let Some(phase) = model.phase() {
        lines.push(format!("phase: {phase}"));
    }
    lines.push("lanes:".to_owned());
    let lane_groups = model.lanes();
    if lane_groups.is_empty() {
        lines.push("  (no actions yet)".to_owned());
    }
    for (lane, views) in lane_groups {
        for view in views {
            let suffix = view
                .reason
                .as_ref()
                .map(|reason| format!(" ({reason})"))
                .unwrap_or_default();
            lines.push(format!(
                "  lane {lane}: {} {} {}{suffix}",
                view.id,
                view.domain,
                marker(view)
            ));
        }
    }
    let diagnostics = model.diagnostics();
    if !diagnostics.is_empty() {
        lines.push("diagnostics:".to_owned());
        for group in diagnostics {
            lines.push(format!(
                "  {} x{}: {}",
                group.code, group.count, group.sample_message
            ));
        }
    }
    let fallbacks = model.fallbacks();
    if !fallbacks.is_empty() {
        lines.push("fallbacks:".to_owned());
        for note in fallbacks {
            lines.push(format!(
                "  {} fell back to {} ({})",
                note.action_id, note.backend, note.reason
            ));
        }
    }
    if let Some((cpu_pct, mem_kb)) = model.resource() {
        lines.push(format!("resources: cpu {cpu_pct}% mem {mem_kb}KiB"));
    }
    lines.push("keys: q quit  c cancel  r retry-failed  j/k diagnostics".to_owned());
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// The ninja-style progress lines: a `[k/n]` summary line first, then
/// one line per known action in lane order.
#[must_use]
pub fn render_ninja(model: &DashboardModel) -> String {
    let total = model.totals().0;
    let mut lines = vec![format!(
        "[{}/{}] {} {}",
        model.done(),
        total,
        state_line(model),
        model.build_id()
    )];
    for (_, views) in model.lanes() {
        for view in views {
            lines.push(format!(
                "[{}/{}] {} {} {}",
                model.done(),
                total,
                view.id,
                view.domain,
                marker(view)
            ));
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// The JSON progress mode: one schema-versioned object
/// ([`PROGRESS_SCHEMA`]); keys sort, so the bytes are golden-stable.
#[must_use]
pub fn render_json(model: &DashboardModel) -> String {
    let (total, cached, failed) = model.totals();
    let (state, ok) = match model.state() {
        ModelState::Waiting => ("waiting", serde_json::Value::Null),
        ModelState::Running => ("running", serde_json::Value::Null),
        ModelState::Done(ok) => ("done", serde_json::Value::Bool(ok)),
    };
    let tiers: Vec<serde_json::Value> = model
        .tier_rows()
        .into_iter()
        .map(|(tier, stats)| {
            serde_json::json!({
                "tier": tier,
                "hits": stats.hits,
                "misses": stats.misses,
                "saved_ms": stats.saved_ms,
            })
        })
        .collect();
    let diagnostics: Vec<serde_json::Value> = model
        .diagnostics()
        .into_iter()
        .map(|group| {
            serde_json::json!({
                "code": group.code,
                "count": group.count,
            })
        })
        .collect();
    let lanes: Vec<serde_json::Value> = model
        .lanes()
        .into_iter()
        .map(|(lane, views)| {
            serde_json::json!({
                "lane": lane,
                "actions": views.iter().map(|view| view.id.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let object = serde_json::json!({
        "schema": PROGRESS_SCHEMA,
        "build_id": model.build_id(),
        "phase": model.phase(),
        "state": state,
        "ok": ok,
        "actions": {
            "total": total,
            "done": model.done(),
            "cached": cached,
            "failed": failed,
        },
        "cache": { "tiers": tiers },
        "diagnostics": diagnostics,
        "lanes": lanes,
    });
    let mut text = serde_json::to_string(&object).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    text
}

/// Builds an empty model for a build id — the streaming entry point for
/// callers that fold entries one at a time.
#[must_use]
pub fn empty_model(build_id: BuildId) -> DashboardModel {
    DashboardModel::new(build_id)
}
