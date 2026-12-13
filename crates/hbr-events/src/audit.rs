//! The credential-audit trail (HM-79 scope: "audit log of which
//! credential was used for what, never the value"). The audit rides the
//! existing [`Event::Extension`] shape — no journal schema change — with
//! a typed factory so the "what" is always named, and nothing but the
//! "what" is carried.

use std::collections::BTreeMap;

use crate::event::Event;

/// The `Event::Extension` kind of a credential-audit record.
pub const CREDENTIAL_AUDIT_KIND: &str = "credential_audit";

/// Builds the audit record of one credential use (HM-79): which
/// credential — the source description, never a value — was used for
/// what purpose. The factory takes the display form of a
/// `CredentialSource` and the action purpose; a secret value has no
/// parameter here, so it structurally cannot enter the record.
#[must_use]
pub fn credential_audit_event(credential: &str, purpose: &str) -> Event {
    Event::Extension {
        kind: CREDENTIAL_AUDIT_KIND.to_owned(),
        fields: BTreeMap::from([
            ("credential".to_owned(), credential.to_owned().into()),
            ("purpose".to_owned(), purpose.to_owned().into()),
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The audit record names the credential source and the purpose; the
    /// value has no parameter, so it cannot appear.
    #[test]
    fn the_audit_record_carries_the_source_and_purpose_never_a_value() {
        let event = credential_audit_event("file:build/credentials.p12", "codesign");
        let Event::Extension { kind, fields } = event else {
            panic!("extension shape");
        };
        assert_eq!(kind, "credential_audit");
        assert_eq!(
            fields.get("credential").and_then(serde_json::Value::as_str),
            Some("file:build/credentials.p12")
        );
        assert_eq!(
            fields.get("purpose").and_then(serde_json::Value::as_str),
            Some("codesign")
        );
        let rendered = serde_json::to_string(&fields).expect("fields render");
        assert!(
            !rendered.contains("hunter2"),
            "no value parameter exists to leak"
        );
    }
}
