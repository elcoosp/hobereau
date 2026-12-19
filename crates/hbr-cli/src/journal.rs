//! The journal-emitting driver wrapper (HM-30 A2: "A no-change rebuild
//! performs zero tool invocations (journal proves it)"): every tool
//! invocation observed through the §5.4 driver seam journals one
//! `tool_exec` event, so the build journal is the invocation evidence.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hbr_diag::Diagnostic;
use hbr_events::{Event, EventSink, Journal};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// Wraps any [`ToolDriver`] and journals one [`Event::ToolExec`] per
/// invocation. The argv itself never enters the event (P1 hermeticity):
/// only its BLAKE3 digest does. The wrapper is transparent about the
/// outcome — the inner response (or error) rides through unchanged.
pub struct JournalDriver {
    inner: Arc<dyn ToolDriver>,
    journal: Arc<Journal>,
    sequence: AtomicU64,
}

impl JournalDriver {
    /// Decorates `inner`: every run journals one `tool_exec` event into
    /// `journal`.
    #[must_use]
    pub fn new(inner: Arc<dyn ToolDriver>, journal: Arc<Journal>) -> Self {
        JournalDriver {
            inner,
            journal,
            sequence: AtomicU64::new(0),
        }
    }

    /// The argv digest the events carry: BLAKE3 over the `\0`-joined argv
    /// (P1: the argv bytes never enter the event, only their digest).
    fn argv_digest(req: &ToolRequest) -> String {
        blake3::hash(req.argv.join("\0").as_bytes())
            .to_hex()
            .to_string()
    }
}

impl ToolDriver for JournalDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let outcome = self.inner.run(req);
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        self.journal.emit(Event::ToolExec {
            action_id: format!("tool/{sequence}"),
            argv_digest: Self::argv_digest(req),
            exit: outcome.as_ref().map_or(-1, |response| response.exit),
            dur_ms: outcome.as_ref().map_or(0, |response| {
                response.dur.as_millis().try_into().unwrap_or(u64::MAX)
            }),
            maxrss_kb: None,
        });
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_events::BuildId;
    use hbr_exec::ToolResponse;

    /// A driver that counts invocations and returns a fixed response.
    struct CountingDriver(std::sync::atomic::AtomicU64);

    impl ToolDriver for CountingDriver {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(ToolResponse::plain(0, Vec::new(), Vec::new()))
        }
    }

    #[test]
    fn every_invocation_journals_one_tool_exec_event() {
        let dir = std::env::temp_dir().join(format!("hbr-cli-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("journal dir");
        let build_id = BuildId::now();
        let journal = Arc::new(Journal::open(&dir, &build_id).expect("journal opens"));
        let journal_path = journal.path().to_path_buf();
        let base: Arc<dyn ToolDriver> = Arc::new(CountingDriver(AtomicU64::new(0)));
        let driver = JournalDriver::new(Arc::clone(&base), Arc::clone(&journal));
        let request = ToolRequest {
            argv: vec!["swiftc".to_owned(), "-o".to_owned(), "a.o".to_owned()],
            ..ToolRequest::default()
        };
        let response = driver
            .run(&request)
            .expect("the inner driver's response rides through");
        assert_eq!(response.exit, 0);
        // The journal drains on the last Arc drop; the driver holds one
        // clone, so both go before the read.
        drop(driver);
        drop(journal);
        let events = hbr_events::JournalReader::read_all(&journal_path).expect("read");
        let tool_execs: Vec<&hbr_events::Entry> = events
            .iter()
            .filter(|entry| {
                entry
                    .to_map()
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    == Some("tool_exec")
            })
            .collect();
        assert_eq!(tool_execs.len(), 1, "one invocation, one tool_exec event");
        let map = tool_execs[0].to_map();
        assert_eq!(map["exit"], 0, "the observed exit rides the event");
        assert_eq!(
            map["argv_digest"],
            blake3::hash("swiftc\0-o\0a.o".as_bytes())
                .to_hex()
                .to_string(),
            "the event carries the argv digest, never the argv (P1)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
