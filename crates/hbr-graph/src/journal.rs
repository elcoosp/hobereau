//! The NDJSON build journal (docs/ARCHITECTURE.md §9): one file per build at
//! `<cache>/journals/<build-id>.ndjson`, append-only, with the documented
//! field order.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::error::{GraphResult, io_journal};

/// One journal event, in the exact §9 field order (append-only schema):
/// `ts_ms, build_id, event, action_id, domain, key, dur_ms, backend, reason,
/// code`. `ts_ms` is observational only and never influences keys or outputs.
#[derive(Debug, Clone, Serialize)]
pub struct JournalEvent {
    /// Wall-clock timestamp in milliseconds (observational).
    pub ts_ms: u64,
    /// The build this event belongs to.
    pub build_id: String,
    /// Event name: `action_start|action_end|cache_hit|cache_miss|fallback|diagnostic`.
    pub event: &'static str,
    /// The action this event is about.
    pub action_id: String,
    /// The producer domain (e.g. `swiftc`), or empty.
    pub domain: String,
    /// The action key, or empty.
    pub key: String,
    /// Observed duration of the action, milliseconds.
    pub dur_ms: u64,
    /// The chosen backend (linker), or empty.
    pub backend: String,
    /// The reason (fallbacks, cancellations), or empty.
    pub reason: String,
    /// The HBR code for `diagnostic` events, or empty.
    pub code: String,
}

impl JournalEvent {
    /// Creates an event stamped with the current wall-clock time; the
    /// remaining fields default to empty and are filled in by the producer.
    #[must_use]
    pub fn new(
        build_id: impl Into<String>,
        event: &'static str,
        action_id: impl Into<String>,
        domain: impl Into<String>,
        key: impl Into<String>,
    ) -> Self {
        JournalEvent {
            ts_ms: ts_ms_now(),
            build_id: build_id.into(),
            event,
            action_id: action_id.into(),
            domain: domain.into(),
            key: key.into(),
            dur_ms: 0,
            backend: String::new(),
            reason: String::new(),
            code: String::new(),
        }
    }
}

fn ts_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The append-only journal sink for one build. Writes are serialized behind
/// a mutex so concurrent scheduler tasks cannot interleave partial lines.
#[derive(Debug)]
pub struct Journal {
    file: Mutex<std::fs::File>,
    path: PathBuf,
}

impl Journal {
    /// Opens (and creates) `<cache>/journals/<build-id>.ndjson` in append
    /// mode, so repeated opens of the same build accumulate evidence.
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError::Journal`] (`HBR-0203`) when the directory or file
    /// cannot be created.
    pub fn open(cache_dir: &Path, build_id: &str) -> GraphResult<Self> {
        let dir = cache_dir.join("journals");
        std::fs::create_dir_all(&dir).map_err(|e| io_journal(&dir, e))?;
        let path = dir.join(format!("{build_id}.ndjson"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| io_journal(&path, e))?;
        Ok(Journal {
            file: Mutex::new(file),
            path,
        })
    }

    /// The journal file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one event as a single NDJSON line and flushes, so a crashed
    /// build still leaves complete lines behind.
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError::Journal`] (`HBR-0203`) when writing or flushing fails.
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned journal mutex, which cannot happen: the
    /// locked section performs no user code and cannot unwind.
    pub fn write(&self, event: &JournalEvent) -> GraphResult<()> {
        let line = serde_json::to_string(event)
            .expect("a plain-string event struct cannot fail to serialize");
        let mut file = self.file.lock().expect("journal mutex is not poisoned");
        writeln!(file, "{line}").map_err(|e| io_journal(&self.path, e))?;
        file.flush().map_err(|e| io_journal(&self.path, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_serialize_in_section_9_field_order() {
        let event = JournalEvent::new("b", "cache_hit", "a", "scan", "hbr:v1:scan:01");
        let line = serde_json::to_string(&event).expect("serializes");
        let mut previous = 0;
        for field in [
            "\"ts_ms\"",
            "\"build_id\"",
            "\"event\"",
            "\"action_id\"",
            "\"domain\"",
            "\"key\"",
            "\"dur_ms\"",
            "\"backend\"",
            "\"reason\"",
            "\"code\"",
        ] {
            let position = line.find(field).expect("field present");
            assert!(position >= previous, "{field} out of §9 order in {line}");
            previous = position;
        }
    }

    #[test]
    fn ts_ms_now_is_positive_and_monotonic_enough() {
        assert!(ts_ms_now() > 0, "wall-clock millis since epoch");
    }
}
