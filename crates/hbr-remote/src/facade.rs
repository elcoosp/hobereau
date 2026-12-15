//! The cache facade (HM-97 scope: "Lookup order local then remote; hit
//! verified, materialized into local CAS, journaled tier=L2; async
//! uploads; retries, timeouts, offline mode" — slice a lands the lookup
//! order, the verified fetch with quarantine, the outage degradation and
//! the persisted digest mapping; the async-upload and retry/timeout
//! policies ride their slices). The facade is written against the
//! [`crate::backend::BlobBackend`] seam and the real `hbr-cas` store; the
//! remote tier journals through [`hbr_events`] (`CacheTier::Remote`, the
//! schema's documented "remote" tier — the pin's tier=L2).

use std::sync::Arc;

use hbr_cas::{CasStore, Digest, Get};
use hbr_diag::codes::{REMOTE_REMOTE_BACKEND_UNREACHABLE, REMOTE_REMOTE_DIGEST_MISMATCH};
use hbr_events::{CacheTier, Event, EventSink};

use crate::backend::BlobBackend;
use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::{RemoteError, RemoteResult};
use crate::mapping::DigestMap;

/// The outcome of one [`RemoteCache::fetch`] — the honest verdict the
/// caller builds on (A1's "falls back to local execution" is the
/// `Quarantined` variant: an `Ok`, never a build failure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchOutcome {
    /// The local CAS held the blob; nothing crossed the wire.
    LocalHit,
    /// The remote tier served a verified blob, materialized into the
    /// local CAS (A2). Carries the negotiated function and the size.
    RemoteHit {
        /// The digest function the hit was negotiated to.
        negotiated: DigestFunction,
        /// The blob size in bytes.
        size: u64,
    },
    /// Neither tier held the blob (an honest miss, including the
    /// unreachable-backend degradation of A3 and the no-mapping
    /// SHA-256 miss of ADR-0030 decision 3).
    Miss,
    /// The remote bytes failed content verification: they are quarantined
    /// under the CAS root's quarantine convention and the local tier is
    /// the fallback (A1).
    Quarantined,
}

/// The outcome of one [`RemoteCache::push`] — the sharing direction of
/// "Share cache across machines" (uploads are synchronous in slice a;
/// the async-upload policy is a later slice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushOutcome {
    /// The blob was uploaded under the negotiated key.
    Pushed {
        /// The digest function the upload was keyed with.
        negotiated: DigestFunction,
    },
    /// The blob is not in the local CAS; nothing was pushed.
    LocalMiss,
    /// The backend was unreachable: the push degraded to local-only with
    /// one journaled warning (the A3 contract applies to the sharing
    /// direction too — no build failure).
    LocalOnly,
}

/// The local-then-remote cache facade: the real `hbr-cas` store is the
/// first tier, the negotiated backend the second; every remote byte is
/// content-verified against both digests before use.
pub struct RemoteCache<'a> {
    local: &'a CasStore,
    backend: Arc<dyn BlobBackend>,
    sink: Arc<dyn EventSink>,
    map: DigestMap,
    offline: bool,
}

impl<'a> RemoteCache<'a> {
    /// Opens the facade over one store: the digest map rides the store's
    /// cache root (`<root>/remote/digest-map.json`, ADR-0030 decision 3).
    ///
    /// # Errors
    ///
    /// [`RemoteError::DigestMapInvalid`] when the persisted map does not
    /// read (`HBR-1904`).
    pub fn open(
        local: &'a CasStore,
        backend: Arc<dyn BlobBackend>,
        sink: Arc<dyn EventSink>,
    ) -> RemoteResult<Self> {
        let map = DigestMap::open(local.root())?;
        Ok(Self {
            local,
            backend,
            sink,
            map,
            offline: false,
        })
    }

    /// Sets the offline mode (the scope line's "offline mode"): the
    /// remote tier is skipped entirely — no wire traffic, no outage
    /// warnings, honest local-only outcomes. The flag is a constructor
    /// decision; the local tier keeps working.
    #[must_use]
    pub const fn with_offline(mut self, offline: bool) -> Self {
        self.offline = offline;
        self
    }

    /// Looks one blob up: local first, remote second (A2). `size` is the
    /// blob size the caller's metadata carries — the REAPI `Digest` shape
    /// is hash plus size, and the HTTP lane's path needs both.
    ///
    /// # Errors
    ///
    /// Only local-store failures (`HBR-1906`) and protocol refusals
    /// (`HBR-1903`, `HBR-1905`) surface as errors; an unreachable backend
    /// (A3) and a quarantined mismatch (A1) degrade to honest outcomes.
    pub fn fetch(&mut self, digest: &Digest, size: u64) -> RemoteResult<FetchOutcome> {
        if !matches!(self.local.get_content(digest)?, Get::Miss) {
            return Ok(FetchOutcome::LocalHit);
        }
        if self.offline {
            self.emit_cache_miss(digest);
            return Ok(FetchOutcome::Miss);
        }
        let function = self.backend.digest_function();
        let key = match function {
            DigestFunction::Blake3 => digest.to_hex(),
            DigestFunction::Sha256 => {
                if let Some(sha) = self.map.lookup_sha256(&digest.to_hex()) {
                    sha.to_owned()
                } else {
                    // ADR-0030 decision 3: without a recorded mapping the
                    // remote key is unknown — an honest miss, never a
                    // full-CAS re-hash and never wire traffic.
                    self.emit_cache_miss(digest);
                    return Ok(FetchOutcome::Miss);
                }
            }
        };
        self.fetch_with_key(digest, size, &key)
    }

    /// Looks one blob up with the remote key the caller's metadata
    /// carries (the traveled SHA-256 digest of the A4 e2e). The bytes are
    /// verified against BOTH digests: the key the server named, and the
    /// caller's BLAKE3 identity once materialized (A1; a poisoned pair
    /// can never enter the local CAS under the wrong name).
    ///
    /// # Errors
    ///
    /// As [`RemoteCache::fetch`].
    pub fn fetch_with_key(
        &mut self,
        digest: &Digest,
        size: u64,
        remote_hash: &str,
    ) -> RemoteResult<FetchOutcome> {
        let function = self.backend.digest_function();
        match self.backend.fetch(remote_hash, size) {
            Ok(Some(bytes)) => {
                let computed = RemoteDigest::of(function, &bytes);
                let blake_ok = Digest::of_bytes(&bytes) == *digest;
                if computed.hash != remote_hash || computed.size != size || !blake_ok {
                    let detail = if computed.hash == remote_hash {
                        format!(
                            "the server keyed {} bytes whose BLAKE3 identity is not {}",
                            bytes.len(),
                            digest.to_hex()
                        )
                    } else {
                        format!(
                            "the server keyed {} bytes the negotiated {} hash {} does not name",
                            bytes.len(),
                            function.as_str(),
                            remote_hash
                        )
                    };
                    let error = RemoteError::DigestMismatch { detail };
                    self.quarantine(&bytes, remote_hash)?;
                    self.emit_diagnostic(
                        REMOTE_REMOTE_DIGEST_MISMATCH,
                        &format!("the fetched blob does not match its digest: {error}"),
                    );
                    return Ok(FetchOutcome::Quarantined);
                }
                self.local.put_content(&bytes)?;
                if function == DigestFunction::Sha256 {
                    // ADR-0030 decision 3: the pair is persisted so the
                    // next push or fetch consults the map, never re-hashes.
                    self.map
                        .record(&digest.to_hex(), remote_hash, computed.size);
                    self.map.persist()?;
                }
                self.sink.emit(Event::CacheHit {
                    action_id: String::new(),
                    key: digest.to_hex(),
                    tier: CacheTier::Remote,
                    cost_ms: None,
                });
                Ok(FetchOutcome::RemoteHit {
                    negotiated: function,
                    size: computed.size,
                })
            }
            Ok(None) => {
                self.emit_cache_miss(digest);
                Ok(FetchOutcome::Miss)
            }
            Err(RemoteError::BackendUnreachable { detail }) => {
                // A3: one journaled warning, no build failure.
                self.emit_diagnostic(
                    REMOTE_REMOTE_BACKEND_UNREACHABLE,
                    &format!("the remote cache backend is unreachable: {detail}"),
                );
                Ok(FetchOutcome::Miss)
            }
            Err(error) => Err(error),
        }
    }

    /// Pushes one local blob to the remote tier (the sharing direction).
    /// The SHA-256 key is computed lazily, exactly when the blob first
    /// crosses the wire, and the mapping is persisted (ADR-0030
    /// decision 2).
    ///
    /// # Errors
    ///
    /// Local-store failures and protocol refusals surface; an unreachable
    /// backend degrades to [`PushOutcome::LocalOnly`] with one journaled
    /// warning.
    pub fn push(&mut self, digest: &Digest) -> RemoteResult<PushOutcome> {
        let bytes = match self.local.get_content(digest)? {
            Get::Hit(bytes) => bytes,
            Get::Miss => return Ok(PushOutcome::LocalMiss),
        };
        if self.offline {
            return Ok(PushOutcome::LocalOnly);
        }
        let function = self.backend.digest_function();
        let key = match function {
            DigestFunction::Blake3 => digest.to_hex(),
            DigestFunction::Sha256 => {
                let computed = RemoteDigest::of(DigestFunction::Sha256, &bytes);
                // ADR-0030 decision 2: the lazy hash is persisted once —
                // the next push or fetch of this blob consults the map.
                self.map
                    .record(&digest.to_hex(), &computed.hash, computed.size);
                self.map.persist()?;
                computed.hash
            }
        };
        match self.backend.put(&key, &bytes) {
            Ok(()) => Ok(PushOutcome::Pushed {
                negotiated: function,
            }),
            Err(RemoteError::BackendUnreachable { detail }) => {
                self.emit_diagnostic(
                    REMOTE_REMOTE_BACKEND_UNREACHABLE,
                    &format!("the remote cache backend is unreachable: {detail}"),
                );
                Ok(PushOutcome::LocalOnly)
            }
            Err(error) => Err(error),
        }
    }

    /// Persists any residual dirty map rows (the explicit close; every
    /// recorded row is also persisted inline, so this is a final no-op
    /// guard for callers that hold the facade open).
    ///
    /// # Errors
    ///
    /// [`RemoteError::StoreFailed`] when the final persist fails.
    pub fn close(mut self) -> RemoteResult<()> {
        self.map.persist()
    }

    /// Writes the offending bytes under the CAS root's quarantine
    /// convention (the HM-10 A4 `quarantine/` directory), named by the
    /// refused key so the operator can inspect what the server sent.
    fn quarantine(&self, bytes: &[u8], refused_key: &str) -> RemoteResult<()> {
        let dir = self.local.root().join("quarantine");
        std::fs::create_dir_all(&dir).map_err(|source| RemoteError::StoreFailed {
            detail: format!("{}: {source}", dir.display()),
        })?;
        let file = dir.join(format!("{refused_key}.rejected"));
        std::fs::write(&file, bytes).map_err(|source| RemoteError::StoreFailed {
            detail: format!("{}: {source}", file.display()),
        })?;
        Ok(())
    }

    fn emit_cache_miss(&self, digest: &Digest) {
        self.sink.emit(Event::CacheMiss {
            action_id: String::new(),
            key: digest.to_hex(),
            tier: CacheTier::Remote,
        });
    }

    fn emit_diagnostic(&self, code: u16, message: &str) {
        self.sink.emit(Event::Diagnostic {
            action_id: String::new(),
            code: format!("HBR-{code:04}"),
            message: message.to_owned(),
        });
    }
}
