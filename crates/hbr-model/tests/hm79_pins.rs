//! The HM-79 T2 acceptance tests (`milestones/HM-79.md`, tiers T1/T2):
//!
//! Plan pins, quoted verbatim:
//! > **A1** "Secret<T> has no Display, Debug or Serialize that reveals
//! > its value (compile-fail test)."
//! > **A2** "Any registered secret value and its base64, hex and
//! > url-encoded forms are replaced by a placeholder in every event sink
//! > and diagnostic render (property test)."
//! > **A3** "Credential files with permissive modes are refused with a
//! > fix."
//! > **A4** "Signing actions key on the certificate fingerprint and
//! > entitlements, never on private key bytes."
//!
//! A1's compile-fail clauses live on the [`Secret`] type as `compile_fail`
//! doctests (the hbr-cas `ArgToken::Path` precedent); A2's property test
//! lives in the `hbr-events` suite (the redactor's crate); A4's test sits
//! next to the credential type it pins. This suite pins the model-side
//! contracts: the zeroize drop contract, the A3 refusal with its fix and
//! the A4 keying projection.

use hbr_model::{CredentialSource, ModelError, Secret, SigningCredential, read_credential_file};

/// The value every fixture credential carries.
const SECRET_VALUE: &str = "hunter2-signing-key-material";

/// A1, the runtime half: the wrapper's only read is the explicit reveal,
/// and the drop contract zeroizes the value (the compile-fail clauses
/// that pin no-Display / no-Debug / no-Serialize live as doctests on
/// `Secret` itself — `cargo test --doc` runs them).
#[test]
fn a1_t2_the_secret_reveals_only_through_expose_and_zeroizes_on_drop() {
    use std::cell::Cell;
    use std::rc::Rc;
    use zeroize::Zeroize;

    /// The zeroize probe: our own `Zeroize` impl records the call, so the
    /// drop contract is observable without unsafe.
    struct Flagged {
        bytes: Vec<u8>,
        flag: Rc<Cell<bool>>,
    }

    impl Zeroize for Flagged {
        fn zeroize(&mut self) {
            self.bytes.zeroize();
            self.flag.set(true);
        }
    }

    let flag = Rc::new(Cell::new(false));
    let secret = Secret::new(Flagged {
        bytes: SECRET_VALUE.as_bytes().to_vec(),
        flag: Rc::clone(&flag),
    });
    assert_eq!(secret.expose().bytes, SECRET_VALUE.as_bytes());
    drop(secret);
    assert!(flag.get(), "the zeroize contract ran on drop");
}

/// A3: "Credential files with permissive modes are refused with a fix."
///
/// A file with any group/other or executable bit set refuses the read
/// with `HBR-3205`; the diagnostic carries the exact fix; a `0600` file
/// reads into a [`Secret`].
#[test]
#[cfg(unix)]
fn a3_t2_permissive_credential_files_are_refused_with_a_fix() {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    let root = std::env::temp_dir().join(format!("hbr-model-hm79-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch dir");

    let permissive = root.join("permissive.key");
    std::fs::write(&permissive, SECRET_VALUE.as_bytes()).expect("credential written");
    std::fs::set_permissions(&permissive, std::fs::Permissions::from_mode(0o644))
        .expect("mode set");
    let Err(error) = read_credential_file(&permissive) else {
        panic!("permissive mode refused");
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3205");
    let diagnostic = error.diagnostic();
    assert!(
        diagnostic.remediation().contains("chmod 0600"),
        "the fix is carried: {}",
        diagnostic.remediation()
    );

    // A group-readable mode refuses too (any of the 0o077 bits).
    std::fs::set_permissions(&permissive, std::fs::Permissions::from_mode(0o640))
        .expect("mode set");
    assert!(read_credential_file(&permissive).is_err());

    // The enforced mode reads into a Secret.
    let strict = root.join("strict.key");
    std::fs::write(&strict, SECRET_VALUE.as_bytes()).expect("credential written");
    std::fs::set_permissions(&strict, std::fs::Permissions::from_mode(0o600)).expect("mode set");
    let secret = read_credential_file(&strict).expect("0600 reads");
    assert_eq!(secret.expose().as_slice(), SECRET_VALUE.as_bytes());

    // The source display names the file (never the value).
    let source = CredentialSource::File {
        path: PathBuf::from(&strict),
    };
    assert_eq!(source.to_string(), format!("file:{}", strict.display()));

    let _ = std::fs::remove_dir_all(&root);
}

/// A4: "Signing actions key on the certificate fingerprint and
/// entitlements, never on private key bytes."
///
/// The credential's keying projection carries exactly the fingerprint
/// and the entitlements digest; the private key bytes have no path into
/// them (they live only behind the guarded reveal).
#[test]
fn a4_t2_signing_actions_key_on_fingerprint_and_entitlements_never_private_key_bytes() {
    let credential = SigningCredential::new(
        "SHA1:1A2B3C4D".to_owned(),
        "entitlements-digest-beef".to_owned(),
        Secret::new(SECRET_VALUE.as_bytes().to_vec()),
    );
    let (fingerprint, entitlements) = credential.keying_fields();
    assert_eq!(fingerprint, "SHA1:1A2B3C4D");
    assert_eq!(entitlements, "entitlements-digest-beef");
    let rendered = format!("{fingerprint} {entitlements}");
    assert!(
        !rendered.contains(SECRET_VALUE),
        "the keying fields carry no private key bytes"
    );
    assert_eq!(
        credential.key().expose().as_slice(),
        SECRET_VALUE.as_bytes(),
        "the only path to the bytes is the guarded reveal"
    );
}

/// The unreadable-source refusal carries the source description and the
/// fix (the `HBR-3206` diagnostic).
#[test]
#[cfg(unix)]
fn t1_an_unreadable_credential_file_is_refused_typed() {
    let missing = std::env::temp_dir().join(format!(
        "hbr-model-hm79-missing-{}-no-such-key",
        std::process::id()
    ));
    let Err(error) = read_credential_file(&missing) else {
        panic!("missing file refused");
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3206");
    assert!(
        error.diagnostic().remediation().contains("mode 0600"),
        "the fix names the enforced mode"
    );
}
