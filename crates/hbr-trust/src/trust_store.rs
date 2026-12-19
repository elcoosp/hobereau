//! The digest-keyed trust store (HM-52 A4: "trusted entries are keyed by
//! script digest; editing the script revokes trust").
//!
//! The store persists as append-friendly TOML at the caller-chosen path
//! (the orchestrator points it at `<repo>/.hobereau/trust.toml`): a
//! `schema_version` marker plus one `[[entry]]` table per trusted script.
//! Entries are keyed by the BLAKE3 digest of the verbatim script body
//! ([`TrustStore::script_digest`]) — editing the script changes the
//! digest, so the old entry can never clear the edited script (the trust
//! is in the bytes, not in a name).

use std::collections::BTreeMap;
use std::path::Path;

use hbr_fs::{Digest, write_atomic};

use crate::error::{TrustError, TrustResult};

/// The persisted schema version. Readers reject versions they do not know
/// and tolerate unknown fields (forward compatibility, the A.6 convention).
pub const TRUST_STORE_SCHEMA_VERSION: u32 = 1;

/// One trusted script entry: the digest it was trusted under and the
/// caller's note (who decided it, never wall-clock — C.3: nothing keyed
/// or persisted carries timestamps).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustEntry {
    /// The script digest (64 lowercase hex characters).
    pub digest: String,
    /// The caller's free-form note (`"trusted by alice for gen-headers"`).
    pub note: String,
}

/// The set of trusted script digests (HM-52 A4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    entries: BTreeMap<String, TrustEntry>,
}

impl TrustStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        TrustStore {
            entries: BTreeMap::new(),
        }
    }

    /// The digest of a verbatim script body (domain-separated BLAKE3 so a
    /// script body can never collide with a digest of some other artifact
    /// class).
    #[must_use]
    pub fn script_digest(body: &str) -> Digest {
        Digest::domain("hbr-trust/script-v1", body.as_bytes())
    }

    /// Loads the store from `path`. A missing file is an empty store (the
    /// honest first-run state); an unparsable or wrong-version file is
    /// the typed `HBR-2805`.
    ///
    /// # Errors
    ///
    /// [`TrustError::TrustStoreCorrupt`] when the file exists but does not
    /// parse as the documented shape or carries an unsupported schema
    /// version.
    pub fn load(path: &Path) -> TrustResult<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TrustStore::new());
            }
            Err(error) => {
                return Err(TrustError::TrustStoreCorrupt {
                    detail: format!("{} is unreadable: {error}", path.display()),
                });
            }
        };
        Self::from_toml(&text)
    }

    /// Parses the store from its TOML text (the `load` parser, exposed
    /// for tests and callers that hold the text already).
    ///
    /// # Errors
    ///
    /// [`TrustError::TrustStoreCorrupt`] on any parse or shape failure.
    pub fn from_toml(text: &str) -> TrustResult<Self> {
        #[derive(serde::Deserialize)]
        struct StoreToml {
            schema_version: Option<u32>,
            #[serde(default)]
            entry: Vec<EntryToml>,
        }
        #[derive(serde::Deserialize)]
        struct EntryToml {
            digest: String,
            #[serde(default)]
            note: String,
        }

        let store: StoreToml =
            toml::from_str(text).map_err(|error| TrustError::TrustStoreCorrupt {
                detail: error.to_string(),
            })?;
        if let Some(version) = store.schema_version
            && version != TRUST_STORE_SCHEMA_VERSION
        {
            return Err(TrustError::TrustStoreCorrupt {
                detail: format!(
                    "unsupported schema version {version} (this reader knows \
                     {TRUST_STORE_SCHEMA_VERSION})"
                ),
            });
        }
        let mut entries = BTreeMap::new();
        for entry in store.entry {
            if let Err(detail) = check_digest(&entry.digest) {
                return Err(TrustError::TrustStoreCorrupt { detail });
            }
            entries.insert(
                entry.digest.clone(),
                TrustEntry {
                    digest: entry.digest,
                    note: entry.note,
                },
            );
        }
        Ok(TrustStore { entries })
    }

    /// Persists the store to `path` atomically (`hbr_fs::write_atomic`).
    ///
    /// # Errors
    ///
    /// [`TrustError::TrustStoreCorrupt`] when the atomic write fails.
    pub fn save(&self, path: &Path) -> TrustResult<()> {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "schema_version = {TRUST_STORE_SCHEMA_VERSION}");
        for entry in self.entries.values() {
            let _ = writeln!(
                out,
                "\n[[entry]]\ndigest = \"{}\"\nnote = \"{}\"",
                entry.digest,
                escape_basic(&entry.note),
            );
        }
        write_atomic(path, out.as_bytes()).map_err(|error| TrustError::TrustStoreCorrupt {
            detail: format!("{} is unwritable: {error}", path.display()),
        })
    }

    /// Trusts `digest` with `note`; re-trusting the same digest replaces
    /// the note (the key set is the contract).
    pub fn trust(&mut self, digest: &Digest, note: impl Into<String>) {
        let hex = digest.to_hex();
        self.entries.insert(
            hex.clone(),
            TrustEntry {
                digest: hex,
                note: note.into(),
            },
        );
    }

    /// Revokes `digest`; returns whether an entry was removed.
    pub fn revoke(&mut self, digest: &Digest) -> bool {
        self.entries.remove(&digest.to_hex()).is_some()
    }

    /// Whether `digest` is trusted (HM-52 A4: the digest IS the key).
    #[must_use]
    pub fn is_trusted(&self, digest: &Digest) -> bool {
        self.entries.contains_key(&digest.to_hex())
    }

    /// The entries, sorted by digest.
    #[must_use]
    pub fn entries(&self) -> Vec<&TrustEntry> {
        self.entries.values().collect()
    }

    /// The number of trusted entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the store trusts nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Validates one stored digest string: 64 lowercase hex characters.
fn check_digest(hex: &str) -> Result<(), String> {
    if hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Ok(());
    }
    Err(format!(
        "entry digest {hex:?} is not 64 lowercase hex characters"
    ))
}

/// Escapes the TOML basic-string metacharacters of a note.
fn escape_basic(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_entries_through_toml() {
        let mut store = TrustStore::new();
        let digest = TrustStore::script_digest("echo hi\n");
        store.trust(&digest, "trusted by the session for \"gen\"");
        store.trust(&TrustStore::script_digest("echo bye\n"), "rule");
        assert_eq!(store.len(), 2);

        let text = {
            let path = std::env::temp_dir().join(format!(
                "hbr-trust-store-{}-{}",
                std::process::id(),
                line!()
            ));
            store.save(&path).expect("saves");
            std::fs::read_to_string(&path).expect("reads back")
        };
        let loaded = TrustStore::from_toml(&text).expect("parses");
        assert_eq!(loaded, store);
        assert!(loaded.is_trusted(&digest));
    }

    #[test]
    fn editing_the_script_revokes_trust() {
        let mut store = TrustStore::new();
        let original = TrustStore::script_digest("echo hi\n");
        store.trust(&original, "ok");
        let edited = TrustStore::script_digest("echo hi; rm -rf /\n");
        assert!(store.is_trusted(&original));
        assert!(
            !store.is_trusted(&edited),
            "the edited digest is a different key: trust is revoked"
        );
    }

    #[test]
    fn missing_file_is_an_empty_store_and_corrupt_refuses() {
        let missing = TrustStore::load(Path::new("/nonexistent-hbr-trust-path/trust.toml"))
            .expect("missing is empty");
        assert!(missing.is_empty());

        let corrupt = TrustStore::from_toml("schema_version = 9\n");
        assert_eq!(
            corrupt
                .expect_err("unknown version")
                .diagnostic()
                .code()
                .to_string(),
            "HBR-2805"
        );
        let bad_digest = TrustStore::from_toml("[[entry]]\ndigest = \"nothex\"\n");
        assert_eq!(
            bad_digest
                .expect_err("bad digest")
                .diagnostic()
                .code()
                .to_string(),
            "HBR-2805"
        );
    }
}
