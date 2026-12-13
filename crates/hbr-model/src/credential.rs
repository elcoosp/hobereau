//! Credential sources and the signing credential (HM-79 scope: "Sources:
//! env, files (mode 0600 enforced), macOS Keychain via the security CLI,
//! external providers (op, Vault, cloud secret managers) as opt-in
//! plugins" — and A4's keying rule). The FENCE holds: no cloud provider
//! integration lands here, only the interface.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::ModelError;
use crate::secret::Secret;

/// Where a credential value comes from (HM-79 scope). The variants are
/// the interface only: resolution rides the caller's driver seam — the
/// env source never passes values through child-process env (the
/// `EnvPolicy` whitelist blocks that, HM-79's risk table), the Keychain
/// source resolves through the macOS `security` CLI on a macOS host and
/// is recorded by the T3 lane, and the provider source is the opt-in
/// plugin point (FENCE: no integrations in this milestone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialSource {
    /// An environment variable by name.
    Env {
        /// The variable name (`HBR_SECRET_*` by convention).
        name: String,
    },
    /// A file whose bytes are the credential, mode 0600 enforced (A3).
    File {
        /// The credential file path.
        path: PathBuf,
    },
    /// The macOS Keychain via the `security` CLI (T3: macOS only).
    Keychain {
        /// The Keychain service name.
        service: String,
        /// The Keychain account name.
        account: String,
    },
    /// An external provider plugin (`op`, Vault, a cloud secret
    /// manager) by plugin id — the interface, never an integration.
    Provider {
        /// The plugin id.
        id: String,
    },
}

impl fmt::Display for CredentialSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialSource::Env { name } => write!(formatter, "env:{name}"),
            CredentialSource::File { path } => write!(formatter, "file:{}", path.display()),
            CredentialSource::Keychain { service, account } => {
                write!(formatter, "keychain:{service}/{account}")
            }
            CredentialSource::Provider { id } => write!(formatter, "provider:{id}"),
        }
    }
}

/// Reads a credential file as a [`Secret`], refusing permissive modes
/// (A3: "Credential files with permissive modes are refused with a
/// fix."). The mode check is the real `stat` syscall: any group/other
/// permission bit (or the executable bits) set on the file refuses the
/// read with `HBR-0414`, whose remediation carries the exact fix.
///
/// # Errors
///
/// [`ModelError::CredentialUnreadable`] (`HBR-0415`) when the file is
/// missing or unreadable, [`ModelError::CredentialModeRefused`]
/// (`HBR-0414`) when the mode is permissive.
#[cfg(unix)]
pub fn read_credential_file(path: &Path) -> Result<Secret<Vec<u8>>, ModelError> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = std::fs::metadata(path).map_err(|error| ModelError::CredentialUnreadable {
        origin: format!("file:{}", path.display()),
        detail: error.to_string(),
    })?;
    let mode = metadata.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(ModelError::CredentialModeRefused {
            origin: format!("file:{}", path.display()),
            mode: format!("{mode:04o}"),
        });
    }
    let bytes = std::fs::read(path).map_err(|error| ModelError::CredentialUnreadable {
        origin: format!("file:{}", path.display()),
        detail: error.to_string(),
    })?;
    Ok(Secret::new(bytes))
}

/// A resolved signing credential (A4): the certificate fingerprint and
/// the entitlements digest are the only fields a signing action keys on;
/// the private key bytes live in the [`Secret`] and have no path into an
/// action key, an argv, or a log line.
pub struct SigningCredential {
    fingerprint: String,
    entitlements_digest: String,
    key: Secret<Vec<u8>>,
}

impl SigningCredential {
    /// Builds a signing credential from its fingerprint, the
    /// entitlements digest and the private key bytes.
    #[must_use]
    pub fn new(fingerprint: String, entitlements_digest: String, key: Secret<Vec<u8>>) -> Self {
        SigningCredential {
            fingerprint,
            entitlements_digest,
            key,
        }
    }

    /// The fields a signing action keys on (A4): "Signing actions key on
    /// the certificate fingerprint and entitlements, never on private
    /// key bytes." This is the only projection of the credential into
    /// the keying domain.
    #[must_use]
    pub fn keying_fields(&self) -> (&str, &str) {
        (&self.fingerprint, &self.entitlements_digest)
    }

    /// The guarded private key bytes (the explicit [`Secret::expose`]
    /// reveal; the bytes never reach a key, an argv or a log).
    #[must_use]
    pub fn key(&self) -> &Secret<Vec<u8>> {
        &self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A4, quoted verbatim: "Signing actions key on the certificate
    /// fingerprint and entitlements, never on private key bytes."
    #[test]
    fn a4_signing_actions_key_on_fingerprint_and_entitlements_never_private_key_bytes() {
        let key_bytes = b"private key bytes that must never key an action".to_vec();
        let credential = SigningCredential::new(
            "SHA1:AB12CD34".to_owned(),
            "entitlements-digest-ff00".to_owned(),
            Secret::new(key_bytes.clone()),
        );
        let (fingerprint, entitlements) = credential.keying_fields();
        assert_eq!(fingerprint, "SHA1:AB12CD34");
        assert_eq!(entitlements, "entitlements-digest-ff00");
        let rendered = format!("{fingerprint} {entitlements}");
        assert!(
            !rendered.contains("private key bytes"),
            "the keying fields carry no private key bytes"
        );
        // The only path to the bytes is the guarded reveal.
        assert_eq!(credential.key().expose().as_slice(), key_bytes.as_slice());
    }
}
