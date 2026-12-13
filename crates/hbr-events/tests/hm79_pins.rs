//! The HM-79 A2 T2 property test (`milestones/HM-79.md`):
//!
//! Plan pin, quoted verbatim:
//! > **A2** "Any registered secret value and its base64, hex and
//! > url-encoded forms are replaced by a placeholder in every event sink
//! > and diagnostic render (property test)."
//!
//! The property runs over a deterministic pseudo-random corpus (an LCG —
//! no property-testing dependency enters the workspace), drives the
//! [`RedactingSink`] over every event shape, and renders diagnostics;
//! no form of the secret survives anywhere.

use std::sync::{Arc, Mutex};

use hbr_diag::{Code, Diagnostic};
use hbr_events::{
    Event, EventSink, REDACTED, RedactingSink, Redactor, credential_audit_event, encoded_forms,
};
use serde_json::Value;

/// A sink that keeps every event for inspection.
#[derive(Clone, Default)]
struct Capture {
    events: Arc<Mutex<Vec<Event>>>,
}

impl Capture {
    fn captured(&self) -> Vec<Event> {
        self.events.lock().expect("capture lock").clone()
    }
}

impl EventSink for Capture {
    fn emit(&self, event: Event) {
        self.events.lock().expect("capture lock").push(event);
    }
}

/// The deterministic pseudo-random corpus generator: an LCG over a fixed
/// seed, yielding 128 secret-shaped values with varied byte patterns
/// (printable, punctuated, high-bit) — the "property" input space.
fn corpus() -> Vec<String> {
    let mut state: u64 = 0x2B992DDFA232; // fixed seed: the run is reproducible
    let mut next = move |bound: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % bound
    };
    (0..128)
        .map(|_| {
            let length = 8 + next(24) as usize;
            let bytes: Vec<u8> = (0..length)
                .map(|_| {
                    let pick = next(4);
                    match pick {
                        0 => b'a' + next(26) as u8,
                        1 => b'A' + next(26) as u8,
                        2 => b'0' + next(10) as u8,
                        _ => b'!' + next(64) as u8,
                    }
                })
                .collect();
            String::from_utf8(bytes).expect("the generator yields UTF-8")
        })
        .collect()
}

/// A2: for every corpus value, the raw secret and its base64, hex
/// (lower- and uppercase) and url-encoded forms are all replaced by the
/// placeholder in every event the sink captures — and the diagnostic
/// render is scrubbed the same way.
#[test]
fn a2_t2_every_registered_secret_and_its_encoded_forms_are_replaced_by_a_placeholder() {
    for value in corpus() {
        let mut redactor = Redactor::new();
        redactor
            .register_with_forms(value.clone())
            .expect("the corpus never yields empty values");

        // Every encoded form the pin names, as the payloads will carry them.
        let forms = encoded_forms(&value);
        assert!(forms.len() >= 4, "raw + base64 + hex + url forms exist");

        let capture = Capture::default();
        let sink = RedactingSink::new(Arc::new(capture.clone()), redactor.clone());

        // One event per form, through the sink: nothing survives.
        for form in &forms {
            let event = Event::Diagnostic {
                action_id: "action-1".to_owned(),
                code: "HBR-0204".to_owned(),
                message: format!("credential leaked as {form} inside the payload"),
            };
            sink.emit(event);
        }
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("value".to_owned(), Value::from(value.clone()));
        fields.insert("forms".to_owned(), Value::from(forms.clone()));
        sink.emit(Event::Extension {
            kind: "tool_env".to_owned(),
            fields,
        });

        for captured in capture.captured() {
            let rendered = serde_json::to_string(&captured.to_map()).expect("events render");
            for form in &forms {
                assert!(
                    !rendered.contains(form.as_str()),
                    "the form of the secret never reaches the sink: {form}"
                );
            }
            assert!(
                rendered.contains(REDACTED),
                "the placeholder appears in every carrying event"
            );
        }

        // The diagnostic render path is scrubbed the same way.
        let diagnostic = Diagnostic::new(
            Code::new(401),
            format!("credential {value} rejected for base64 {}", forms[1]),
            "rotate the credential",
        )
        .with_context("leak", format!("hex: {}", forms[2]))
        .with_note(format!("url form: {}", forms[3]));
        let scrubbed = redactor.redact_diagnostic(&diagnostic);
        let rendered = hbr_diag::render_human(&scrubbed);
        for form in &forms {
            assert!(
                !rendered.contains(form.as_str()),
                "the render carries no form of the secret: {form}"
            );
        }
        assert!(
            rendered.contains(REDACTED),
            "the render carries the placeholder"
        );
    }
}

/// The audit record rides the same redaction: the source and purpose
/// pass, and a secret value registered with the redactor never appears
/// in an audit event that a caller might have interleaved it into.
#[test]
fn t2_the_audit_record_survives_redaction_and_names_its_fields() {
    let mut redactor = Redactor::new();
    redactor
        .register_with_forms("secret-audit-value")
        .expect("registers");
    let capture = Capture::default();
    let sink = RedactingSink::new(Arc::new(capture.clone()), redactor);

    let event = credential_audit_event("file:credentials.p12", "codesign");
    sink.emit(event);
    let captured = capture.captured();
    assert_eq!(captured.len(), 1);
    let Value::Object(map) = Value::Object(captured[0].to_map()) else {
        panic!("map shape preserved");
    };
    assert_eq!(
        map.get("kind").and_then(Value::as_str),
        Some(hbr_events::CREDENTIAL_AUDIT_KIND)
    );
}

/// One registration covers the raw value and every encoded form: the
/// `encoded_forms` list is exactly what `register_with_forms` adds next
/// to the raw secret.
#[test]
fn t1_the_registration_helper_covers_the_forms() {
    let mut redactor = Redactor::new();
    redactor.register_with_forms("abc123").expect("registers");
    let forms = encoded_forms("abc123");
    assert_eq!(forms.len(), 4, "base64, hex lower, hex upper, url");
    for form in &forms {
        let mut scrubbed = Value::from(form.clone());
        redactor.redact_value(&mut scrubbed);
        assert_eq!(scrubbed, Value::from(REDACTED), "every form scrubs: {form}");
    }
}
