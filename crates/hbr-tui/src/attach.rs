//! The daemon attach leg (`tui --attach`, HM-104 scope): a real
//! connect against the daemon's client seam — the same Unix-socket
//! protocol the CLI's `daemon status` rides; no mirror, no fake.

use std::path::Path;

use hbr_daemon::DaemonEnv;
use hbr_daemon::client;

use crate::error::TuiError;

/// Queries the running daemon's status through the real client seam and
/// returns the reply object the dashboard renders in the attach panel.
///
/// # Errors
///
/// [`TuiError::AttachFailed`] when the socket connect or the protocol
/// exchange fails (`HBR-2303`) — the detail names the socket.
pub fn attach_status(socket_dir: &Path, env: &DaemonEnv) -> Result<serde_json::Value, TuiError> {
    let socket_path = socket_dir.join(client::SOCKET_FILE);
    client::status(&socket_path, socket_dir, env).map_err(|error| TuiError::AttachFailed {
        detail: format!("{}: {error}", socket_path.display()),
    })
}
