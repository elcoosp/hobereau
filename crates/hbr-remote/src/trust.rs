//! The poisoning defense (HM-98 scope: "signed action-result entries
//! from trusted writers, enforcement option, verify sampling, quarantine;
//! namespaces by toolchain fingerprint"): action results on a SHARED
//! cache are an attack surface — any writer on the network can publish a
//! result that never ran, or ran from tampered inputs. Every result
//! carries a writer signature (a keyed BLAKE3 tag over the canonical
//! entry bytes); the reader's [`PoisonGuard`] admits only entries that
//! verify under a registered writer INSIDE the guard's namespace — the
//! toolchain fingerprint, so a result sealed for one toolchain never
//! serves another — and journals every refused entry as a poisoning
//! suspect (`HBR-1909`).
//!
//! The signing primitive is keyed BLAKE3 (`blake3::Hasher::new_keyed`):
//! the writer set is small and operators rotate secrets, so the trust
//! model is symmetric writer keys, each held in the secrets layer's
//! [`Secret`] wrapper (zeroized on drop, unformattable).
//! Asymmetric signatures are the follow-up if writer sets grow
//! untrusted — the codec's canonical bytes are the stable seam.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use blake3::Hasher;
use hbr_events::{Event, EventSink};
use hbr_model::Secret;

use crate::error::{RemoteError, RemoteResult};
use crate::reapi::build::bazel::remote::execution::v2 as reapi;

/// The `prost_types::Any` type URL the writer signature rides under
/// (inside `ExecutedActionMetadata.auxiliary_metadata` — the documented
/// free-form slot for extra metadata; the signature therefore travels
/// with the result on the real wire, not in a side channel).
pub const SIGNATURE_TYPE_URL: &str = "type.googleapis.com/hbr.poison.v1.WriterSignature";

/// The JSON envelope inside the `Any` value (serde is already the crate's
/// codec for persisted documents).
#[derive(serde::Serialize, serde::Deserialize)]
struct SignatureEnvelope {
    namespace: String,
    writer_id: String,
    tag: String,
}

/// One trusted writer: a stable id and the 32-byte key the writer seals
/// entries with (held in [`Secret`] — no `Display`, no `Debug`, zeroized
/// on drop, HM-79). Not `Clone` (the wrapped `Secret` cannot be): the
/// store owns its writers.
pub struct WriterKey {
    id: String,
    secret: Secret<[u8; 32]>,
}

impl WriterKey {
    /// Wraps a writer key.
    #[must_use]
    pub fn new(id: impl Into<String>, key: [u8; 32]) -> Self {
        Self {
            id: id.into(),
            secret: Secret::new(key),
        }
    }

    /// The writer id the entries name.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// The trust store: the writers whose entries the guard admits.
#[derive(Default)]
pub struct TrustedWriters {
    keys: BTreeMap<String, WriterKey>,
}

impl TrustedWriters {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers one writer.
    #[must_use]
    pub fn with_writer(mut self, writer: WriterKey) -> Self {
        self.keys.insert(writer.id().to_owned(), writer);
        self
    }

    /// The key of a registered writer, `None` for an unknown id.
    fn key_for(&self, id: &str) -> Option<&Secret<[u8; 32]>> {
        self.keys.get(id).map(|writer| &writer.secret)
    }
}

/// The writer signature over one entry: the keyed BLAKE3 tag of the
/// canonical bytes `namespace || 0x00 || writer_id || 0x00 || payload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedEntry {
    /// The namespace the entry was sealed under (the toolchain
    /// fingerprint — a result sealed for one toolchain never serves
    /// another).
    pub namespace: String,
    /// The writer that sealed the entry.
    pub writer_id: String,
    /// The 32-byte keyed tag, hex-encoded.
    pub tag: String,
}

impl SignedEntry {
    /// Seals `payload` under the writer's key: the canonical signing
    /// input is `namespace || 0x00 || writer_id || 0x00 || payload`.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WriterSignatureInvalid`] when `writer_id` is not
    /// registered in `writers` (`HBR-1908`): nothing seals under an
    /// unknown writer.
    pub fn seal(
        namespace: &str,
        writer_id: &str,
        payload: &[u8],
        writers: &TrustedWriters,
    ) -> RemoteResult<Self> {
        let key =
            writers
                .key_for(writer_id)
                .ok_or_else(|| RemoteError::WriterSignatureInvalid {
                    detail: format!("writer {writer_id:?} is not registered in the trust store"),
                })?;
        Ok(Self {
            namespace: namespace.to_owned(),
            writer_id: writer_id.to_owned(),
            tag: hex_tag(key, namespace, writer_id, payload),
        })
    }

    /// Verifies the entry's tag against the writer's registered key.
    /// `payload` is the bytes the tag commits to.
    #[must_use]
    pub fn verify(&self, payload: &[u8], writers: &TrustedWriters) -> TrustVerdict {
        if let Some(expected) = writers.key_for(&self.writer_id) {
            let computed = hex_tag(expected, &self.namespace, &self.writer_id, payload);
            // Constant-time comparison: the tag commits to the payload,
            // so an early-exit compare is a timing side channel.
            if fixed_time_eq(computed.as_bytes(), self.tag.as_bytes()) {
                TrustVerdict::Accepted
            } else {
                TrustVerdict::BadSignature
            }
        } else {
            TrustVerdict::UnknownWriter
        }
    }

    /// The strict typed admission: `Ok(())` for an accepted entry, the
    /// typed refusal otherwise (`HBR-1908` bad signature or unknown
    /// writer, `HBR-1912` foreign namespace).
    ///
    /// # Errors
    ///
    /// [`RemoteError::WriterSignatureInvalid`] and
    /// [`RemoteError::ForeignNamespace`] as above.
    pub fn require(
        &self,
        payload: &[u8],
        namespace: &str,
        writers: &TrustedWriters,
    ) -> RemoteResult<()> {
        if self.namespace != namespace {
            return Err(RemoteError::ForeignNamespace {
                detail: format!(
                    "the entry names {:?} and the guard trusts {:?}",
                    self.namespace, namespace
                ),
            });
        }
        match self.verify(payload, writers) {
            TrustVerdict::Accepted => Ok(()),
            TrustVerdict::BadSignature => Err(RemoteError::WriterSignatureInvalid {
                detail: format!(
                    "writer {:?} re-computes a different tag over the payload",
                    self.writer_id
                ),
            }),
            TrustVerdict::UnknownWriter => Err(RemoteError::WriterSignatureInvalid {
                detail: format!(
                    "writer {:?} is not registered in the trust store",
                    self.writer_id
                ),
            }),
            TrustVerdict::MissingSignature => Err(RemoteError::WriterSignatureInvalid {
                detail: "the entry carries no signature".to_owned(),
            }),
        }
    }
}

/// The enforcement option (HM-98 scope): `Off` keeps the legacy posture
/// (every entry is admitted), `Strict` verifies every entry, `Sampled`
/// verifies a deterministic fraction of the entries — the entry key
/// decides, so the same entry always samples the same way on every
/// host (never wall-clock, ROADMAP C.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enforcement {
    /// No verification: the shared cache is trusted (the pre-HM-98
    /// posture; honest only on networks where the cache is private).
    Off,
    /// Every entry verifies; an unverified entry is refused.
    Strict,
    /// Verify the sampled fraction of entries (`rate_pct` 0..=100); the
    /// sample is keyed by the entry key, so it is deterministic across
    /// hosts and reruns.
    Sampled {
        /// The percentage of entries that verify.
        rate_pct: u8,
    },
}

impl Enforcement {
    /// Whether `key` samples into the verified set.
    ///
    /// # Panics
    ///
    /// Never: the slice index is over the fixed 32-byte BLAKE3 output,
    /// and the first four bytes always exist (the `expect` documents the
    /// invariant, it cannot fire).
    #[must_use]
    pub fn samples(self, key: &str) -> bool {
        match self {
            Self::Off => false,
            Self::Strict => true,
            Self::Sampled { rate_pct } => {
                let rate = u32::from(rate_pct.min(100)) * 100;
                // The first four bytes of the keyed-entry hash against a
                // 0..=10000 threshold: rate% of keys sample, deterministically.
                let hash = Hasher::new().update(key.as_bytes()).finalize();
                let bytes = hash.as_bytes();
                let word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                (word % 10_000) < rate
            }
        }
    }
}

/// The verdict of one admission check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustVerdict {
    /// The entry verifies under a registered writer.
    Accepted,
    /// The tag does not re-compute over the payload.
    BadSignature,
    /// The writer is not in the trust store.
    UnknownWriter,
    /// The entry carries no signature at all.
    MissingSignature,
}

/// The poisoning guard: admits or refuses action-result entries and
/// journals every refusal as a poisoning suspect (`HBR-1909`). The guard
/// owns the enforcement option, the trust store, the reader's namespace
/// and — when the caller names a cache root — the quarantine convention:
/// refused entries' bytes are written under
/// `<root>/quarantine/poison/<key>.rejected` for operator inspection
/// (the HM-97 A1 quarantine directory's poisoning sub-directory).
pub struct PoisonGuard {
    namespace: String,
    enforcement: Enforcement,
    writers: TrustedWriters,
    sink: Arc<dyn EventSink>,
    quarantine_root: Option<PathBuf>,
}

impl PoisonGuard {
    /// Builds a guard.
    #[must_use]
    pub fn new(
        namespace: impl Into<String>,
        enforcement: Enforcement,
        writers: TrustedWriters,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            enforcement,
            writers,
            sink,
            quarantine_root: None,
        }
    }

    /// Names the cache root the quarantine convention writes under.
    #[must_use]
    pub fn with_quarantine_root(mut self, root: PathBuf) -> Self {
        self.quarantine_root = Some(root);
        self
    }

    /// The reader's namespace (the toolchain fingerprint).
    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Admits one entry: `true` when the entry may be used, `false` when
    /// it is refused — refused entries are journaled as poisoning
    /// suspects (`HBR-1909`), with the verdict in the message.
    ///
    /// `entry` is `None` when the wire carried no signature at all
    /// (A2's "missing writer signature"); `payload` is the bytes the
    /// signature commits to (the serialized action result); `key` is the
    /// stable entry key the sampler decides on.
    #[must_use]
    pub fn admit(&self, key: &str, entry: Option<&SignedEntry>, payload: &[u8]) -> bool {
        match self.enforcement {
            Enforcement::Off => true,
            Enforcement::Strict | Enforcement::Sampled { .. } => {
                if !self.enforcement.samples(key) {
                    return true;
                }
                let outcome: Result<(), (&str, &str)> = match entry {
                    None => Err(("(none)", "the entry carries no signature")),
                    Some(entry) if entry.namespace != self.namespace => {
                        let writer = entry.writer_id.as_str();
                        Err((writer, "the entry names a foreign namespace"))
                    }
                    Some(entry) => {
                        let writer = entry.writer_id.as_str();
                        match entry.verify(payload, &self.writers) {
                            TrustVerdict::Accepted => Ok(()),
                            TrustVerdict::BadSignature => Err((
                                writer,
                                "the writer tag does not re-compute over the payload",
                            )),
                            TrustVerdict::UnknownWriter => {
                                Err((writer, "the writer is not registered in the trust store"))
                            }
                            TrustVerdict::MissingSignature => {
                                Err((writer, "the entry carries no signature"))
                            }
                        }
                    }
                };
                let (writer, reason) = match outcome {
                    Ok(()) => return true,
                    Err(pair) => pair,
                };
                self.quarantine(key, entry, payload);
                self.journal_suspect(key, writer, reason);
                false
            }
        }
    }

    /// Writes the refused bytes under the quarantine convention (best
    /// effort: a quarantine failure never upgrades a refusal into an
    /// error — the verdict stands, the journal notes it).
    fn quarantine(&self, key: &str, entry: Option<&SignedEntry>, payload: &[u8]) {
        let Some(root) = self.quarantine_root.as_ref() else {
            return;
        };
        let dir = root.join("quarantine").join("poison");
        let _ = std::fs::create_dir_all(&dir);
        let mut bytes = Vec::with_capacity(payload.len() + 128);
        bytes.extend_from_slice(payload);
        if let Some(entry) = entry {
            bytes.extend_from_slice(b"\n-- signature --\n");
            let envelope = SignatureEnvelope {
                namespace: entry.namespace.clone(),
                writer_id: entry.writer_id.clone(),
                tag: entry.tag.clone(),
            };
            bytes.extend_from_slice(&serde_json::to_vec(&envelope).unwrap_or_default());
        }
        let _ = std::fs::write(dir.join(format!("{key}.rejected")), bytes);
    }

    fn journal_suspect(&self, key: &str, writer: &str, reason: &str) {
        self.sink.emit(Event::Diagnostic {
            action_id: String::new(),
            code: "HBR-1909".to_owned(),
            message: format!(
                "an action-result entry was ignored as a poisoning suspect: the entry \
                 {key} sealed by writer {writer} was refused — {reason}"
            ),
        });
    }
}

/// The keyed BLAKE3 tag over the canonical entry bytes.
fn hex_tag(key: &Secret<[u8; 32]>, namespace: &str, writer_id: &str, payload: &[u8]) -> String {
    let mut hasher = Hasher::new_keyed(key.expose());
    hasher.update(namespace.as_bytes());
    hasher.update(&[0x00]);
    hasher.update(writer_id.as_bytes());
    hasher.update(&[0x00]);
    hasher.update(payload);
    hasher.finalize().to_hex().to_string()
}

/// The fixed-time byte compare (the tag check must not leak how many
/// leading bytes matched).
fn fixed_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Attaches `entry` to `result` as the writer signature: an
/// `ExecutedActionMetadata.auxiliary_metadata` `Any` whose value is the
/// JSON envelope. The signature rides the real wire with the result.
pub fn attach_signature(result: &mut reapi::ActionResult, entry: SignedEntry) {
    let envelope = SignatureEnvelope {
        namespace: entry.namespace,
        writer_id: entry.writer_id,
        tag: entry.tag,
    };
    let value = serde_json::to_vec(&envelope).unwrap_or_default();
    let metadata = result
        .execution_metadata
        .get_or_insert_with(Default::default);
    metadata.auxiliary_metadata.push(prost_types::Any {
        type_url: SIGNATURE_TYPE_URL.to_owned(),
        value,
    });
}

/// Extracts the writer signature the result carries, `None` when the
/// result is unsigned (A2's "missing writer signature").
#[must_use]
pub fn extract_signature(result: &reapi::ActionResult) -> Option<SignedEntry> {
    let metadata = result.execution_metadata.as_ref()?;
    let any = metadata
        .auxiliary_metadata
        .iter()
        .find(|any| any.type_url == SIGNATURE_TYPE_URL)?;
    let envelope: SignatureEnvelope = serde_json::from_slice(&any.value).ok()?;
    Some(SignedEntry {
        namespace: envelope.namespace,
        writer_id: envelope.writer_id,
        tag: envelope.tag,
    })
}

/// Strips the writer signature from the result (the canonical payload
/// both sides sign and verify over — the sealed bytes minus the
/// signature itself). When the metadata held nothing but the signature,
/// the whole `execution_metadata` normalizes back to `None`, so the
/// stripped bytes encode identically to the clean result the writer
/// sealed.
pub fn strip_signature(result: &mut reapi::ActionResult) {
    if let Some(metadata) = result.execution_metadata.as_mut() {
        metadata
            .auxiliary_metadata
            .retain(|any| any.type_url != SIGNATURE_TYPE_URL);
        if *metadata == reapi::ExecutedActionMetadata::default() {
            result.execution_metadata = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_events::Event;

    /// A capture sink for the suspect-journal assertions.
    #[derive(Default)]
    struct CaptureSink(std::sync::Mutex<Vec<Event>>);

    impl EventSink for CaptureSink {
        fn emit(&self, event: Event) {
            self.0.lock().expect("sink mutex").push(event);
        }
    }

    fn writers() -> TrustedWriters {
        TrustedWriters::new().with_writer(WriterKey::new("ci-writer", [7_u8; 32]))
    }

    /// Sealing under an unknown writer refuses (HBR-1908); a sealed
    /// entry verifies against its payload and refuses a tampered one.
    #[test]
    fn entries_seal_and_verify_under_registered_writers() {
        let writers = writers();
        let entry =
            SignedEntry::seal("fp-toolchain", "ci-writer", b"payload", &writers).expect("seals");
        assert_eq!(entry.verify(b"payload", &writers), TrustVerdict::Accepted);
        assert_eq!(
            entry.verify(b"tampered", &writers),
            TrustVerdict::BadSignature
        );
        assert!(SignedEntry::seal("fp", "intruder", b"p", &writers).is_err());
    }

    /// The namespace mismatch refuses with the typed HBR-1912.
    #[test]
    fn foreign_namespaces_refuse() {
        let writers = writers();
        let entry = SignedEntry::seal("fp-other", "ci-writer", b"payload", &writers)
            .expect("seals under its own namespace");
        let error = entry
            .require(b"payload", "fp-toolchain", &writers)
            .expect_err("a foreign namespace refuses");
        assert!(matches!(error, RemoteError::ForeignNamespace { .. }));
    }

    /// The sampler is deterministic per key and hits the requested rate.
    #[test]
    fn the_sampler_is_deterministic_per_key() {
        let sampled = Enforcement::Sampled { rate_pct: 50 };
        assert_eq!(sampled.samples("entry-key"), sampled.samples("entry-key"));
        assert!(!Enforcement::Off.samples("entry-key"));
        assert!(Enforcement::Strict.samples("entry-key"));
        // Rate 0 never samples; rate 100 always samples.
        assert!(!Enforcement::Sampled { rate_pct: 0 }.samples("entry-key"));
        assert!(Enforcement::Sampled { rate_pct: 100 }.samples("entry-key"));
        // The empirical rate over many keys lands near the request.
        let hits = (0..1000_u32)
            .map(|n| sampled.samples(&format!("key-{n}")))
            .filter(|hit| *hit)
            .count();
        assert!(
            (350..650).contains(&hits),
            "the sampled rate lands near 50%: {hits}/1000"
        );
    }

    /// The suspect journal: a refused entry journals one `HBR-1909`
    /// diagnostic carrying the verdict; an admitted one journals nothing.
    #[test]
    fn refused_entries_journal_a_poisoning_suspect() {
        let sink = Arc::new(CaptureSink::default());
        let guard = PoisonGuard::new("fp-toolchain", Enforcement::Strict, writers(), sink.clone());
        // Missing signature (A2's "missing writer signature").
        assert!(!guard.admit("entry-a", None, b"payload"));
        // Bad signature.
        let entry = SignedEntry {
            namespace: "fp-toolchain".to_owned(),
            writer_id: "ci-writer".to_owned(),
            tag: "00".repeat(64),
        };
        assert!(!guard.admit("entry-b", Some(&entry), b"payload"));
        // Foreign namespace.
        let foreign =
            SignedEntry::seal("fp-other", "ci-writer", b"payload", &writers()).expect("seals");
        assert!(!guard.admit("entry-c", Some(&foreign), b"payload"));
        let codes: Vec<String> = sink
            .0
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::Diagnostic { code, .. } => Some(code.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(codes, ["HBR-1909"; 3], "one suspect per refused entry");
        // An accepted entry journals nothing.
        let good =
            SignedEntry::seal("fp-toolchain", "ci-writer", b"good", &writers()).expect("seals");
        assert!(guard.admit("entry-d", Some(&good), b"good"));
        assert_eq!(sink.0.lock().expect("sink mutex").len(), 3);
    }

    /// Enforcement off admits everything (the legacy posture), sampled
    /// entries skip verification when they do not sample.
    #[test]
    fn enforcement_off_admits_and_sampled_skips_unsampled() {
        let sink = Arc::new(CaptureSink::default());
        let off = PoisonGuard::new("fp", Enforcement::Off, TrustedWriters::new(), sink.clone());
        assert!(off.admit("key", None, b"payload"), "off admits anything");
        // A sampled guard with rate 0 never verifies, so it admits the
        // unsigned entry too.
        let never = PoisonGuard::new(
            "fp",
            Enforcement::Sampled { rate_pct: 0 },
            TrustedWriters::new(),
            sink.clone(),
        );
        assert!(never.admit("key", None, b"payload"));
        assert_eq!(sink.0.lock().expect("sink mutex").len(), 0);
    }

    /// The tag compare is fixed-time: differing tails do not shortcut.
    #[test]
    fn the_compare_is_fixed_time() {
        assert!(fixed_time_eq(b"abcd", b"abcd"));
        assert!(!fixed_time_eq(b"abcd", b"abce"));
        assert!(!fixed_time_eq(b"abc", b"abcd"));
    }
}
