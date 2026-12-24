//! Runnable demo of HM-79 (`Secrets`): the credential wrapper that cannot
//! leak, the enforced credential file, the redactor's encoded forms and
//! the audit trail. Zero real tool invocations — everything runs on Linux
//! with fakes.
//!
//! Run: `cargo run -p hbr-model --example redaction_demo`

use hbr_events::{EventSink, REDACTED, RedactingSink, Redactor, credential_audit_event};
use hbr_model::{CredentialSource, Secret, SigningCredential, read_credential_file};
use std::sync::{Arc, Mutex};

fn main() {
    #[derive(Default, Clone)]
    struct Capture(Arc<Mutex<Vec<String>>>);
    impl EventSink for Capture {
        fn emit(&self, event: hbr_events::Event) {
            let rendered = serde_json::to_string(&event.to_map()).expect("events render");
            self.0.lock().expect("lock").push(rendered);
        }
    }

    // The credential wrapper: no Display, no Debug, no Serialize — every
    // revealing use fails to compile (A1's compile-fail doctests).
    let key = Secret::new(b"private-key-material-hunter2".to_vec());
    println!(
        "secret wrapped: {} bytes, readable only through the explicit reveal",
        key.expose().len()
    );

    // The credential file source: mode 0600 enforced (A3).
    let dir = std::env::temp_dir().join(format!("hbr-model-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let credential_path = dir.join("signing.key");
    std::fs::write(&credential_path, b"file-based credential value").expect("credential written");

    let permissive = dir.join("permissive.key");
    std::fs::write(&permissive, b"leaky").expect("written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&permissive, std::fs::Permissions::from_mode(0o644))
            .expect("mode set");
        match read_credential_file(&permissive) {
            Err(error) => {
                let diagnostic = error.diagnostic();
                println!(
                    "permissive file: {} {} — fix: {}",
                    diagnostic.code(),
                    diagnostic.message(),
                    diagnostic.remediation()
                );
            }
            Ok(_) => println!("permissive file: accepted (a bug)"),
        }
        std::fs::set_permissions(&credential_path, std::fs::Permissions::from_mode(0o600))
            .expect("mode set");
    }
    let secret = read_credential_file(&credential_path).expect("0600 reads");
    println!(
        "credential file: {} reads into a Secret ({} bytes)",
        CredentialSource::File {
            path: credential_path.clone()
        },
        secret.expose().len()
    );

    // The redactor (A2): the secret and its base64, hex and url-encoded
    // forms are scrubbed from every sink output and diagnostic render.
    let mut redactor = Redactor::new();
    let key_text = String::from_utf8(key.expose().clone()).expect("demo key is UTF-8");
    Secret::new(key_text)
        .register_with_redactor(&mut redactor)
        .expect("the key registers");
    let file_text = String::from_utf8_lossy(secret.expose()).into_owned();
    Secret::new(file_text)
        .register_with_redactor(&mut redactor)
        .expect("the file value registers");
    let capture = Capture::default();
    let sink = RedactingSink::new(Arc::new(capture.clone()), redactor.clone());

    // The base64 form of the key, deliberately smuggled into an event.
    let forms = {
        let text = String::from_utf8(key.expose().clone()).expect("demo key is UTF-8");
        hbr_events::encoded_forms(&text)
    };
    sink.emit(hbr_events::Event::Diagnostic {
        action_id: "action-1".to_owned(),
        code: "HBR-0204".to_owned(),
        message: format!("the credential appeared as {}", forms[1]),
    });
    // The read-back lives in its own block on purpose: the guard is an
    // owned `MutexGuard`, so it drops at the end of its scope — never at
    // its last use — and the audit emit below re-locks the same
    // `std::sync::Mutex` from this thread. Holding it across that emit
    // self-deadlocked the demo in `futex_wait` on every run.
    {
        let lines = capture.0.lock().expect("lock");
        println!("sink output: {}", lines[0]);
        assert!(
            !lines[0].contains(&forms[1]) && lines[0].contains(REDACTED),
            "the encoded form never reaches the sink"
        );
    }

    // The diagnostic render path is scrubbed the same way.
    let diagnostic = hbr_diag::Diagnostic::new(
        hbr_diag::Code::new(401),
        format!("credential {} rejected", forms[3]),
        "rotate the credential",
    );
    let scrubbed = redactor.redact_diagnostic(&diagnostic);
    println!(
        "diagnostic render: …credential <url-form>… — scrubbed to {}",
        scrubbed.message()
    );
    assert!(scrubbed.message().contains(REDACTED));

    // The audit trail: which credential was used for what, never the value.
    let credential = SigningCredential::new(
        "SHA1:1A2B3C4D".to_owned(),
        "entitlements-digest-beef".to_owned(),
        Secret::new(key.expose().clone()),
    );
    let (fingerprint, entitlements) = credential.keying_fields();
    println!("signing credential keys on: {fingerprint} + {entitlements} (never the key bytes)");
    let audit = credential_audit_event("file:signing.key", "codesign");
    sink.emit(audit);
    let lines = capture.0.lock().expect("lock");
    println!("audit record: {}", lines[lines.len() - 1]);

    let _ = std::fs::remove_dir_all(&dir);
    println!("done: no value ever reached a sink, a render or an audit line");
}
