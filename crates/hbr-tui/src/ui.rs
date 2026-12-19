//! The ratatui widget layer (HM-104 scope: "graph status, parallel
//! lanes, running commands, grouped navigable diagnostics, cache
//! stats"). Pure draw code over a [`ratatui::Frame`]: the T2 pins ride
//! ratatui's `TestBackend`, the production binary rides the crossterm
//! backend — the same draw path both ways.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::model::{ActionStatus, DashboardModel};

/// Draws one dashboard frame: header (build identity + state + cache
/// stats), the parallel-lane rows with their running commands, the
/// grouped navigable diagnostics (the selected group highlighted) and
/// the keybinding footer.
pub fn draw(frame: &mut Frame, model: &DashboardModel, selection: usize) {
    let areas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(frame.area());

    // Header rows (borderless): identity + state, action counts + phase
    // + resources, cache stats.
    let (total, cached, failed) = model.totals();
    let state = match model.state() {
        crate::model::ModelState::Waiting => "waiting".to_owned(),
        crate::model::ModelState::Running => "running".to_owned(),
        crate::model::ModelState::Done(true) => "done ok".to_owned(),
        crate::model::ModelState::Done(false) => "done failed".to_owned(),
    };
    let header_lines = vec![
        Line::from(format!(
            "hobereau tui — build {} — {state}",
            model.build_id()
        )),
        Line::from(format!(
            "actions: {total} known, {} done, {cached} cached, {failed} failed{}{}",
            model.done(),
            model
                .phase()
                .map(|phase| format!(" — phase {phase}"))
                .unwrap_or_default(),
            model
                .resource()
                .map(|(cpu, mem)| format!(" — cpu {cpu}% mem {mem}KiB"))
                .unwrap_or_default(),
        )),
        Line::from(format!("cache: {}", model.cache_summary())),
    ];
    frame.render_widget(Paragraph::new(header_lines), areas[0]);

    // Lanes: the parallel lanes with the running commands.
    let mut lane_lines: Vec<Line> = Vec::new();
    let lanes = model.lanes();
    if lanes.is_empty() {
        lane_lines.push(Line::from("(no actions yet)"));
    }
    for (lane, views) in lanes {
        for view in views {
            let marker = match view.status {
                ActionStatus::Running => "[run]",
                ActionStatus::Finished => "[ok]",
                ActionStatus::Cached => "[cached]",
            };
            let mut spans = vec![
                Span::raw(format!("lane {lane}: ")),
                Span::raw(format!("{} ", view.id)),
                Span::raw(format!("{} ", view.domain)),
                Span::styled(
                    marker,
                    match view.status {
                        ActionStatus::Running => Style::default().add_modifier(Modifier::BOLD),
                        _ => Style::default(),
                    },
                ),
            ];
            if let Some(dur_ms) = view.dur_ms {
                spans.push(Span::raw(format!(" {dur_ms}ms")));
            }
            if let Some(reason) = &view.reason {
                spans.push(Span::raw(format!(" ({reason})")));
            }
            lane_lines.push(Line::from(spans));
        }
    }
    frame.render_widget(
        Paragraph::new(lane_lines).block(
            Block::default()
                .borders(Borders::ALL)
                .title("parallel lanes"),
        ),
        areas[1],
    );

    // Diagnostics: grouped by code, the selected group highlighted;
    // the journaled fallback reasons render as note rows beneath.
    let mut diagnostic_lines: Vec<Line> = Vec::new();
    let diagnostics = model.diagnostics();
    let fallbacks = model.fallbacks();
    if diagnostics.is_empty() && fallbacks.is_empty() {
        diagnostic_lines.push(Line::from("(no diagnostics)"));
    }
    for (index, group) in diagnostics.iter().enumerate() {
        let style = if index == selection {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        diagnostic_lines.push(Line::from(Span::styled(
            format!("{} x{}: {}", group.code, group.count, group.sample_message),
            style,
        )));
    }
    for note in fallbacks {
        diagnostic_lines.push(Line::from(format!(
            "fallback: {} -> {} ({})",
            note.action_id, note.backend, note.reason
        )));
    }
    frame.render_widget(
        Paragraph::new(diagnostic_lines).block(
            Block::default()
                .borders(Borders::ALL)
                .title("diagnostics (j/k)"),
        ),
        areas[2],
    );

    // Footer: the keybindings.
    frame.render_widget(
        Paragraph::new("q quit  c cancel  r retry-failed  j/k diagnostics"),
        areas[3],
    );
}
