//! The interactive terminal leg (HM-104): the crossterm raw-mode and
//! alternate-screen wrapper around a crossterm-backend [`Session`] —
//! the real-TTY shape of the same dashboard the pins render on
//! `TestBackend`. Key polling runs inside the crate, so callers never
//! name a crossterm type; the injected [`SessionHooks`] keep the
//! cancel key on the caller's real cancellation path.

use std::io::{Stdout, stdout};
use std::time::Duration;

use hbr_events::Entry;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::Event as CrosstermEvent;
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use crate::error::TuiError;
use crate::model::DashboardModel;
use crate::session::{Session, SessionHooks, SessionVerdict};

/// An interactive dashboard session on the real terminal: raw mode +
/// alternate screen while open, restored by [`Interactive::finish`].
pub struct Interactive {
    session: Session<CrosstermBackend<Stdout>>,
}

impl Interactive {
    /// Opens the terminal (raw mode, alternate screen) and the session.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when raw mode or the alternate
    /// screen cannot be entered (e.g. stdout is not a TTY, `HBR-2302`)
    /// or the backend cannot open.
    pub fn open(build_id: &hbr_events::BuildId) -> Result<Self, TuiError> {
        enable_raw_mode().map_err(|error| TuiError::TerminalFailed {
            detail: format!("cannot enter raw mode: {error}"),
        })?;
        let mut term = stdout();
        if let Err(error) = execute!(term, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(TuiError::TerminalFailed {
                detail: format!("cannot enter the alternate screen: {error}"),
            });
        }
        let backend = CrosstermBackend::new(stdout());
        match Session::new(backend, build_id.clone()) {
            Ok(session) => Ok(Interactive { session }),
            Err(error) => {
                let _ = execute!(stdout(), LeaveAlternateScreen);
                let _ = disable_raw_mode();
                Err(error)
            }
        }
    }

    /// Folds one entry and redraws (the live feed).
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the draw fails.
    pub fn feed(&mut self, entry: &Entry) -> Result<(), TuiError> {
        self.session.feed(entry)
    }

    /// Replaces the whole model and redraws.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the draw fails.
    pub fn feed_model(&mut self, model: &DashboardModel) -> Result<(), TuiError> {
        self.session.feed_model(model)
    }

    /// Polls the terminal for key events for up to `timeout` and feeds
    /// every key into the session's keybindings (the cancel and
    /// retry-failed hooks are the caller's real seams). Non-key events
    /// (resizes) are ignored — the next feed redraws anyway.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when the poll or read fails.
    pub fn poll_keys(
        &mut self,
        timeout: Duration,
        hooks: &mut SessionHooks<'_>,
    ) -> Result<(), TuiError> {
        if ratatui::crossterm::event::poll(timeout).map_err(|error| TuiError::TerminalFailed {
            detail: format!("key poll failed: {error}"),
        })? {
            match ratatui::crossterm::event::read() {
                Ok(CrosstermEvent::Key(key)) => self.session.on_key(key, hooks),
                Ok(_) => {}
                Err(error) => {
                    return Err(TuiError::TerminalFailed {
                        detail: format!("key read failed: {error}"),
                    });
                }
            }
        }
        Ok(())
    }

    /// The settled verdict (or the derived one when no key fired).
    #[must_use]
    pub fn verdict(&self) -> SessionVerdict {
        self.session.verdict()
    }

    /// Leaves the alternate screen and disables raw mode — call on
    /// every exit path.
    ///
    /// # Errors
    ///
    /// [`TuiError::TerminalFailed`] when raw mode cannot be left.
    pub fn finish(self) -> Result<(), TuiError> {
        if let Err(error) = execute!(stdout(), LeaveAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(TuiError::TerminalFailed {
                detail: format!("cannot leave the alternate screen: {error}"),
            });
        }
        disable_raw_mode().map_err(|error| TuiError::TerminalFailed {
            detail: format!("cannot leave raw mode: {error}"),
        })?;
        Ok(())
    }
}
