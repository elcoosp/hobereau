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
use hbr_diag::codes::{
    REMOTE_REMOTE_BACKEND_UNREACHABLE, REMOTE_REMOTE_DIGEST_MISMATCH, REMOTE_REMOTE_WRITE_REFUSED,
};
use hbr_events::{CacheTier, Event, EventSink};

use crate::backend::BlobBackend;
use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::{RemoteError, RemoteResult};
use crate::mapping::DigestMap;
use crate::policy::{CacheMode, WriteGate};

/// The exchange counters (HM-98 scope: "stats events"): every facade
/// verb counts into its bucket; [`RemoteStats::snapshot`] and
/// [`RemoteCache::emit_stats`] report them (the journal's
/// `hbr.remote.stats` extension event).
#[derive(Debug, Default)]
pub struct RemoteStats {
    /// Fetch attempts through the facade.
    pub fetches: std::sync::atomic::AtomicU64,
    /// Fetches the remote tier served verified.
    pub remote_hits: std::sync::atomic::AtomicU64,
    /// Fetches that missed (local miss + remote miss or refusal).
    pub misses: std::sync::atomic::AtomicU64,
    /// Pushes that reached the wire.
    pub pushes: std::sync::atomic::AtomicU64,
    /// Pushes the cache policy refused before the wire.
    pub push_refusals: std::sync::atomic::AtomicU64,
    /// Pushes the metadata audit refused before the wire.
    pub audit_refusals: std::sync::atomic::AtomicU64,
    /// Fetches whose bytes were quarantined (the digest mismatch).
    pub quarantined: std::sync::atomic::AtomicU64,
}

/// The plain-number snapshot of [`RemoteStats`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RemoteStatsSnapshot {
    /// Fetch attempts.
    pub fetches: u64,
    /// Verified remote hits.
    pub remote_hits: u64,
    /// Honest misses.
    pub misses: u64,
    /// Wire pushes.
    pub pushes: u64,
    /// Policy-refused pushes.
    pub push_refusals: u64,
    /// Audit-refused pushes.
    pub audit_refusals: u64,
    /// Quarantined fetches.
    pub quarantined: u64,
}

impl RemoteStats {
    /// The plain-number snapshot.
    #[must_use]
    pub fn snapshot(&self) -> RemoteStatsSnapshot {
        use std::sync::atomic::Ordering::Relaxed;
        RemoteStatsSnapshot {
            fetches: self.fetches.load(Relaxed),
            remote_hits: self.remote_hits.load(Relaxed),
            misses: self.misses.load(Relaxed),
            pushes: self.pushes.load(Relaxed),
            push_refusals: self.push_refusals.load(Relaxed),
            audit_refusals: self.audit_refusals.load(Relaxed),
            quarantined: self.quarantined.load(Relaxed),
        }
    }
}

/// The `cache remote status` report (the health verbs of HM-98's scope
/// line; the CLI command rides the hbr-cli milestone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStatus {
    /// The configured cache mode.
    pub mode: CacheMode,
    /// The negotiated digest function of the wired backend.
    pub digest_function: DigestFunction,
    /// The operational offline flag.
    pub offline: bool,
    /// The exchange counters so far.
    pub stats: RemoteStatsSnapshot,
}

/// The `cache remote ping` verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PingVerdict {
    /// Whether the backend answered the probe.
    pub reachable: bool,
    /// The digest function the backend keys on.
    pub digest_function: DigestFunction,
}

/// The `cache remote verify` report: one deterministic blob round-trips
/// through the backend (put then fetch, byte-compared).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyReport {
    /// Whether the round-tripped bytes matched.
    pub roundtrip_ok: bool,
    /// The round-trip size in bytes (0 when the policy skipped it).
    pub bytes: u64,
    /// Whether the cache policy skipped the round-trip write (a
    /// read-only mode never writes, A1).
    pub skipped: bool,
}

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
    /// The cache policy refused the write before any wire work (the
    /// HM-98 A1 read-only mode, the off mode, or the CI-ref write gate):
    /// no write RPC is ever issued (A1), and one `HBR-1907` diagnostic
    /// journals the refusal.
    WriteRefused,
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
    /// The cache policy (HM-98 slice a): which directions reach the
    /// remote tier. `Off` subsumes the `with_offline` flag.
    mode: CacheMode,
    /// The CI-ref write gate: when configured, pushes write only from a
    /// ref the allow list admits.
    gate: WriteGate,
    /// The CI ref the push runs under (`refs/heads/main` shape); `None`
    /// outside CI.
    ci_ref: Option<String>,
    /// The metadata audit (HM-98 slice d): when armed, every uploaded
    /// metadata document passes the scan first (A4).
    audit: Option<crate::audit::MetadataAudit>,
    /// The exchange counters (HM-98 slice d's stats events).
    stats: RemoteStats,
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
            mode: CacheMode::ReadWrite,
            gate: WriteGate::permissive(),
            ci_ref: None,
            audit: None,
            stats: RemoteStats::default(),
        })
    }

    /// Arms the metadata audit (HM-98 A4): every uploaded metadata
    /// document passes the no-absolute-path / no-username / no-secret
    /// scan first; a violation refuses the upload typed (`HBR-1911`)
    /// with nothing on the wire.
    #[must_use]
    pub fn with_audit(mut self, audit: crate::audit::MetadataAudit) -> Self {
        self.audit = Some(audit);
        self
    }

    /// Sets the offline mode (the scope line's "offline mode"): the
    /// remote tier is skipped entirely — no wire traffic, no outage
    /// warnings, honest local-only outcomes (the HM-97 `LocalOnly`
    /// degradation). The flag is a constructor decision; the local tier
    /// keeps working. Distinct from the HM-98 policy posture: the
    /// offline flag is operational (the tier is temporarily detached),
    /// the [`RemoteCache::with_mode`] policy refuses writes outright.
    #[must_use]
    pub fn with_offline(mut self, offline: bool) -> Self {
        self.offline = offline;
        self
    }

    /// Sets the cache mode (HM-98 scope: "Modes read|write|readwrite|
    /// off"): the refused direction issues no RPC at all — a read-only
    /// facade never writes, a write-through facade never consults the
    /// remote tier for reads, `Off` detaches the tier entirely (the
    /// refused write is the policy's `WriteRefused`, journaled, never
    /// the outage degradation).
    #[must_use]
    pub fn with_mode(mut self, mode: CacheMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the CI-ref write gate (HM-98 scope: "CI-ref-aware write
    /// gating"): with a configured gate, a push writes only when
    /// `ci_ref` matches the allow list; unconfigured (permissive) gates
    /// admit every ref. The refusal happens before any wire work.
    #[must_use]
    pub fn with_write_gate(mut self, gate: WriteGate) -> Self {
        self.gate = gate;
        self
    }

    /// Sets the CI ref pushes run under (`refs/heads/main` shape, the
    /// CI's checkout ref); `None` outside CI.
    #[must_use]
    pub fn with_ci_ref(mut self, ci_ref: Option<String>) -> Self {
        self.ci_ref = ci_ref;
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
        use std::sync::atomic::Ordering::Relaxed;
        self.stats.fetches.fetch_add(1, Relaxed);
        if !self.mode.reads() {
            // HM-98 slice a: the write-through (`Write`) and detached
            // (`Off`) modes never consult the remote tier for reads —
            // no RPC, an honest miss.
            self.emit_cache_miss(digest);
            return Ok(FetchOutcome::Miss);
        }
        if !matches!(self.local.get_content(digest)?, Get::Miss) {
            return Ok(FetchOutcome::LocalHit);
        }
        if self.offline {
            self.stats.misses.fetch_add(1, Relaxed);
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
                    self.stats.misses.fetch_add(1, Relaxed);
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
                    self.stats
                        .quarantined
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
                self.stats
                    .remote_hits
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(FetchOutcome::RemoteHit {
                    negotiated: function,
                    size: computed.size,
                })
            }
            Ok(None) => {
                self.stats
                    .misses
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
        if self.offline {
            // The HM-97 outage degradation: the tier is operationally
            // detached — local-only, one warning, never a policy
            // refusal.
            return Ok(PushOutcome::LocalOnly);
        }
        if !self.mode.writes() {
            // HM-98 A1: the refused direction issues no write RPC — the
            // policy verdict lands before the store read and the wire.
            return Ok(self.write_refused("the cache mode refuses writes"));
        }
        if !self.gate.allows(self.ci_ref.as_deref().unwrap_or("")) {
            // The CI-ref gate: a configured allow list that the current
            // ref does not match admits nothing (deny by default).
            let detail = match self.ci_ref.as_deref() {
                Some(ci_ref) => format!("the ref {ci_ref} is not on the write allow list"),
                None => "no CI ref is known and the write allow list is configured".to_owned(),
            };
            return Ok(self.write_refused(&detail));
        }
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
            Ok(()) => {
                self.stats
                    .pushes
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(PushOutcome::Pushed {
                    negotiated: function,
                })
            }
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

    /// Pushes one local blob WITH its metadata document (HM-98 A4): the
    /// metadata passes the armed audit scan FIRST — a violation refuses
    /// typed (`HBR-1911`) with nothing on the wire — then the blob and
    /// the audited metadata ride the policy-gated push (the metadata
    /// lands as its own CAS blob under `<blob-hash>.meta.json`, the
    /// sharing-peer's descriptor).
    ///
    /// # Errors
    ///
    /// [`RemoteError::MetadataAuditFailed`] when the scan refuses;
    /// otherwise as [`RemoteCache::push`].
    pub fn push_metadata(
        &mut self,
        digest: &Digest,
        metadata: &serde_json::Value,
    ) -> RemoteResult<PushOutcome> {
        if let Some(Err(error)) = self.audit.as_ref().map(|audit| audit.scan(metadata)) {
            use std::sync::atomic::Ordering::Relaxed;
            self.stats.audit_refusals.fetch_add(1, Relaxed);
            self.emit_diagnostic(
                hbr_diag::codes::REMOTE_REMOTE_METADATA_AUDIT_FAILED,
                &format!("the uploaded metadata failed the audit: {error}"),
            );
            return Err(error);
        }
        let outcome = self.push(digest)?;
        let pushed = matches!(outcome, PushOutcome::Pushed { .. });
        if pushed {
            let metadata_bytes =
                serde_json::to_vec_pretty(metadata).map_err(|source| RemoteError::StoreFailed {
                    detail: format!("the metadata does not serialize: {source}"),
                })?;
            let key = format!("{}.meta.json", digest.to_hex());
            // The metadata is auxiliary to the blob: a wire failure here
            // degrades exactly like the blob push (one journaled warning,
            // the blob is shared).
            if let Err(error) = self.backend.put(&key, &metadata_bytes) {
                if let RemoteError::BackendUnreachable { detail } = error {
                    self.emit_diagnostic(
                        hbr_diag::codes::REMOTE_REMOTE_BACKEND_UNREACHABLE,
                        &format!("the metadata upload degraded to local-only: {detail}"),
                    );
                } else {
                    return Err(error);
                }
            }
        }
        Ok(outcome)
    }

    /// The `cache remote status` report: the configured posture and the
    /// exchange counters so far. Never touches the wire.
    #[must_use]
    pub fn status(&self) -> RemoteStatus {
        RemoteStatus {
            mode: self.mode,
            digest_function: self.backend.digest_function(),
            offline: self.offline,
            stats: self.stats.snapshot(),
        }
    }

    /// The `cache remote ping` probe: the backend is asked whether it
    /// holds the empty blob (every bazel-remote-shaped server does). An
    /// unreachable backend is an honest `reachable: false`, never an
    /// error (the ping IS the outage probe).
    ///
    /// # Errors
    ///
    /// [`RemoteError::ResponseInvalid`] when the backend answers outside
    /// the protocol shape (an outage is NOT an error here).
    pub fn ping(&self) -> RemoteResult<PingVerdict> {
        let function = self.backend.digest_function();
        let empty = RemoteDigest::of(function, b"");
        let reachable = match self.backend.contains(&empty.hash, 0) {
            Ok(hint) => hint,
            Err(RemoteError::BackendUnreachable { .. }) => false,
            Err(error) => return Err(error),
        };
        Ok(PingVerdict {
            reachable,
            digest_function: function,
        })
    }

    /// The `cache remote verify` round-trip: one deterministic blob
    /// (the BLAKE3 of the marker string, repeated to 512 bytes) is put
    /// and fetched back and byte-compared. A read-only policy skips the
    /// round-trip write honestly (A1: no write RPC in read-only mode),
    /// reporting `skipped: true`.
    ///
    /// # Errors
    ///
    /// [`RemoteError::BackendUnreachable`]/[`RemoteError::ResponseInvalid`]
    /// when the wire fails mid-round-trip.
    pub fn verify(&self) -> RemoteResult<VerifyReport> {
        if !self.mode.writes() {
            self.write_refused("the verify round-trip writes and the mode refuses writes");
            return Ok(VerifyReport {
                roundtrip_ok: false,
                bytes: 0,
                skipped: true,
            });
        }
        let seed = RemoteDigest::of(DigestFunction::Blake3, b"hbr-remote-verify-v1");
        let key = seed.hash.clone();
        let mut bytes = Vec::with_capacity(512);
        while bytes.len() < 512 {
            bytes.extend_from_slice(seed.hash.as_bytes());
        }
        self.backend.put(&key, &bytes)?;
        let roundtrip = self.backend.fetch(&key, bytes.len() as u64)?;
        Ok(VerifyReport {
            roundtrip_ok: roundtrip.as_deref() == Some(bytes.as_slice()),
            bytes: bytes.len() as u64,
            skipped: false,
        })
    }

    /// The stats event (HM-98 scope: "stats events"): one
    /// `hbr.remote.stats` extension event carrying the counter snapshot.
    pub fn emit_stats(&self) {
        let snapshot = self.stats.snapshot();
        let mut fields = std::collections::BTreeMap::new();
        let _ = fields.insert(
            "fetches".to_owned(),
            serde_json::Value::from(snapshot.fetches),
        );
        let _ = fields.insert(
            "remote_hits".to_owned(),
            serde_json::Value::from(snapshot.remote_hits),
        );
        let _ = fields.insert(
            "misses".to_owned(),
            serde_json::Value::from(snapshot.misses),
        );
        let _ = fields.insert(
            "pushes".to_owned(),
            serde_json::Value::from(snapshot.pushes),
        );
        let _ = fields.insert(
            "push_refusals".to_owned(),
            serde_json::Value::from(snapshot.push_refusals),
        );
        let _ = fields.insert(
            "audit_refusals".to_owned(),
            serde_json::Value::from(snapshot.audit_refusals),
        );
        let _ = fields.insert(
            "quarantined".to_owned(),
            serde_json::Value::from(snapshot.quarantined),
        );
        self.sink.emit(Event::Extension {
            kind: "hbr.remote.stats".to_owned(),
            fields,
        });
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

    /// The policy refusal (HM-98 A1): one journaled `HBR-1907`
    /// diagnostic, the honest `WriteRefused` outcome, and no wire work —
    /// the caller cannot distinguish a refused write from the outcome
    /// shape alone, so the journal carries the reason.
    fn write_refused(&self, detail: &str) -> PushOutcome {
        use std::sync::atomic::Ordering::Relaxed;
        self.stats.push_refusals.fetch_add(1, Relaxed);
        self.emit_diagnostic(
            REMOTE_REMOTE_WRITE_REFUSED,
            &format!("the remote cache write was refused by the cache policy: {detail}"),
        );
        PushOutcome::WriteRefused
    }

    fn emit_diagnostic(&self, code: u16, message: &str) {
        self.sink.emit(Event::Diagnostic {
            action_id: String::new(),
            code: format!("HBR-{code:04}"),
            message: message.to_owned(),
        });
    }
}
