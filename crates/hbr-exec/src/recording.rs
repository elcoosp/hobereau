//! The [`RecordingDriver`] decorator (HM-07): wraps any [`ToolDriver`] and
//! appends one deterministic NDJSON record per invocation — the artifact
//! behind `--print-commands` and the HM-40 argv oracles.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_diag::Diagnostic;
use hbr_fs::Digest;
use serde::Serialize;

use crate::driver::ToolDriver;
use crate::model::{ToolRequest, ToolResponse};

/// One deterministic tool-log record (HM-07 A4). Field order is the
/// declaration order (`serde_json` keeps struct order), the env map
/// serializes sorted (`BTreeMap`), the cwd renders relative to the
/// recording root, and the streams appear as length + `BLAKE3` digest. No
/// wall-clock field exists: identical request sequences produce
/// byte-identical logs (C.3: wall-clock never enters anything keyed or
/// cached).
#[derive(Serialize)]
struct ToolRecord<'a> {
    event: &'static str,
    tag: &'a str,
    argv: &'a [String],
    cwd: String,
    env: &'a BTreeMap<String, String>,
    exit: i32,
    signal: Option<i32>,
    stdout_len: usize,
    stdout_sha: String,
    stderr_len: usize,
    stderr_sha: String,
}

/// The recording decorator: appends one NDJSON line per completed
/// invocation to an in-memory log; `render` returns the whole log and
/// `write_log` persists it verbatim.
pub struct RecordingDriver {
    inner: Arc<dyn ToolDriver>,
    root: PathBuf,
    records: Mutex<Vec<String>>,
}

impl fmt::Debug for RecordingDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordingDriver")
            .field("inner", &"<dyn ToolDriver>")
            .field("root", &self.root)
            .field(
                "records",
                &self.records.lock().map(|records| records.len()).ok(),
            )
            .finish()
    }
}

impl RecordingDriver {
    /// Wraps `inner`, rendering cwds relative to `root`.
    #[must_use]
    pub fn new(inner: Arc<dyn ToolDriver>, root: impl Into<PathBuf>) -> Self {
        RecordingDriver {
            inner,
            root: root.into(),
            records: Mutex::new(Vec::new()),
        }
    }

    /// The whole log as NDJSON: one newline-terminated JSON object per
    /// invocation, deterministic byte-for-byte for identical request
    /// sequences (HM-07 A4).
    ///
    /// # Panics
    ///
    /// Never: a poisoned log lock means a panic while appending, which the
    /// snapshot copy cannot cause; recovering keeps test runners alive.
    #[must_use]
    pub fn render(&self) -> String {
        let records = self
            .records
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if records.is_empty() {
            String::new()
        } else {
            let mut rendered = records.join("\n");
            rendered.push('\n');
            rendered
        }
    }

    /// Persists the log verbatim (newline-terminated NDJSON).
    ///
    /// # Errors
    ///
    /// Any I/O error the sink reports.
    pub fn write_log(&self, path: &Path) -> io::Result<()> {
        std::fs::write(path, self.render())
    }

    /// The root-relative form of `cwd`; paths outside the root render
    /// verbatim (a documented limitation: cross-root logs are only
    /// byte-identical when every invocation runs under the root).
    fn relative_cwd(&self, cwd: &Path) -> String {
        let relative = cwd.strip_prefix(&self.root).unwrap_or(cwd);
        if relative.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            relative.display().to_string()
        }
    }

    /// The digest of one recorded stream.
    fn stream_sha(bytes: &[u8]) -> String {
        Digest::of_bytes(bytes).to_hex()
    }

    fn record(&self, req: &ToolRequest, response: &ToolResponse) {
        let record = ToolRecord {
            event: "tool_invocation",
            tag: &req.tag,
            argv: &req.argv,
            cwd: self.relative_cwd(&req.cwd),
            env: &req.env,
            exit: response.exit,
            signal: response.signal,
            stdout_len: response.stdout.len(),
            stdout_sha: Self::stream_sha(&response.stdout),
            stderr_len: response.stderr.len(),
            stderr_sha: Self::stream_sha(&response.stderr),
        };
        let line = serde_json::to_string(&record).unwrap_or_else(|error| {
            // The record holds plain strings, numbers and one BTreeMap;
            // serialization cannot fail, and a failure must not pass
            // silently (P2).
            format!("{{\"event\":\"record_serialize_failed\",\"detail\":\"{error}\"}}")
        });
        self.records
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line);
    }
}

impl ToolDriver for RecordingDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let response = self.inner.run(req)?;
        self.record(req, &response);
        Ok(response)
    }
}
