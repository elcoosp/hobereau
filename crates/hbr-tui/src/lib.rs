//! The terminal dashboard for hobereau (HM-104): a live, accessible
//! build dashboard built on the single observability seam; also replays
//! past journals.
//!
//! The dashboard's data source is the event model itself: the same
//! `Event`/`Entry` journal the build produces feeds the ratatui UI, the
//! plain/json/ninja progress modes and the replay clock — one fold,
//! [`DashboardModel`], many renderers. The A2 fallback ("Non-TTY output
//! falls back to plain line mode without escape sequences") is the
//! [`render_plain`] path behind `--progress auto` on a non-TTY; the
//! goldens render on ratatui's `TestBackend` at 80x24 and 120x40 (A1);
//! the cancel key cancels through the scheduler cancellation path via
//! the caller-wired [`SessionHooks`] and exits with the documented
//! interrupted code (A3, [`INTERRUPTED_EXIT_CODE`]); replay mode
//! reproduces recorded timing proportionally (A4, [`replay_delays`]).
//!
//! # Example
//!
//! Fold a recorded journal and render the plain progress block:
//!
//! ```
//! use hbr_events::{BuildId, Entry, Event};
//! use hbr_tui::{render_plain, DashboardModel};
//!
//! let mut model = DashboardModel::new(BuildId::parse("demo").unwrap());
//! model.apply(&Entry::at(0, BuildId::parse("demo").unwrap(), Event::BuildStart));
//! model.apply(&Entry::at(5, BuildId::parse("demo").unwrap(), Event::Phase {
//!     phase: "compile".to_owned(),
//! }));
//! let text = render_plain(&model);
//! assert!(text.contains("hobereau build demo"));
//! assert!(!text.bytes().any(|byte| byte == 0x1b), "no escape sequences");
//! ```

#![deny(missing_docs)]

mod attach;
mod dedupe;
mod error;
mod model;
mod ratchet;
mod render;
mod replay;
mod session;
mod suggest;
mod tty;
mod ui;

pub use attach::attach_status;
pub use dedupe::{CountedDiagnostic, dedupe, dedupe_key, enforce_category_policy, render_counted};
pub use error::TuiError;
pub use model::{
    ActionStatus, ActionView, DashboardModel, DiagnosticGroup, FallbackNote, ModelState, TierStats,
};
pub use ratchet::{
    BASELINE_SCHEMA, Baseline, RatchetOutcome, check_ratchet, parse_baseline, render_baseline,
    warning_keys,
};
pub use render::{
    PROGRESS_SCHEMA, ProgressMode, choose_mode, empty_model, parse_progress_mode, render_json,
    render_ninja, render_plain,
};
pub use replay::{replay_delays, replay_entries};
pub use session::{INTERRUPTED_EXIT_CODE, Session, SessionHooks, SessionVerdict};
pub use suggest::{
    FrameworkSuggestion, SuggestionKind, TbdEntry, TbdIndex, normalize_undefined, parse_tbd,
    parse_tbd_index, render_suggestions, suggest_frameworks,
};
pub use tty::Interactive;
