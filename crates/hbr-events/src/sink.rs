//! The [`EventSink`] trait: the single seam every observability consumer
//! plugs into (ADR-0007 principle P7).

use crate::event::Event;

/// A consumer of build events. Sinks must be cheap: `emit` never blocks on
/// io, never fails, and never panics — observability must not be able to
/// crash the build. The journal sink buffers through an MPSC channel and
/// writes on a dedicated thread ([`crate::Journal`]); the redacting
/// decorator rewrites events before forwarding ([`crate::RedactingSink`]).
///
/// Implementors: a capture sink for tests is three lines; every real sink
/// holds its io behind a thread or a bounded buffer.
pub trait EventSink: Send + Sync {
    /// Accepts one event. The event is moved; the sink owns it from here.
    fn emit(&self, event: Event);
}
