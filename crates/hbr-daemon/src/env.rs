//! The daemon's `HBR_*` environment knobs (A.11 env layer, additive):
//! parsed once into [`DaemonEnv`] on both the client and the serve side so
//! the two halves always agree on the socket dir, the idle budget and the
//! protocol version. Never persisted, never keyed — runtime knobs only.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::proto::PROTO_VERSION;

/// The daemon's runtime knobs, read from the `HBR_*` env layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonEnv {
    /// `HBR_DAEMON_SOCKET_DIR`: an explicit runtime directory override.
    /// `None` resolves to `<repo-root>/.hobereau/daemon` on both sides.
    pub socket_dir: Option<PathBuf>,
    /// `HBR_DAEMON_IDLE_SECS`: the idle-exit budget (A3). Default 300 s.
    pub idle_secs: u64,
    /// `HBR_DAEMON_PROTOCOL_VERSION`: the protocol version THIS process
    /// speaks. Default [`PROTO_VERSION`]; the A4 test spawns a stale peer
    /// through the same public knob an operator would use to pin a
    /// rollback.
    pub protocol_version: u16,
    /// `HBR_NO_DAEMON`: the client skips the daemon consult entirely (the
    /// identical in-process build of A1; also the guard that keeps the
    /// daemon-hosted child from consulting the daemon again).
    pub no_daemon: bool,
    /// `HBR_DAEMON_INTERNAL_SERVE=1`: the CLI's main runs the serve loop
    /// instead of dispatching commands.
    pub serve: bool,
    /// `HBR_DAEMON_MEMORY_CAP`: the warm-state compaction budget in bytes.
    /// Default 256 MiB.
    pub memory_cap_bytes: u64,
    /// `HBR_NO_FAST_PATH=1`: the paranoid bypass (HM-58 A1 risk
    /// mitigation) — the daemon skips the warm no-change fast path and
    /// always re-validates plus re-hosts the build child, the cold-CLI
    /// equivalent of `HBR_NO_DAEMON`. An operator pins this to audit a
    /// suspected stale up-to-date; the fingerprint is never trusted.
    pub no_fast_path: bool,
}

impl Default for DaemonEnv {
    fn default() -> Self {
        DaemonEnv {
            socket_dir: None,
            idle_secs: 300,
            protocol_version: PROTO_VERSION,
            no_daemon: false,
            serve: false,
            memory_cap_bytes: 256 * 1024 * 1024,
            no_fast_path: false,
        }
    }
}

impl DaemonEnv {
    /// Parses the knobs out of `env` (the map the CLI captures; the serve
    /// binary passes its own process env). Unset or unparsable knobs fall
    /// back to the defaults — a knob never aborts a build.
    #[must_use]
    pub fn from_map(env: &BTreeMap<String, String>) -> Self {
        let mut knobs = DaemonEnv::default();
        if let Some(dir) = env.get("HBR_DAEMON_SOCKET_DIR")
            && !dir.trim().is_empty()
        {
            knobs.socket_dir = Some(PathBuf::from(dir));
        }
        if let Some(raw) = env.get("HBR_DAEMON_IDLE_SECS")
            && let Ok(secs) = raw.trim().parse::<u64>()
        {
            knobs.idle_secs = secs;
        }
        if let Some(raw) = env.get("HBR_DAEMON_PROTOCOL_VERSION")
            && let Ok(version) = raw.trim().parse::<u16>()
        {
            knobs.protocol_version = version;
        }
        if let Some(raw) = env.get("HBR_DAEMON_MEMORY_CAP")
            && let Ok(bytes) = raw.trim().parse::<u64>()
        {
            knobs.memory_cap_bytes = bytes;
        }
        knobs.no_daemon = env
            .get("HBR_NO_DAEMON")
            .is_some_and(|value| value == "1" || value == "true");
        knobs.serve = env
            .get("HBR_DAEMON_INTERNAL_SERVE")
            .is_some_and(|value| value == "1");
        knobs.no_fast_path = env
            .get("HBR_NO_FAST_PATH")
            .is_some_and(|value| value == "1" || value == "true");
        knobs
    }

    /// The process-env form (the serve binary's entry).
    #[must_use]
    pub fn from_process() -> Self {
        let env: BTreeMap<String, String> = std::env::vars().collect();
        DaemonEnv::from_map(&env)
    }

    /// The socket path for a repo root: the explicit override when set,
    /// else `<root>/.hobereau/daemon/daemon.sock`. Both the client and the
    /// serve loop resolve through this fn, so the two halves agree.
    #[must_use]
    pub fn socket_dir_for(&self, root: &std::path::Path) -> PathBuf {
        match &self.socket_dir {
            Some(dir) => dir.clone(),
            None => root.join(".hobereau").join("daemon"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults hold when no knob is set.
    #[test]
    fn defaults() {
        let env = DaemonEnv::from_map(&BTreeMap::new());
        assert_eq!(env.idle_secs, 300);
        assert_eq!(env.protocol_version, PROTO_VERSION);
        assert!(env.socket_dir.is_none());
        assert!(!env.no_daemon);
        assert!(!env.serve);
        assert!(!env.no_fast_path);
        assert_eq!(env.memory_cap_bytes, 256 * 1024 * 1024);
    }

    /// Every knob parses from its documented variable.
    #[test]
    fn knobs_parse() {
        let env = DaemonEnv::from_map(&BTreeMap::from([
            (
                "HBR_DAEMON_SOCKET_DIR".to_owned(),
                "/tmp/daemon-test".to_owned(),
            ),
            ("HBR_DAEMON_IDLE_SECS".to_owned(), "7".to_owned()),
            ("HBR_DAEMON_PROTOCOL_VERSION".to_owned(), "0".to_owned()),
            ("HBR_DAEMON_MEMORY_CAP".to_owned(), "1024".to_owned()),
            ("HBR_NO_DAEMON".to_owned(), "1".to_owned()),
            ("HBR_DAEMON_INTERNAL_SERVE".to_owned(), "1".to_owned()),
            ("HBR_NO_FAST_PATH".to_owned(), "1".to_owned()),
        ]));
        assert_eq!(env.socket_dir, Some(PathBuf::from("/tmp/daemon-test")));
        assert_eq!(env.idle_secs, 7);
        assert_eq!(env.protocol_version, 0);
        assert_eq!(env.memory_cap_bytes, 1024);
        assert!(env.no_daemon);
        assert!(env.serve);
        assert!(env.no_fast_path);
    }

    /// An unparsable knob falls back to the default instead of failing.
    #[test]
    fn unparsable_knob_is_default() {
        let env = DaemonEnv::from_map(&BTreeMap::from([(
            "HBR_DAEMON_IDLE_SECS".to_owned(),
            "not-a-number".to_owned(),
        )]));
        assert_eq!(env.idle_secs, 300);
    }

    /// The socket dir resolution: the override wins, else the repo root's
    /// `.hobereau/daemon`.
    #[test]
    fn socket_dir_resolution() {
        let root = std::path::Path::new("/repo");
        assert_eq!(
            DaemonEnv::default().socket_dir_for(root),
            root.join(".hobereau").join("daemon")
        );
        let override_env = DaemonEnv {
            socket_dir: Some(PathBuf::from("/explicit")),
            ..DaemonEnv::default()
        };
        assert_eq!(
            override_env.socket_dir_for(root),
            PathBuf::from("/explicit")
        );
    }
}
