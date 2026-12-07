//! The [`BuildId`]: a journal-file-safe, time-sortable build identity.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::EventsError;

/// The identity of one build: the journal file name stem
/// (`<cache>/journals/<build-id>.ndjson`) and the correlation key every
/// entry carries.
///
/// Two constructors with different contracts:
///
/// - [`BuildId::now`] generates a time-sortable id — lexicographic order is
///   chronological order — from the wall-clock millisecond (hex, 12 digits)
///   plus a process counter and the pid. This is the one place the wall
///   clock is allowed besides `ts_ms` (HM-11 scope: "wall clock only in ts
///   and id, never in keys"): build ids are observational journal names,
///   never cache keys.
/// - [`BuildId::parse`] validates a caller-chosen id (a test fixture id,
///   a recorded replay id).
///
/// The charset is `a-z`, `0-9`, `-` and `_` with a length of 1..=64: the
/// id becomes a file name, so path separators and dots are refused
/// ([`EventsError::BuildIdInvalid`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildId(String);

impl BuildId {
    /// Validates and wraps a caller-chosen id.
    ///
    /// # Errors
    ///
    /// [`EventsError::BuildIdInvalid`] when the id is empty, longer than 64
    /// characters, or contains a character outside `a-z0-9-_`.
    pub fn parse(text: &str) -> Result<Self, EventsError> {
        if text.is_empty() {
            return Err(EventsError::BuildIdInvalid {
                detail: "the id must not be empty".to_owned(),
            });
        }
        if text.len() > 64 {
            return Err(EventsError::BuildIdInvalid {
                detail: format!(
                    "the id is {} characters; at most 64 are allowed",
                    text.len()
                ),
            });
        }
        if let Some(position) = text
            .char_indices()
            .find(|(_, ch)| {
                !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == '-' || *ch == '_')
            })
            .map(|(position, _)| position)
        {
            return Err(EventsError::BuildIdInvalid {
                detail: format!("character at byte {position} is outside a-z, 0-9, '-' and '_'"),
            });
        }
        Ok(BuildId(text.to_owned()))
    }

    /// Generates a time-sortable id from the current wall clock: 12 hex
    /// digits of unix milliseconds, then a 4-digit process-local counter,
    /// then a 4-digit pid fragment. Ids generated in the same millisecond
    /// still sort by the counter; ids across processes sort within the
    /// pid fragment space.
    #[must_use]
    pub fn now() -> Self {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xffff;
        let pid = std::process::id() & 0xffff;
        BuildId(format!("{millis:012x}{counter:04x}{pid:04x}"))
    }

    /// The id text (journal-file-safe by construction).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Serializes as the plain id text so journal entries keep their compact
/// wire shape.
impl Serialize for BuildId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

/// Deserializes through [`BuildId::parse`], so a corrupted id is a hard
/// read error instead of a silent pass-through.
impl<'de> Deserialize<'de> for BuildId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        BuildId::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_time_sortable_and_charset_safe() {
        let first = BuildId::now();
        let second = BuildId::now();
        assert!(
            first.as_str().len() == 20,
            "12 hex millis + 4 hex counter + 4 hex pid"
        );
        assert!(first <= second, "later ids sort no earlier");
        for ch in first.as_str().chars() {
            assert!(ch.is_ascii_hexdigit(), "{ch} must be hex");
        }
    }

    #[test]
    fn parse_enforces_the_journal_file_safe_charset() {
        assert_eq!(
            BuildId::parse("diamond-build").expect("valid").as_str(),
            "diamond-build"
        );
        for bad in ["", "UPPER", "a/b", "a.b", "../escape", "a b", "a\\b"] {
            let error = BuildId::parse(bad).expect_err(bad);
            assert_eq!(error.diagnostic().code().to_string(), "HBR-1105");
        }
        let long = "a".repeat(65);
        assert!(BuildId::parse(&long).is_err(), "65 chars must be refused");
        let max = "a".repeat(64);
        assert!(BuildId::parse(&max).is_ok(), "64 chars are allowed");
    }
}
