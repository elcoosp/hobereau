//! The [`TracingBridge`]: a `tracing-subscriber` Layer that forwards
//! foreign `tracing` events into the hbr-events seam (ADR-0007's single
//! observability seam, HM-11 scope "tracing Layer bridge").

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;

use crate::event::Event;
use crate::sink::EventSink;

/// The extension kind foreign tracing events ride under.
const TRACING_KIND: &str = "tracing";

/// A [`Layer`] that converts every `tracing` event into an
/// [`Event::Extension`] with kind `"tracing"` and forwards it to the
/// wrapped sink, so any tracing-instrumented code running under a
/// subscriber built with this layer lands in the journal with its fields
/// preserved (HM-11 A2 tolerance makes the schema additive without a
/// migration).
///
/// Field values are recorded with their natural JSON types where the
/// visitor supports them (`str`, integers, floats, bools, errors as
/// strings) and fall back to `Debug` rendering otherwise; the callsite
/// `target` rides in the `target` field.
#[derive(Clone)]
pub struct TracingBridge {
    sink: Arc<dyn EventSink>,
}

impl fmt::Debug for TracingBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TracingBridge").finish_non_exhaustive()
    }
}

impl TracingBridge {
    /// Builds a bridge that forwards to `sink`.
    #[must_use]
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        TracingBridge { sink }
    }
}

impl<S: tracing::Subscriber> Layer<S> for TracingBridge {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("target".to_owned(), Value::from(event.metadata().target()));
        event.record(&mut FieldVisitor {
            fields: &mut fields,
        });
        self.sink.emit(Event::Extension {
            kind: TRACING_KIND.to_owned(),
            fields,
        });
    }
}

/// Collects a tracing event's fields into the extension payload.
struct FieldVisitor<'a> {
    fields: &'a mut BTreeMap<String, Value>,
}

impl Visit for FieldVisitor<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.fields
            .insert(field.name().to_owned(), Value::from(format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.fields
            .insert(field.name().to_owned(), Value::from(value.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tracing_subscriber::layer::SubscriberExt;

    #[derive(Clone, Default)]
    struct CaptureSink {
        events: Arc<Mutex<Vec<Event>>>,
    }

    impl EventSink for CaptureSink {
        fn emit(&self, event: Event) {
            self.events.lock().expect("capture lock").push(event);
        }
    }

    #[test]
    fn tracing_events_forward_as_preserved_extensions() {
        let capture = CaptureSink::default();
        let bridge =
            tracing_subscriber::registry().with(TracingBridge::new(Arc::new(capture.clone())));
        tracing::subscriber::with_default(bridge, || {
            tracing::info!(action_id = "swiftc:App/Foo.swift", count = 3, "compiling");
        });
        let events = capture.events.lock().expect("capture lock").clone();
        assert_eq!(events.len(), 1);
        let Event::Extension { kind, fields } = &events[0] else {
            panic!("tracing events land as extensions");
        };
        assert_eq!(kind, "tracing");
        assert_eq!(
            fields.get("action_id"),
            Some(&Value::from("swiftc:App/Foo.swift")),
            "str fields keep their type"
        );
        assert_eq!(fields.get("count"), Some(&Value::from(3)));
        assert_eq!(fields.get("message"), Some(&Value::from("compiling")));
    }
}
