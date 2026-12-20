//! The resident daemon crate (HM-56, ADR-0009): a per-repo `hobereaud`
//! that keeps graph, stat cache, toolchain probe and parsed state warm,
//! with disk as the source of truth (P4).
//!
//! # The surface
//!
//! - [`proto`] — protocol v1: length-prefixed serde frames, the
//!   [`proto::PROTO_VERSION`] handshake and the request/response/event
//!   frame set.
//! - [`runtime`] — the 0700 socket directory (A2), the single-instance
//!   flock (A3) and the per-connection peer credential check (A2).
//! - [`server`] — the serve loop: bind, lock, accept, dispatch, host
//!   builds through the `hbr-exec` streaming spawn seam, exit idle or on
//!   `Stop` with the socket and lock removed (A3).
//! - [`client`] — the client half: connect, auto-spawn (HM-56 "auto-spawn
//!   by CLI"), the A4 transparent restart on a version mismatch, the build
//!   exchange with its live `Output` stream, and `status | stop | logs`.
//! - [`state`] — the warm per-repo state map with the memory cap and LRU
//!   compaction.
//! - [mod@env] — the `HBR_*` knobs both halves share.
//!
//! # The A1 contract
//!
//! A CLI invocation with a compatible daemon performs the build in the
//! daemon: the daemon re-validates its warm state, spawns the build child
//! (the same binary, the client's argv tail and env, the no-daemon guard)
//! through the streaming spawn seam and streams the child's stderr live.
//! With a missing or incompatible daemon the client performs the identical
//! build in-process — the built tree and the stdout bytes are
//! byte-identical (pinned by `tests/hm56_pins.rs` in `hbr-cli`).
//!
//! # The A.5 DAG note
//!
//! The ARCHITECTURE row `hbr-daemon <- diag, graph, model, events`
//! undershoots the milestone's own nouns: the stat cache rides `hbr-fs`,
//! the toolchain probe rides `hbr-toolchain`, and both the probe driver
//! and the HM-07 spawn firewall put the spawn seams in `hbr-exec`. The
//! dependency set is the milestone's noun set; the delta is reported in
//! the PR Drift section (C.8), never silently reconciled.

#![deny(missing_docs)]

pub mod chaos;
pub mod client;
pub mod cold_path;
pub mod env;
pub mod error;
pub mod fingerprint;
pub mod proto;
pub mod runtime;
pub mod server;
pub mod state;
pub mod watch;

pub use chaos::{
    KillChaosReport, WatchChaosReport, WatchFault, kill_daemon_mid_session, run_chaos_watch,
    seeded_watch_schedule,
};
pub use client::{BuildOutcome, spawn_binary};
pub use cold_path::{ColdFastPath, ColdVerdict};
pub use env::DaemonEnv;
pub use error::{DaemonError, watch_overflow_diagnostic};
pub use fingerprint::{BuildFingerprint, EnvWhitelist, FastPathVerdict, FingerprintInput};
pub use proto::{BuildRequest, ClientFrame, PROTO_VERSION, ServerFrame};
pub use runtime::stale_files;
pub use server::{DaemonConfig, serve};
pub use watch::{
    Clock, DEFAULT_DEBOUNCE, DEFAULT_FLOOD_THRESHOLD, EventSource, FakeClock, FakeEventSource,
    Invalidation, RealClock, Watcher,
};

use std::collections::BTreeMap;

/// The serve-mode entry the `hobereaud` binary and the CLI's env hook both
/// use: resolve the config from `env` (the caller's captured map) and run
/// the serve loop. The repo root is the caller's working directory.
///
/// # Errors
///
/// Propagates the serve-loop failure (`HBR-1802` for a second instance,
/// runtime-dir failures, IO) — the caller prints and exits non-zero.
pub fn serve_from_env(env: &BTreeMap<String, String>) -> Result<i32, DaemonError> {
    let knobs = DaemonEnv::from_map(env);
    let root = std::env::current_dir()?;
    let config = DaemonConfig::from_env(&knobs, &root);
    serve(knobs, &config)
}
