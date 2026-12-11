//! The [`RecordingDriver`] decorator (HM-07): every run through the inner
//! driver appends one deterministic NDJSON line — the tool log used by
//! `--print-commands` and the HM-40 argv-conformance oracle.

use std::sync::{Arc, Mutex};

use hbr_diag::Diagnostic;
use serde_json::Map;

use crate::ToolDriver;
use crate::request::ToolRequest;
use crate::response::ToolResponse;

/// Wraps any [`ToolDriver`] and records one NDJSON line per invocation. The
/// log is deterministic (HM-07 A4): identical request sequences produce
/// byte-identical logs — no wall-clock, no durations, no pids, sorted keys
/// and sorted env maps only.
pub struct RecordingDriver {
    inner: Arc<dyn ToolDriver>,
    log: Mutex<Vec<u8>>,
}

impl RecordingDriver {
    /// Decorates `inner` with deterministic recording.
    #[must_use]
    pub fn new(inner: Arc<dyn ToolDriver>) -> Self {
        RecordingDriver {
            inner,
            log: Mutex::new(Vec::new()),
        }
    }

    /// The recorded NDJSON log so far: one JSON object per line.
    #[must_use]
    pub fn log_bytes(&self) -> Vec<u8> {
        self.lock().clone()
    }

    /// The `--print-commands` rendering (HM-55): one line per recorded
    /// invocation, the argv space-joined in record order — the commands
    /// exactly as they executed, nothing else (durations, env or streams
    /// never appear).
    #[must_use]
    pub fn argv_lines(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.lock())
            .lines()
            .filter_map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .and_then(|record| {
                        record
                            .get("argv")
                            .and_then(serde_json::Value::as_array)
                            .map(|argv| {
                                argv.iter()
                                    .filter_map(serde_json::Value::as_str)
                                    .collect::<Vec<&str>>()
                                    .join(" ")
                            })
                    })
            })
            .collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<u8>> {
        // The guard is only held for a short in-memory append; a poisoned
        // lock means a panic while holding it, which an append cannot cause
        // — recovering keeps callers alive.
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl ToolDriver for RecordingDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let outcome = self.inner.run(req);
        let record = Self::record(req, &outcome);
        let mut log = self.lock();
        log.extend_from_slice(record.as_bytes());
        log.push(b'\n');
        outcome
    }
}

impl RecordingDriver {
    /// Renders the closed, sorted record for one run. Only
    /// caller-controlled data and the exit observation appear: stdin and
    /// stream payloads are recorded by length, never by content.
    fn record(req: &ToolRequest, outcome: &Result<ToolResponse, Diagnostic>) -> String {
        let mut object = Map::new();
        object.insert(
            "argv".to_owned(),
            serde_json::Value::Array(
                req.argv
                    .iter()
                    .map(|part| serde_json::Value::String(part.clone()))
                    .collect(),
            ),
        );
        object.insert(
            "cwd".to_owned(),
            serde_json::Value::String(req.cwd.display().to_string()),
        );
        object.insert(
            "env".to_owned(),
            serde_json::Value::Object(
                req.env
                    .iter()
                    .map(|(key, value)| (key.clone(), serde_json::Value::String(value.clone())))
                    .collect(),
            ),
        );
        let (exit, signal) = match outcome {
            Ok(response) => (response.exit, response.signal),
            // The run never produced an exit observation: -1 marks that
            // without inventing a success, and no signal is claimed.
            Err(_diagnostic) => (-1, None),
        };
        object.insert("exit".to_owned(), serde_json::Value::from(exit));
        object.insert(
            "signal".to_owned(),
            signal.map_or(serde_json::Value::Null, |signal| {
                serde_json::Value::from(signal)
            }),
        );
        object.insert(
            "stdin_len".to_owned(),
            match req.stdin.as_deref() {
                Some(payload) => serde_json::Value::from(payload.len()),
                None => serde_json::Value::Null,
            },
        );
        object.insert("tag".to_owned(), serde_json::Value::String(req.tag.clone()));
        serde_json::to_string(&object).unwrap_or_else(|_| {
            // Map<string, string> and plain scalars cannot fail to
            // serialize; the fallback keeps the record lossless-shaped.
            "{\"record\":\"unserializable\"}".to_owned()
        })
    }
}
