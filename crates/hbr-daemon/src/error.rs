//! The typed daemon errors, mapped into the registry's `HBR-18xx` block
//! (HM-56): every refusal is a stable diagnostic, never a bare `io::Error`.

use std::path::PathBuf;

use hbr_diag::codes::{
    DAEMON_DAEMON_BUILD_HOST_FAILED, DAEMON_DAEMON_FRAME_INVALID, DAEMON_DAEMON_LOCK_HELD,
    DAEMON_DAEMON_PEER_REFUSED, DAEMON_DAEMON_PROTOCOL_MISMATCH, DAEMON_DAEMON_SPAWN_FAILED,
    DAEMON_DAEMON_STATE_INVALID, DAEMON_DAEMON_UNAVAILABLE, DAEMON_DAEMON_WATCH_FAILED,
    DAEMON_DAEMON_WATCH_OVERFLOW,
};
use hbr_diag::{Code, Diagnostic};

use crate::proto::PROTO_VERSION;

/// The typed daemon error (HM-56 deliverable): every variant maps to its
/// registry diagnostic via [`DaemonError::diagnostic`].
#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// The client and server disagree on [`crate::proto::PROTO_VERSION`]
    /// after the (re)start attempts — the client falls back in-process.
    #[error("daemon protocol mismatch: client {client_version}, server {server_version}")]
    ProtocolMismatch {
        /// The client's protocol version.
        client_version: u16,
        /// The server's protocol version.
        server_version: u16,
    },
    /// Another process holds the single-instance lock (`HBR-1802`).
    #[error("another daemon instance holds the single-instance lock: {detail}")]
    LockHeld {
        /// What the lock attempt observed.
        detail: String,
    },
    /// A socket peer is not the daemon's owner uid (`HBR-1803`).
    #[error("connection refused: peer uid {peer_uid} is not the daemon owner uid {owner_uid}")]
    PeerRefused {
        /// The connecting peer's uid.
        peer_uid: u32,
        /// The daemon owner's uid.
        owner_uid: u32,
    },
    /// A length-prefixed frame failed to decode, overshot the cap or
    /// violated the handshake order (`HBR-1804`).
    #[error("protocol frame invalid: {detail}")]
    FrameInvalid {
        /// What exactly failed.
        detail: String,
    },
    /// The auto-spawn of the daemon binary failed (`HBR-1805`); the client
    /// falls back to identical in-process execution.
    #[error("daemon spawn failed: {detail}")]
    SpawnFailed {
        /// What exactly failed.
        detail: String,
    },
    /// The daemon-hosted build could not be started or observed
    /// (`HBR-1806`).
    #[error("daemon build host failed: {detail}")]
    BuildHostFailed {
        /// What exactly failed.
        detail: String,
    },
    /// The warm state could not be re-validated (`HBR-1807`); the state is
    /// only a cache, so this never fails a build — it invalidates.
    #[error("daemon warm state invalid: {detail}")]
    StateInvalid {
        /// What exactly failed.
        detail: String,
    },
    /// The daemon socket is unreachable after the spawn attempt
    /// (`HBR-1808`).
    #[error("daemon unavailable: {detail}")]
    Unavailable {
        /// What exactly was attempted.
        detail: String,
    },
    /// The runtime directory could not be prepared (create/chmod failed).
    #[error("daemon runtime dir {path} is unusable: {detail}")]
    RuntimeDir {
        /// The offending path.
        path: PathBuf,
        /// The OS report.
        detail: String,
    },
    /// An unexpected IO failure on the socket or files.
    #[error("daemon io failed: {0}")]
    Io(#[from] std::io::Error),
    /// The file watcher could not start or stalled (`HBR-1810`, HM-57). The
    /// client falls back to the in-process build; the watch loop stops.
    #[error("daemon watch failed: {detail}")]
    WatchFailed {
        /// What exactly failed.
        detail: String,
    },
}

impl DaemonError {
    /// The registry diagnostic for this error (A.10: stable codes, the
    /// remediation never names an absolute path).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::ProtocolMismatch {
                client_version,
                server_version,
            } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_PROTOCOL_MISMATCH),
                format!(
                    "daemon protocol version mismatch: client {client_version}, server {server_version}"
                ),
                "stop the stale daemon and let the client restart it transparently",
            ),
            Self::LockHeld { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_LOCK_HELD),
                format!("another daemon instance holds the single-instance lock: {detail}"),
                "use the running instance (status) or stop it before starting a new one",
            ),
            Self::PeerRefused {
                peer_uid,
                owner_uid,
            } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_PEER_REFUSED),
                format!(
                    "connection refused: peer uid {peer_uid} is not the daemon owner uid {owner_uid}"
                ),
                "connect as the user that owns the runtime directory",
            ),
            Self::FrameInvalid { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_FRAME_INVALID),
                format!("protocol frame invalid: {detail}"),
                format!(
                    "speak protocol v{PROTO_VERSION}: one length-prefixed frame per message within the size cap"
                ),
            ),
            Self::SpawnFailed { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_SPAWN_FAILED),
                format!("daemon spawn failed: {detail}"),
                "run the build in-process; the client falls back automatically",
            ),
            Self::BuildHostFailed { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_BUILD_HOST_FAILED),
                format!("daemon build host failed: {detail}"),
                "re-run the build in-process with the no-daemon flag",
            ),
            Self::StateInvalid { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_STATE_INVALID),
                format!("daemon warm state invalid: {detail}"),
                "re-validate against disk; the state is only a cache",
            ),
            Self::Unavailable { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_UNAVAILABLE),
                format!("daemon unavailable: {detail}"),
                "check the runtime directory or run the build in-process",
            ),
            Self::RuntimeDir { path, detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_UNAVAILABLE),
                format!("daemon runtime dir is unusable: {detail}"),
                "fix the runtime directory permissions; the daemon never widens a 0700 dir",
            )
            .with_context("path", path.display().to_string()),
            Self::Io(error) => Diagnostic::new(
                Code::new(DAEMON_DAEMON_UNAVAILABLE),
                format!("daemon io failed: {error}"),
                "check the runtime directory and retry",
            ),
            Self::WatchFailed { detail } => Diagnostic::new(
                Code::new(DAEMON_DAEMON_WATCH_FAILED),
                format!("watcher could not watch the repo: {detail}"),
                "raise the kernel inotify watch limit, or run the build without --watch",
            ),
        }
    }
}

/// The overflow / dropped-event diagnostic (HM-57 A1, `HBR-1809`). This is
/// a signal, not a refusal: the watcher forces a full stat revalidation
/// and never serves a stale build. The serve loop logs it through the
/// lifecycle ring so `daemon logs` shows the rescan.
#[must_use]
pub fn watch_overflow_diagnostic() -> Diagnostic {
    Diagnostic::new(
        Code::new(DAEMON_DAEMON_WATCH_OVERFLOW),
        "watcher overflow or dropped events: a full stat revalidation is forced, never a stale build"
            .to_owned(),
        "the watcher revalidates against disk automatically; no action needed unless the build is slow",
    )
}
