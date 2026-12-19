//! The metadata audit (HM-98 scope: "Metadata audit: no absolute paths,
//! usernames or secrets in anything uploaded; stats events; `cache
//! remote status|ping|verify`"): a shared cache is an exfiltration
//! channel as much as a poisoning channel — build metadata that quotes
//! absolute paths, usernames or credentials travels to every peer the
//! cache serves. Every metadata document the facade uploads passes the
//! audit scan first (A4): a violation refuses the upload typed
//! (`HBR-1911`), nothing crosses the wire.

use std::sync::Arc;

use hbr_events::Redactor;

use crate::error::{RemoteError, RemoteResult};

/// The audit scan (A4's "no-absolute-path and no-username audit"):
/// configured with the host's user and home hints (and, optionally, the
/// journal's redactor so a registered credential cannot ride the
/// metadata), it walks every string leaf of the metadata JSON and
/// refuses on:
///
/// - an absolute POSIX path (`/...`) or a `~` expansion — the metadata
///   is repo-relative by contract (ROADMAP C.3);
/// - the host's username appearing as a path component or a standalone
///   value;
/// - a registered secret's raw form appearing in the metadata.
pub struct MetadataAudit {
    user_hints: Vec<String>,
    home_hints: Vec<String>,
    redactor: Option<Arc<Redactor>>,
}

impl MetadataAudit {
    /// The audit from the host's environment: `USER` and `HOME` give
    /// the hints (deterministic for the tests: `with_hints` overrides).
    #[must_use]
    pub fn from_environment() -> Self {
        let user = std::env::var("USER").unwrap_or_default();
        let home = std::env::var("HOME").unwrap_or_default();
        Self {
            user_hints: if user.is_empty() {
                Vec::new()
            } else {
                vec![user]
            },
            home_hints: if home.is_empty() {
                Vec::new()
            } else {
                vec![home]
            },
            redactor: None,
        }
    }

    /// The audit with explicit hints (the deterministic tests' seam).
    #[must_use]
    pub fn with_hints(user: &str, home: &str) -> Self {
        Self {
            user_hints: if user.is_empty() {
                Vec::new()
            } else {
                vec![user.to_owned()]
            },
            home_hints: if home.is_empty() {
                Vec::new()
            } else {
                vec![home.to_owned()]
            },
            redactor: None,
        }
    }

    /// Arms the audit with the journal's redactor: a credential
    /// registered with the redactor cannot ride the metadata either.
    #[must_use]
    pub fn with_redactor(mut self, redactor: Arc<Redactor>) -> Self {
        self.redactor = Some(redactor);
        self
    }

    /// The scan: `Ok(())` when the metadata may travel, the typed
    /// `HBR-1911` refusal with the violating field otherwise. The
    /// violation message names the FIELD and the violation CLASS, never
    /// the offending value (the audit must not itself leak what it
    /// found).
    ///
    /// # Errors
    ///
    /// [`RemoteError::MetadataAuditFailed`] as above.
    pub fn scan(&self, metadata: &serde_json::Value) -> RemoteResult<()> {
        let mut path = Vec::new();
        self.walk(metadata, &mut path)
    }

    fn walk(&self, value: &serde_json::Value, path: &mut Vec<String>) -> RemoteResult<()> {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    path.push(key.clone());
                    self.walk(child, path)?;
                    path.pop();
                }
                Ok(())
            }
            serde_json::Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    path.push(index.to_string());
                    self.walk(child, path)?;
                    path.pop();
                }
                Ok(())
            }
            serde_json::Value::String(text) => self.check(text, &path.join(".")),
            _ => Ok(()),
        }
    }

    fn check(&self, text: &str, field: &str) -> RemoteResult<()> {
        // The absolute-path class: a POSIX absolute path or a `~` home
        // expansion. A leading `/` in a VALUE is precisely what the
        // contract forbids; a URL carries a scheme before any `//` and
        // never starts with the separator, so it passes.
        if text.starts_with('/') || text.starts_with('~') {
            return Err(RemoteError::MetadataAuditFailed {
                detail: format!("the field {field:?} carries an absolute path"),
            });
        }
        // The username class: the host's user as a path component or a
        // standalone value.
        for hint in &self.user_hints {
            if hint.is_empty() {
                continue;
            }
            if text.split('/').any(|component| component == hint.as_str()) || text == hint.as_str()
            {
                return Err(RemoteError::MetadataAuditFailed {
                    detail: format!("the field {field:?} carries the host username"),
                });
            }
        }
        // The home-hint class: the absolute home prefix (covers
        // `/Users/alice/...` even when the scan runs on another host's
        // vocabulary).
        for hint in &self.home_hints {
            if !hint.is_empty() && text.starts_with(hint.as_str()) {
                return Err(RemoteError::MetadataAuditFailed {
                    detail: format!("the field {field:?} carries an absolute path"),
                });
            }
        }
        // The secret class: a redactor-registered credential's raw form.
        if let Some(redactor) = self.redactor.as_ref() {
            let scrubbed = redactor.redact_text(text);
            if scrubbed != text {
                return Err(RemoteError::MetadataAuditFailed {
                    detail: format!("the field {field:?} carries a registered secret"),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scan refuses the absolute-path class (A4's no-absolute-path
    /// audit) and passes repo-relative metadata.
    #[test]
    fn the_scan_refuses_absolute_paths() {
        let audit = MetadataAudit::with_hints("alice", "/Users/alice");
        let bad = serde_json::json!({
            "action": "swiftc",
            "inputs": ["/Users/alice/proj/Sources/App.swift"]
        });
        let error = audit.scan(&bad).expect_err("the absolute path refuses");
        assert_eq!(error.diagnostic().code().raw(), 1911, "HBR-1911");
        let clean = serde_json::json!({
            "action": "swiftc",
            "inputs": ["Sources/App.swift"],
            "url": "https://example.com/feeds"
        });
        audit.scan(&clean).expect("repo-relative metadata passes");
    }

    /// The scan refuses the username class (A4's no-username audit).
    #[test]
    fn the_scan_refuses_usernames() {
        let audit = MetadataAudit::with_hints("alice", "/Users/alice");
        let bad = serde_json::json!({ "builder": "alice" });
        let error = audit.scan(&bad).expect_err("the username refuses");
        assert_eq!(error.diagnostic().code().raw(), 1911, "HBR-1911");
        let path_form = serde_json::json!({ "cwd": "Users/alice/proj" });
        assert!(audit.scan(&path_form).is_err());
        // An unrelated value that merely contains the letters passes.
        let clean = serde_json::json!({ "builder": "alicebot" });
        audit.scan(&clean).expect("a different name passes");
    }

    /// The scan refuses redactor-registered secrets.
    #[test]
    fn the_scan_refuses_registered_secrets() {
        let mut redactor = Redactor::new();
        redactor.register("the-live-token").expect("registers");
        let audit = MetadataAudit::with_hints("", "").with_redactor(Arc::new(redactor));
        let bad = serde_json::json!({ "auth": "Bearer the-live-token" });
        let error = audit.scan(&bad).expect_err("the secret refuses");
        assert_eq!(error.diagnostic().code().raw(), 1911, "HBR-1911");
    }

    /// The violation message names the field and the class, never the
    /// offending value.
    #[test]
    fn the_refusal_does_not_leak_the_value() {
        let audit = MetadataAudit::with_hints("alice", "");
        let bad = serde_json::json!({ "cwd": "/Users/alice/secret-proj" });
        let error = audit.scan(&bad).expect_err("refuses");
        let text = error.to_string();
        assert!(
            !text.contains("secret-proj"),
            "the value never leaks: {text}"
        );
        assert!(text.contains("cwd"), "the field is named: {text}");
    }
}
