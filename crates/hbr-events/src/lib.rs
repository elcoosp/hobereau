//! The single observability seam for hobereau (docs/ARCHITECTURE.md A.6
//! Events; ADR-0007; milestones/HM-11.md): one versioned, append-only
//! [`Event`] model feeding the NDJSON [`Journal`], Perfetto traces, the
//! tracing bridge and every future consumer (`--json`, TUI, BSP progress,
//! CI annotations, MCP).
//!
//! The journal is merely the model's NDJSON sink: [`Journal`] buffers
//! events through a cheap MPSC channel into
//! `<cache>/journals/<build-id>.ndjson`, one flushed line per event.
//! [`JournalReader::read_all`] replays a journal — unknown kinds and
//! fields are preserved ([`Event::Extension`]) so the schema stays
//! additive without migrations (HM-11 A2). [`export_perfetto`] renders a
//! build as a deterministic, schema-valid Chrome Trace Event document with
//! worker lanes per action and dependency flow events (A3).
//! [`RedactingSink`] scrubs registered secrets from every event before it
//! reaches any sink (A4); the [`TracingBridge`]
//! forwards foreign `tracing` events into the same seam as preserved
//! extensions. The profile layer (HM-64) turns journals into answers:
//! [`ProfileReport`] derives the critical path, the cache savings and the
//! what-if replay from recorded entries, and the attribution readers
//! ingest clang `-ftime-trace` and swiftc stats into per-file
//! attributions.
//!
//!
//! Wall-clock time appears only in the observational places the plan
//! allows: the envelope's `ts_ms` stamp and the time-sortable
//! [`BuildId::now`] — never inside keyed or cached data.
//!
//! # Wire shape
//!
//! One entry per line; keys sort alphabetically (`serde_json::Map` order)
//! so renders are golden-stable:
//!
//! ```json
//! {"build_id":"...","kind":"action_start","action_id":"...","deps":[],
//!  "domain":"...","key":"...","schema":1,"ts_ms":0}
//! ```
//!
//! # Example
//!
//! ```
//! use hbr_events::{BuildId, Event, EventSink, Journal};
//!
//! let cache = std::env::temp_dir().join("hbr-events-doctest");
//! let journal = Journal::open(&cache, &BuildId::parse("demo").unwrap()).unwrap();
//! journal.emit(Event::BuildStart);
//! journal.close().unwrap();
//! ```

#![deny(missing_docs)]

mod attributions;
pub mod audit;
mod bridge;
mod build_id;
mod error;
mod event;
mod journal;
mod profile;
mod redactor;
mod sink;
mod trace;

pub use attributions::{
    AttributionReport, FileAttribution, ingest_clang_time_trace, ingest_swiftc_stats,
};
pub use audit::{CREDENTIAL_AUDIT_KIND, credential_audit_event};
pub use bridge::TracingBridge;
pub use build_id::BuildId;
pub use error::{EventsError, EventsResult};
pub use event::{CacheTier, Event};
pub use journal::{Entry, JOURNAL_SCHEMA, Journal, JournalReader};
pub use profile::{
    CriticalPath, DomainHitRate, NumDelta, PROFILE_REPORT_SCHEMA, ProfileAction, ProfileDiff,
    ProfileReport, SlowAction, WhatIfReport, diff_profile,
};
pub use redactor::{REDACTED, RedactingSink, Redactor, encoded_forms};
pub use sink::EventSink;
pub use trace::{export_perfetto, validate_trace};
