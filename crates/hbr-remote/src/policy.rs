//! The cache policy (HM-98 scope: "Modes read|write|readwrite|off;
//! CI-ref-aware write gating"): the decision layer that runs BEFORE any
//! wire work, so a refused direction issues no RPC at all. The mode is
//! the operator's posture (a read-only CI consumer, a write-through
//! producer, a full peer, a detached build); the write gate is the
//! CI-ref allow list that keeps shared-cache uploads to the refs the
//! operator trusts (writes from unreviewed branches never poison the
//! pool for everyone else).

use std::fmt;

/// The cache mode: which directions of the remote exchange are on.
///
/// - [`CacheMode::Read`]: fetches consult the remote tier, pushes refuse.
/// - [`CacheMode::Write`]: pushes flow, fetches never consult the remote
///   tier (write-through only).
/// - [`CacheMode::ReadWrite`]: the full peer (the HM-97 default posture).
/// - [`CacheMode::Off`]: nothing crosses the wire in either direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheMode {
    /// Fetches only.
    Read,
    /// Pushes only (write-through).
    Write,
    /// The full peer: fetches and pushes.
    ReadWrite,
    /// The remote tier is detached entirely.
    Off,
}

impl CacheMode {
    /// Whether fetches may consult the remote tier.
    #[must_use]
    pub const fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    /// Whether pushes may reach the remote tier.
    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

impl fmt::Display for CacheMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CacheMode {
    /// The CLI-facing vocabulary string (`read|write|readwrite|off`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "readwrite",
            Self::Off => "off",
        }
    }
}

/// The mode vocabulary parses the CLI-facing strings.
impl std::str::FromStr for CacheMode {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            "readwrite" => Ok(Self::ReadWrite),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "unknown cache mode {other:?}: the vocabulary is read|write|readwrite|off"
            )),
        }
    }
}

/// The CI-ref-aware write gate: writes are allowed only from the refs on
/// the allow list. A pattern matches exactly, or as a prefix when it
/// ends in `*` (`refs/tags/v*` admits every version tag). Refusals are
/// deny-by-default: a configured gate with no matching ref admits
/// nothing.
///
/// The gate is *permissive* when constructed without patterns — no gate
/// is configured and every ref writes (the HM-97 posture, kept for the
/// existing callers).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteGate {
    patterns: Vec<String>,
}

impl WriteGate {
    /// The unconfigured gate: every ref writes.
    #[must_use]
    pub fn permissive() -> Self {
        Self::default()
    }

    /// A restrictive gate from the allow-list patterns (the configured
    /// CI-ref list).
    #[must_use]
    pub fn from_patterns<I, S>(patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            patterns: patterns.into_iter().map(Into::into).collect(),
        }
    }

    /// Whether no gate is configured (every ref writes).
    #[must_use]
    pub fn is_permissive(&self) -> bool {
        self.patterns.is_empty()
    }

    /// Whether `ci_ref` (the CI's branch or tag ref, `refs/heads/main`
    /// shape) may write. A permissive gate admits everything; a
    /// configured gate matches exactly or by trailing-`*` prefix.
    #[must_use]
    pub fn allows(&self, ci_ref: &str) -> bool {
        if self.is_permissive() {
            return true;
        }
        self.patterns
            .iter()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(prefix) => ci_ref.starts_with(prefix),
                None => ci_ref == pattern.as_str(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mode matrix: which direction each mode admits.
    #[test]
    fn the_mode_matrix() {
        assert!(CacheMode::Read.reads() && !CacheMode::Read.writes());
        assert!(!CacheMode::Write.reads() && CacheMode::Write.writes());
        assert!(CacheMode::ReadWrite.reads() && CacheMode::ReadWrite.writes());
        assert!(!CacheMode::Off.reads() && !CacheMode::Off.writes());
    }

    /// The gate: exact matches, trailing-`*` globs, deny-by-default, and
    /// the permissive posture.
    #[test]
    fn the_gate_matches_by_ref() {
        let gate = WriteGate::from_patterns(["refs/heads/main", "refs/tags/v*"]);
        assert!(gate.allows("refs/heads/main"));
        assert!(gate.allows("refs/tags/v0.7.0"));
        assert!(!gate.allows("refs/heads/feature"));
        assert!(!gate.allows("refs/tags/release-1"));
        assert!(!WriteGate::from_patterns(["refs/heads/main"]).allows("refs/heads/dev"));
        assert!(WriteGate::permissive().allows("refs/heads/anything"));
        assert!(WriteGate::permissive().is_permissive());
        assert!(!gate.is_permissive());
    }
}
