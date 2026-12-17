//! The interactive dashboard session (HM-104): a ratatui [`Terminal`]
//! over any backend (the T2 pins ride [`ratatui::backend::TestBackend`];
//! production rides the crossterm backend), the keybindings the scope
//! names (cancel and retry-failed, plus j/k navigation and quit), and
//! the exit verdicts the CLI maps to codes (A.11: "130 interrupted
//! (append-only addition)").

use hbr_events::{BuildId, Entry};
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::error::TuiError;
use crate::model::DashboardModel;
use crate::ui;

/// The documented interrupted exit code (A.11: "0 ok, 1 failure, 2
/// usage, 130 interrupted (append-only addition)"). The CLI maps
/// [`SessionVerdict::Cancelled`] to it.
pub const INTERRUPTED_EXIT_CODE: i32 = 130;

/// How a session ended; the CLI maps the verdict to the §7 exit codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionVerdict {
    /// The build finished successfully (`build_end.ok`).
    Completed,
    /// The cancel key cancelled the build (`INTERRUPTED_EXIT_CODE`).
    Cancelled,
    /// The build finished with failures (exit 1).
    Failed,
    /// The user quit the dashboard without cancelling (exit 0).
    Quit,
}

/// The build-control hooks a session invokes. The caller owns the real
/// seam: the CLI (and the pins) wire `cancel_build` to the scheduler's
/// real `CancelToken::cancel`, `retry_failed` to the failed actions'
/// re-queue.
pub struct SessionHooks<'a> {
    /// Invoked by the cancel key (`c`).
    pub cancel_build: &'a mut dyn FnMut(),
    /// Invoked by the retry-failed key (`r`).
    pub retry_failed: &'a mut dyn FnMut(),
}

/// One dashboard session: folds entries, draws on the backend and
/// interprets the keybindings.
pub struct Session<B: Backend> {
    terminal: Terminal<B>,
    model: DashboardModel,
    selection: usize,
    verdict: Option<SessionVerdict>,
}

/// Backends whose pixel buffer can be read back: the snapshot path the
/// goldens and the pins assert on. Only test backends implement it —
/// a real terminal's buffer is not observable this way.
pub trait BufferRead: Backend {
    /// The backend's current cell buffer.
    fn buffer(&self) -> &ratatui::buffer::Buffer;
}

impl BufferRead for ratatui::backend::TestBackend {
    fn buffer(&self) -> &ratatui::buffer::Buffer {
        ratatui::backend::TestBackend::buffer(self)
    }
}

impl<B: Backend> Session<B> {
    /// Opens a session on `backend` for one build.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the backend cannot open
    /// (`HBR-2302`).
    pub fn new(backend: B, build_id: BuildId) -> Result<Self, TuiError> {
        let terminal = Terminal::new(backend).map_err(|error| TuiError::TerminalFailed {
            detail: error.to_string(),
        })?;
        Ok(Session {
            terminal,
            model: DashboardModel::new(build_id),
            selection: 0,
            verdict: None,
        })
    }

    /// Replaces the whole model and redraws (the snapshot path the
    /// goldens and the batch renders use).
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the draw fails.
    pub fn feed_model(&mut self, model: &DashboardModel) -> Result<(), TuiError> {
        self.model = model.clone();
        self.redraw()
    }

    /// Folds one entry and redraws. A `build_end` event settles the
    /// verdict unless the cancel key already did.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the draw fails.
    pub fn feed(&mut self, entry: &Entry) -> Result<(), TuiError> {
        self.model.apply(entry);
        if let hbr_events::Event::BuildEnd { ok } = entry.event
            && self.verdict.is_none()
        {
            self.verdict = Some(if ok {
                SessionVerdict::Completed
            } else {
                SessionVerdict::Failed
            });
        }
        self.redraw()
    }

    /// Interprets one key event against the session's keybindings:
    /// `c` cancel, `r` retry-failed, `j`/`k` move the diagnostic
    /// selection, `q` quit. Cancel wins over any other verdict.
    pub fn on_key(&mut self, key: KeyEvent, hooks: &mut SessionHooks<'_>) {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return;
        }
        match key.code {
            KeyCode::Char('c') => {
                (hooks.cancel_build)();
                self.verdict = Some(SessionVerdict::Cancelled);
            }
            KeyCode::Char('r') => (hooks.retry_failed)(),
            KeyCode::Char('j') => {
                let last = self.model.diagnostics().len().saturating_sub(1);
                self.selection = (self.selection + 1).min(last);
            }
            KeyCode::Char('k') => {
                self.selection = self.selection.saturating_sub(1);
            }
            KeyCode::Char('q') | KeyCode::Esc => {
                self.verdict.get_or_insert(SessionVerdict::Quit);
            }
            _ => {}
        }
        let _ = self.redraw();
    }

    /// Drives the session to a verdict: pulls keys and feed entries in
    /// turn until the key source closes or a verdict settles. The feed
    /// may lag (a live build streams as it runs); the key source is the
    /// loop's heartbeat.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when a draw fails.
    pub fn run(
        &mut self,
        feed: &mut dyn Iterator<Item = Entry>,
        keys: &mut dyn Iterator<Item = KeyEvent>,
        hooks: &mut SessionHooks<'_>,
    ) -> Result<SessionVerdict, TuiError> {
        loop {
            match keys.next() {
                Some(key) => {
                    self.on_key(key, hooks);
                    if let Some(verdict) = self.verdict {
                        return Ok(verdict);
                    }
                }
                None => {
                    return Ok(self.verdict.unwrap_or_else(|| match self.model.state() {
                        crate::model::ModelState::Done(true) => SessionVerdict::Completed,
                        crate::model::ModelState::Done(false) => SessionVerdict::Failed,
                        _ => SessionVerdict::Quit,
                    }));
                }
            }
            if let Some(entry) = feed.next() {
                self.feed(&entry)?;
                if let Some(verdict) = self.verdict {
                    return Ok(verdict);
                }
            }
        }
    }

    /// The current diagnostic-group selection.
    #[must_use]
    pub fn selection(&self) -> usize {
        self.selection
    }

    /// The settled verdict (or the derived one when no key fired).
    #[must_use]
    pub fn verdict(&self) -> SessionVerdict {
        self.verdict.unwrap_or(SessionVerdict::Quit)
    }

    /// The model the session folded so far.
    #[must_use]
    pub fn model(&self) -> &DashboardModel {
        &self.model
    }

    /// The rendered screen as text: per-line trailing-space-trimmed
    /// buffer content, newline-terminated — the byte form the goldens
    /// compare. Only on backends that implement [`BufferRead`] (the
    /// test backends; a real terminal's buffer is not observable).
    #[must_use]
    pub fn snapshot(&self) -> String
    where
        B: BufferRead,
    {
        let buffer = self.terminal.backend().buffer();
        let area = buffer.area;
        let mut lines = Vec::with_capacity(usize::from(area.height));
        for y in 0..area.height {
            let mut line = String::with_capacity(usize::from(area.width));
            for x in 0..area.width {
                line.push_str(buffer[(x, y)].symbol());
            }
            lines.push(line.trim_end().to_owned());
        }
        let mut text = lines.join("\n");
        text.push('\n');
        text
    }

    fn redraw(&mut self) -> Result<(), TuiError> {
        let model = self.model.clone();
        let selection = self.selection;
        self.terminal
            .draw(|frame| ui::draw(frame, &model, selection))
            .map_err(|error| TuiError::TerminalFailed {
                detail: error.to_string(),
            })?;
        Ok(())
    }
}
