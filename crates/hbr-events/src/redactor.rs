//! The [`Redactor`] and the [`RedactingSink`] decorator (HM-11 A4):
//! secrets registered once never reach any sink output. HM-79 A2 adds
//! the encoded forms: a registered secret is scrubbed in its base64, hex
//! and url-encoded shapes too, and the same scrubbing covers diagnostic
//! renders ([`Redactor::redact_diagnostic`]).

use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use hbr_diag::Diagnostic;

use crate::error::EventsError;
use crate::event::Event;
use crate::sink::EventSink;

/// The marker every registered secret is replaced with.
pub const REDACTED: &str = "[redacted]";

/// A set of secret strings scrubbed from event payloads before they reach
/// a sink (HM-11 A4: "Secrets registered with the redactor never appear in
/// any sink output"). Used by HM-79's credential types: every string that
/// could carry a secret value is registered here once.
///
/// Matching is plain substring replacement over every string in an event's
/// JSON payload, longest secret first, so overlapping registrations behave
/// predictably. The redactor walks values — it never reorders, drops or
/// retypes them — so a redacted event still round-trips through the
/// journal losslessly (HM-11 A1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    /// Creates an empty redactor.
    #[must_use]
    pub fn new() -> Self {
        Redactor::default()
    }

    /// Convenience constructor from an iterable of secrets. Empty strings
    /// are skipped here (they would redact every output line); the strict
    /// registration path is [`Redactor::register`], which rejects them.
    #[must_use]
    pub fn of<S: Into<String>>(secrets: impl IntoIterator<Item = S>) -> Self {
        let mut redactor = Redactor::default();
        for secret in secrets {
            let secret = secret.into();
            if !secret.is_empty() {
                redactor.secrets.push(secret);
            }
        }
        redactor
    }

    /// Registers one secret.
    ///
    /// # Errors
    ///
    /// [`EventsError::RedactorInvalid`] (`HBR-1106`) when the secret is
    /// the empty string.
    pub fn register(&mut self, secret: impl Into<String>) -> Result<(), EventsError> {
        let secret = secret.into();
        if secret.is_empty() {
            return Err(EventsError::RedactorInvalid {
                detail: "secrets must not be empty; the empty string would redact every line"
                    .to_owned(),
            });
        }
        self.secrets.push(secret);
        Ok(())
    }

    /// `true` when no secret is registered (redaction is then a no-op).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// The registered secrets in registration order.
    #[must_use]
    pub fn secrets(&self) -> &[String] {
        &self.secrets
    }

    /// Registers one secret together with its encoded forms (HM-79 A2):
    /// the value itself, its standard base64, its lowercase and
    /// uppercase hex, and its percent-encoded (URL) form — every shape a
    /// payload could carry it in. Empty forms are skipped (they would
    /// redact every line).
    ///
    /// # Errors
    ///
    /// [`EventsError::RedactorInvalid`] (`HBR-1106`) when the secret is
    /// the empty string.
    pub fn register_with_forms(&mut self, secret: impl Into<String>) -> Result<(), EventsError> {
        let secret = secret.into();
        self.register(secret.clone())?;
        for form in encoded_forms(&secret) {
            if !form.is_empty() && form != secret {
                self.secrets.push(form);
            }
        }
        Ok(())
    }

    /// Scrubs every registered secret (raw and encoded forms) out of one
    /// string — the scrubbing primitive the diagnostic render path uses.
    #[must_use]
    pub fn redact_text(&self, text: &str) -> String {
        let mut ordered: Vec<&String> = self.secrets.iter().collect();
        ordered.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        let mut scrubbed = text.to_owned();
        for secret in &ordered {
            if scrubbed.contains(secret.as_str()) {
                scrubbed = scrubbed.replace(secret.as_str(), REDACTED);
            }
        }
        scrubbed
    }

    /// The redacted copy of a diagnostic (HM-79 A2: "in every event sink
    /// and diagnostic render"): the structural fields pass through, every
    /// string field is scrubbed.
    #[must_use]
    pub fn redact_diagnostic(&self, diagnostic: &Diagnostic) -> Diagnostic {
        diagnostic.redacted(&|text| self.redact_text(text))
    }

    /// Replaces every occurrence of every registered secret inside every
    /// string of `value` (objects, arrays, nested values included).
    pub fn redact_value(&self, value: &mut Value) {
        let mut ordered: Vec<&String> = self.secrets.iter().collect();
        ordered.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        redact_in(value, &ordered);
    }

    /// Returns the event with every registered secret scrubbed. The event
    /// round-trips through its JSON payload — redaction rewrites string
    /// contents only, so the typed shape survives exactly (A1+A4
    /// composition).
    #[must_use]
    pub fn redact_event(&self, event: Event) -> Event {
        let mut value = Value::Object(event.to_map());
        self.redact_value(&mut value);
        let Value::Object(map) = value else {
            // `redact_value` only rewrites string contents; the object
            // shape is preserved, so this arm is unreachable.
            return event;
        };
        Event::try_from_map(&map).unwrap_or(event)
    }
}

/// The hex alphabet (lowercase); the uppercase form is the same digits
/// cased up.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The base64 standard alphabet (RFC 4648, with padding).
const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The encoded forms of one secret (HM-79 A2): standard base64 with
/// padding, lowercase and uppercase hex, and the percent-encoded (URL)
/// form over the UTF-8 bytes. Empty secrets yield no forms.
#[must_use]
pub fn encoded_forms(secret: &str) -> Vec<String> {
    let bytes = secret.as_bytes();
    if bytes.is_empty() {
        return Vec::new();
    }
    vec![
        base64(bytes),
        hex_encoded(bytes, false),
        hex_encoded(bytes, true),
        url_encoded(bytes),
    ]
}

/// Standard RFC 4648 base64 with padding (the in-crate encoder; the
/// HM-13 rationale holds — one direction, no dependency).
fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(BASE64_ALPHABET[(triple >> 18) as usize & 63]));
        out.push(char::from(BASE64_ALPHABET[(triple >> 12) as usize & 63]));
        if chunk.len() > 1 {
            out.push(char::from(BASE64_ALPHABET[(triple >> 6) as usize & 63]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(BASE64_ALPHABET[triple as usize & 63]));
        } else {
            out.push('=');
        }
    }
    out
}

/// The hex form of `bytes`, lower- or uppercase.
fn hex_encoded(bytes: &[u8], upper: bool) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let high = byte >> 4;
        let low = byte & 0x0F;
        for nibble in [high, low] {
            let digit = HEX_DIGITS[nibble as usize];
            out.push(if upper {
                char::from(digit.to_ascii_uppercase())
            } else {
                char::from(digit)
            });
        }
    }
    out
}

/// The percent-encoded (URL) form of `bytes`: unreserved RFC 3986
/// characters pass, every other byte becomes `%XX`.
fn url_encoded(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if unreserved {
            out.push(char::from(*byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn redact_in(value: &mut Value, secrets: &[&String]) {
    match value {
        Value::String(text) => {
            let mut scrubbed = std::mem::take(text);
            for secret in secrets {
                if scrubbed.contains(secret.as_str()) {
                    scrubbed = scrubbed.replace(secret.as_str(), REDACTED);
                }
            }
            *text = scrubbed;
        }
        Value::Array(items) => {
            for item in items {
                redact_in(item, secrets);
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                redact_in(item, secrets);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// An [`EventSink`] decorator that scrubs secrets before forwarding to the
/// wrapped sink. Compose it over any sink — the journal, a capture sink in
/// tests, or a future `--json` stream — to make the guarantee sink-wide
/// (A4).
pub struct RedactingSink {
    inner: Arc<dyn EventSink>,
    redactor: Redactor,
}

impl fmt::Debug for RedactingSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedactingSink")
            .field("secrets", &self.redactor.secrets.len())
            .finish_non_exhaustive()
    }
}

impl RedactingSink {
    /// Wraps `inner` so every forwarded event is scrubbed by `redactor`.
    #[must_use]
    pub fn new(inner: Arc<dyn EventSink>, redactor: Redactor) -> Self {
        RedactingSink { inner, redactor }
    }
}

impl EventSink for RedactingSink {
    fn emit(&self, event: Event) {
        self.inner.emit(self.redactor.redact_event(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_secret_registration_is_rejected() {
        let error = Redactor::new().register("").expect_err("empty secret");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-1106");
    }

    #[test]
    fn redaction_walks_nested_values_and_keeps_the_shape() {
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("token".to_owned(), Value::from("shhh-value"));
        fields.insert(
            "nested".to_owned(),
            serde_json::json!({"t": "shhh-value", "n": 3}),
        );
        let event = Event::Extension {
            kind: "tool_env".to_owned(),
            fields,
        };
        let redactor = Redactor::of(["shhh-value"]);
        let scrubbed = redactor.redact_event(event);
        let Value::Object(map) = Value::Object(scrubbed.to_map()) else {
            panic!("map shape preserved");
        };
        assert_eq!(
            map.get("token"),
            Some(&Value::from(REDACTED)),
            "top-level string redacted"
        );
        assert!(
            map.get("nested")
                .expect("nested survives")
                .to_string()
                .contains(REDACTED),
            "nested strings redacted"
        );
    }
}
