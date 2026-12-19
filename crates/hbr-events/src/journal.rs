//! The NDJSON journal (HM-11): one file per build at
//! `<cache>/journals/<build-id>.ndjson`, append-only, versioned envelope,
//! fed through a cheap MPSC channel so `emit` never blocks on disk.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::build_id::BuildId;
use crate::error::{EventsError, EventsResult};
use crate::event::Event;
use crate::sink::EventSink;

/// The journal envelope schema version. Append-only contract: fields are
/// added over time, existing fields never change meaning, and a reader
/// refuses entries whose `schema` it does not know
/// ([`EventsError::JournalInvalidLine`]).
pub const JOURNAL_SCHEMA: u32 = 1;

/// The envelope keys the reader strips before decoding the event payload.
const ENVELOPE_KEYS: [&str; 3] = ["schema", "ts_ms", "build_id"];

/// One journaled event: the versioned envelope (schema, observational
/// wall-clock stamp, build id) plus the typed event. `ts_ms` is stamped at
/// emit time and never influences keys or outputs — it exists for traces
/// and replay ordering only.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The journal envelope schema version (see [`JOURNAL_SCHEMA`]).
    pub schema: u32,
    /// Wall-clock stamp in milliseconds since the unix epoch (observational).
    pub ts_ms: u64,
    /// The build this entry belongs to.
    pub build_id: BuildId,
    /// The typed event payload (unknown kinds ride in
    /// [`Event::Extension`]).
    pub event: Event,
}

impl Entry {
    /// Stamps an event with the current wall clock.
    #[must_use]
    pub fn new(build_id: BuildId, event: Event) -> Self {
        Entry {
            schema: JOURNAL_SCHEMA,
            ts_ms: ts_ms_now(),
            build_id,
            event,
        }
    }

    /// Builds an entry with an explicit stamp — the deterministic
    /// constructor for goldens, replays and tests.
    #[must_use]
    pub fn at(ts_ms: u64, build_id: BuildId, event: Event) -> Self {
        Entry {
            schema: JOURNAL_SCHEMA,
            ts_ms,
            build_id,
            event,
        }
    }

    /// Renders the entry as the tagged JSON map: envelope keys, then the
    /// event's kind tag and fields. `serde_json::Map` serializes in sorted
    /// key order, so the wire form is golden-stable.
    #[must_use]
    pub fn to_map(&self) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("schema".to_owned(), Value::from(self.schema));
        map.insert("ts_ms".to_owned(), Value::from(self.ts_ms));
        map.insert("build_id".to_owned(), Value::from(self.build_id.as_str()));
        for (key, value) in self.event.to_map() {
            map.insert(key, value);
        }
        map
    }

    /// Builds an entry from its JSON map. Envelope problems
    /// (missing/unsupported schema, missing stamp or build id) are
    /// [`EventsError::JournalInvalidLine`]; payload problems are
    /// [`EventsError::EventInvalid`]. Unknown event kinds and unknown
    /// fields are preserved per the tolerant-reader contract (A2) — see
    /// [`Event::try_from_map`].
    ///
    /// # Errors
    ///
    /// See above.
    pub fn try_from_map(map: &Map<String, Value>) -> Result<Self, EventsError> {
        let schema = map.get("schema").and_then(Value::as_u64).ok_or_else(|| {
            EventsError::JournalInvalidLine {
                detail: "missing or non-integer schema field".to_owned(),
            }
        })?;
        let schema = u32::try_from(schema).map_err(|_| EventsError::JournalInvalidLine {
            detail: format!("schema version {schema} is out of range"),
        })?;
        if schema != JOURNAL_SCHEMA {
            return Err(EventsError::JournalInvalidLine {
                detail: format!("unsupported journal schema version {schema}"),
            });
        }
        let ts_ms = map.get("ts_ms").and_then(Value::as_u64).ok_or_else(|| {
            EventsError::JournalInvalidLine {
                detail: "missing or non-integer ts_ms field".to_owned(),
            }
        })?;
        let build_id = match map.get("build_id") {
            Some(Value::String(text)) => BuildId::parse(text)?,
            Some(other) => {
                return Err(EventsError::JournalInvalidLine {
                    detail: format!("build_id must be a string, got {other}"),
                });
            }
            None => {
                return Err(EventsError::JournalInvalidLine {
                    detail: "missing build_id field".to_owned(),
                });
            }
        };
        let event = {
            // The envelope keys are entry-level: strip them so an unknown
            // kind's extension payload preserves only what the producer
            // wrote, not the envelope around it (A2).
            let mut payload = map.clone();
            for key in ENVELOPE_KEYS {
                payload.remove(key);
            }
            Event::try_from_map(&payload)?
        };
        Ok(Entry {
            schema,
            ts_ms,
            build_id,
            event,
        })
    }
}

fn ts_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Value::Object(self.to_map()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(deserializer)?;
        Entry::try_from_map(&map).map_err(serde::de::Error::custom)
    }
}

/// The append-only NDJSON journal sink for one build. Events flow through
/// a cheap `MPSC` channel — the HM-11 scope line "`EventSink` trait over a
/// cheap `MPSC`" — to a dedicated writer thread that serializes, appends
/// and flushes one line per event — a crashed build still leaves complete
/// lines behind.
///
/// `emit` never blocks on io and never fails; io problems are recorded and
/// surface through [`Journal::take_write_errors`]. [`Journal::close`]
/// drains the channel and joins the writer; dropping the journal (last
/// [`Arc`] clone) performs the same drain synchronously.
#[derive(Debug)]
pub struct Journal {
    sender: Option<mpsc::Sender<Entry>>,
    writer: Option<std::thread::JoinHandle<()>>,
    build_id: BuildId,
    path: PathBuf,
    errors: Arc<Mutex<Vec<EventsError>>>,
}

impl Journal {
    /// Opens (and creates) `<cache>/journals/<build-id>.ndjson` in append
    /// mode, so repeated opens of the same build accumulate evidence, and
    /// starts the writer thread.
    ///
    /// # Errors
    ///
    /// [`EventsError::JournalOpen`] (`HBR-1101`) when the directory or file
    /// cannot be created.
    pub fn open(cache_dir: &Path, build_id: &BuildId) -> EventsResult<Self> {
        let dir = cache_dir.join("journals");
        let path = dir.join(format!("{}.ndjson", build_id.as_str()));
        std::fs::create_dir_all(&dir).map_err(|source| EventsError::JournalOpen {
            path: path.clone(),
            source,
        })?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|source| EventsError::JournalOpen {
                path: path.clone(),
                source,
            })?;

        let (sender, receiver) = mpsc::channel::<Entry>();
        let errors = Arc::new(Mutex::new(Vec::new()));
        let writer_path = path.clone();
        // The writer only serializes plain maps and appends to the already
        // opened file; it cannot panic, so a join error below is reported
        // as a journal write failure rather than unwinding into the caller.
        let thread_errors = Arc::clone(&errors);
        let writer = std::thread::Builder::new()
            .name("hbr-events-journal".to_owned())
            .spawn(move || {
                write_loop(&receiver, file, &writer_path, thread_errors.as_ref());
            })
            .map_err(|source| EventsError::JournalOpen {
                path: path.clone(),
                source,
            })?;
        Ok(Journal {
            sender: Some(sender),
            writer: Some(writer),
            build_id: build_id.clone(),
            path,
            errors,
        })
    }

    /// The build id every entry carries.
    #[must_use]
    pub fn build_id(&self) -> &BuildId {
        &self.build_id
    }

    /// The journal file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Drains the channel and waits for the writer thread to finish.
    /// Consumes the journal. (Per-line io errors are recorded, not fatal:
    /// poll [`Journal::take_write_errors`].)
    ///
    /// # Errors
    ///
    /// [`EventsError::JournalWrite`] when the writer thread panicked.
    pub fn close(mut self) -> EventsResult<()> {
        self.sender.take();
        self.writer.take().map_or(Ok(()), |handle| {
            handle.join().map_err(|_| EventsError::JournalWrite {
                path: self.path.clone(),
                source: std::io::Error::other("the journal writer thread panicked"),
            })
        })
    }

    /// Takes the io errors recorded by the writer thread since the last
    /// call (each one is `HBR-1102`-coded). Observers that need to surface
    /// journal failures — the scheduler turns them into notes — poll this
    /// instead of paying a lock on every emit.
    #[must_use]
    pub fn take_write_errors(&self) -> Vec<EventsError> {
        let mut errors = self
            .errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *errors)
    }
}

/// The writer loop: serialize one entry to one NDJSON line, append, flush.
/// A failed write is recorded, never unwound — the build must not crash
/// because its journal is unwritable.
fn write_loop(
    receiver: &mpsc::Receiver<Entry>,
    file: File,
    path: &Path,
    errors: &Mutex<Vec<EventsError>>,
) {
    let mut file = BufWriter::new(file);
    for entry in receiver {
        if let Err(error) = write_line(&mut file, &entry).and_then(|()| file.flush()) {
            record_write_error(errors, path, error);
        }
    }
    // A final flush catches a failure on the very last buffered line.
    if let Err(error) = file.flush() {
        record_write_error(errors, path, error);
    }
}

fn record_write_error(errors: &Mutex<Vec<EventsError>>, path: &Path, source: std::io::Error) {
    errors
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(EventsError::JournalWrite {
            path: path.to_path_buf(),
            source,
        });
}

fn write_line(file: &mut BufWriter<File>, entry: &Entry) -> std::io::Result<()> {
    // Entry serialization builds a plain `serde_json` map of strings,
    // numbers, bools and nulls; it cannot fail.
    let line = serde_json::to_string(entry).expect("a journal entry cannot fail to serialize");
    writeln!(file, "{line}")
}

impl Drop for Journal {
    fn drop(&mut self) {
        // Dropping the sender closes the channel: the writer drains the
        // remaining events and exits. Joining here guarantees that a
        // dropped journal is fully written when `drop` returns.
        self.sender.take();
        if let Some(handle) = self.writer.take() {
            // The writer cannot panic (see `write_loop`); a join error
            // would carry no new information — the io errors, if any, are
            // already recorded where observers can reach them.
            let _ = handle.join();
        }
    }
}

impl EventSink for Journal {
    fn emit(&self, event: Event) {
        let entry = Entry::new(self.build_id.clone(), event);
        let Some(sender) = self.sender.as_ref() else {
            // The channel is closed (post-close emission); the event is
            // dropped. Unreachable while any `Journal` reference lives —
            // the sender only closes inside `close`/`drop`.
            return;
        };
        // `send` fails only once the receiver is gone, which happens after
        // the channel is closed above; the journal then drops the event.
        let _ = sender.send(entry);
    }
}

/// A replay over a journal file: parses every line into an [`Entry`],
/// preserving unknown kinds and fields (HM-11 A2) and failing loudly on
/// structurally corrupt lines with their line numbers.
#[derive(Debug)]
pub struct JournalReader;

impl JournalReader {
    /// Reads every entry of the journal at `path`. The tolerant contract:
    /// unknown event kinds and unknown fields are preserved
    /// ([`Event::Extension`] and the reader's ignore-on-decode rule, A2);
    /// a line that is not JSON, not an object, or envelope-invalid is a
    /// hard [`EventsError::JournalInvalidLine`] naming the line number —
    /// corruption is never papered over.
    ///
    /// # Errors
    ///
    /// [`EventsError::JournalInvalidLine`] for a corrupt line;
    /// [`EventsError::EventInvalid`] for a payload that does not match its
    /// kind; read failures become [`EventsError::JournalOpen`].
    pub fn read_all(path: &Path) -> EventsResult<Vec<Entry>> {
        let bytes = std::fs::read(path).map_err(|source| EventsError::JournalOpen {
            path: path.to_path_buf(),
            source,
        })?;
        let text = String::from_utf8(bytes).map_err(|error| EventsError::JournalInvalidLine {
            detail: format!("the journal is not valid UTF-8: {error}"),
        })?;
        let mut entries = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            entries.push(parse_line(line, index + 1)?);
        }
        Ok(entries)
    }
}

fn parse_line(line: &str, line_no: usize) -> EventsResult<Entry> {
    let value: Value =
        serde_json::from_str(line).map_err(|error| EventsError::JournalInvalidLine {
            detail: format!("line {line_no} is not valid JSON: {error}"),
        })?;
    let Value::Object(map) = value else {
        return Err(EventsError::JournalInvalidLine {
            detail: format!("line {line_no} is not a JSON object"),
        });
    };
    Entry::try_from_map(&map).map_err(|error| match error {
        // Payload problems keep their HBR-1104 code; envelope problems are
        // re-wrapped with the line number for a precise HBR-1103.
        EventsError::EventInvalid { .. } => error,
        other => EventsError::JournalInvalidLine {
            detail: format!("line {line_no}: {other}"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::KIND_KEY;

    #[test]
    fn envelope_serializes_in_stable_sorted_order() {
        let build_id = BuildId::parse("b").expect("valid");
        let entry = Entry::at(
            5,
            build_id,
            Event::Phase {
                phase: "plan".to_owned(),
            },
        );
        let rendered = serde_json::to_string(&entry).expect("serializes");
        assert_eq!(
            rendered,
            r#"{"build_id":"b","kind":"phase","phase":"plan","schema":1,"ts_ms":5}"#
        );
    }

    #[test]
    fn unsupported_schema_is_a_hard_error() {
        let mut map = Map::new();
        map.insert("schema".to_owned(), Value::from(2));
        map.insert("ts_ms".to_owned(), Value::from(1));
        map.insert("build_id".to_owned(), Value::from("b"));
        map.insert(KIND_KEY.to_owned(), Value::from("phase"));
        map.insert("phase".to_owned(), Value::from("plan"));
        let error = Entry::try_from_map(&map).expect_err("future schema");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("unsupported journal schema version 2")
        );
    }
}
