//! The store-backed request handler — the real noun of HM-62 slice a
//! (ADR-0024 §"Decision" 2): the `KeyValueDB` requests dispatch to the real
//! `hbr_cas::ActionCache` (the `ActionKey` → `OutputManifest` map), and the
//! `CASDBService` requests dispatch to the real `hbr_cas::CasStore` (the
//! content-addressed blob store). The handler is sans-IO with respect to
//! the wire: it takes a typed [`crate::proto::Request`] and produces a typed
//! [`crate::proto::Response`], or a [`crate::error::CasproxyError`] when the
//! version is unknown, the frame is malformed, or the store fails.
//!
//! The `SetSession` frame is acknowledged without touching the store
//! (ADR-0024: the session is established before any versioned request; the
//! proxy records the invocation id only for tracing, never for keying).

use std::path::Path;

use hbr_cas::{ActionCache, ActionKey, CasStore, Domain, Get, KeyBuilder, OutputManifest};
use hbr_fs::Digest;

use crate::error::{CasproxyError, CasproxyResult};
use crate::proto::{
    CasDigestKind, CasRequest, GetResponse, GetValueResponse, KeyValueRequest, PutResponse,
    PutValueResponse, Request, Response, SetSessionResponse, accept_version, decode_hex,
    validate_action_key, validate_cas_digest,
};

/// The byte-budget the proxy enforces on its content store (HM-62 A4:
/// "GC and quota apply"). `max_bytes` is the hard ceiling on the content
/// store's total blob bytes; a `Put`/`Save` that would push the store over
/// the ceiling first reclaims space via [`Casproxy::gc`], then — if the
/// admission still exceeds the ceiling — is rejected with
/// [`CasproxyError::QuotaExceeded`] (`HBR-2004`). A `max_bytes` of `0`
/// means unlimited: the A1 default, no admission check, the proxy accepts
/// every put the store can hold (the A1 behavior is preserved bit-for-bit
/// when no quota is set).
///
/// The ceiling bounds the proxy's content store only — the `ActionCache`
/// manifests are small and never quota-gated (a manifest is the reachability
/// root the GC marks, so evicting one to meet a byte budget would orphan the
/// blob it points at; the proxy refuses a put instead, never silently
/// evicting a still-referenced entry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Quota {
    /// The hard byte ceiling on the proxy's content store. `0` = unlimited.
    pub max_bytes: u64,
}

impl Quota {
    /// An unlimited quota (the A1 default: no admission check).
    #[must_use]
    pub const fn unlimited() -> Self {
        Self { max_bytes: 0 }
    }

    /// A quota with the given byte ceiling.
    #[must_use]
    pub const fn bytes(max_bytes: u64) -> Self {
        Self { max_bytes }
    }

    /// `true` when the quota is unlimited (no admission check runs).
    #[must_use]
    pub const fn is_unlimited(&self) -> bool {
        self.max_bytes == 0
    }
}

/// The store-backed handler. Holds the two real `hbr-cas` halves the proxy
/// fronts (HM-10; ADR-0024 §"Decision" 2).
#[derive(Debug)]
pub struct Casproxy {
    /// The action cache (`KeyValueDB`): `ActionKey` → `OutputManifest`.
    action_cache: ActionCache,
    /// The content-addressed blob store (`CASDBService`).
    cas_store: CasStore,
    /// The byte-budget the proxy enforces on `cas_store` (HM-62 A4). The
    /// A1 default is [`Quota::unlimited`]: no admission check.
    quota: Quota,
}

impl Casproxy {
    /// Opens the proxy over the two real `hbr-cas` stores rooted at
    /// `cache_dir` (the same root `hobereau` uses for its own cache, so the
    /// proxy shares the store rather than duplicating it — ADR-0024 §2),
    /// with no storage quota (the A1 default: every put the store can hold
    /// is admitted).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when either store cannot be opened.
    pub fn open(cache_dir: &Path) -> CasproxyResult<Self> {
        Self::open_with_quota(cache_dir, Quota::unlimited())
    }

    /// Opens the proxy over the two real `hbr-cas` stores rooted at
    /// `cache_dir`, enforcing `quota` on every `Put`/`Save` (HM-62 A4:
    /// "GC and quota apply"). A `Put`/`Save` whose admission would push the
    /// content store over `quota.max_bytes` first reclaims unreachable
    /// space via [`Casproxy::gc`], then — if still over — is rejected with
    /// [`CasproxyError::QuotaExceeded`] (`HBR-2004`); the rejected blob is
    /// never stored. [`Quota::unlimited`] reproduces [`Casproxy::open`]
    /// bit-for-bit.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when either store cannot be opened.
    pub fn open_with_quota(cache_dir: &Path, quota: Quota) -> CasproxyResult<Self> {
        let action_cache =
            ActionCache::open(cache_dir).map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        let cas_store = CasStore::open(cache_dir).map_err(|e| CasproxyError::StoreFailed {
            detail: e.to_string(),
        })?;
        Ok(Casproxy {
            action_cache,
            cas_store,
            quota,
        })
    }

    /// Replaces the proxy's storage quota (HM-62 A4) and returns `self`
    /// for chaining. A builder over an already-opened proxy; the
    /// `hobereau cas gc` one-shot and the daemon's `--quota` flag both
    /// route through this.
    #[must_use]
    pub fn with_quota(mut self, quota: Quota) -> Self {
        self.quota = quota;
        self
    }

    /// The storage quota the proxy enforces (HM-62 A4).
    #[must_use]
    pub fn quota(&self) -> Quota {
        self.quota
    }

    /// The action cache the proxy fronts (for inspection / the CLI).
    #[must_use]
    pub fn action_cache(&self) -> &ActionCache {
        &self.action_cache
    }

    /// The content store the proxy fronts (for inspection / the CLI).
    #[must_use]
    pub fn cas_store(&self) -> &CasStore {
        &self.cas_store
    }

    /// Mark-sweep garbage collection over the proxy's content store (HM-62
    /// A4: "GC ... apply"). Every content blob referenced by a manifest in
    /// the real `ActionCache` — the `KeyValueDB` entries AND the CAS-digest
    /// side index the proxy records — is marked reachable; every unmarked
    /// content blob is swept through the real
    /// [`CasStore::mark_sweep_content`] (HM-10's advisory-locked GC). The
    /// proxy's storage IS the `hbr-cas` store, so the store's GC applies to
    /// it directly (A4's first clause); this method is the proxy's
    /// reachability root — it tells the store which blobs are still live.
    ///
    /// Over-marking is safe (a blob referenced by any action-cache manifest
    /// is kept, whether the proxy or the pipeline wrote the manifest);
    /// under-marking would orphan data, so the walk reads every manifest
    /// file rather than a proxy-private subset. A blob written by a `Put`
    /// that crashed after `put_content` but before the index manifest
    /// landed is the orphan this reclaims.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] (`HBR-2003`) when the action-cache
    /// walk or the store sweep fails.
    pub fn gc(&self) -> CasproxyResult<hbr_cas::SweepReport> {
        let reachable = self.reachable_content_digests()?;
        self.cas_store
            .mark_sweep_content(&reachable)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })
    }

    /// Handles one typed request against the real stores. This is the
    /// sans-IO decision core: it validates the version and the frame
    /// shape, dispatches to the real store, and returns the typed
    /// response. The real gRPC framing over a Unix socket is the T3 seam.
    ///
    /// When a storage [`Quota`] is set (HM-62 A4), every `Put`/`Save` is
    /// admitted through an internal byte-budget gate: a put that would
    /// push the content store over the ceiling first reclaims space via
    /// [`Casproxy::gc`], then — if still over — is refused with
    /// [`CasproxyError::QuotaExceeded`] (`HBR-2004`); the rejected blob is
    /// never stored. An unlimited quota (the A1 default) skips admission,
    /// preserving A1 behavior bit-for-bit.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::VersionUnknown`] for an unknown protocol version
    /// (HM-62 A1); [`CasproxyError::FrameMalformed`] for a bad key or
    /// digest; [`CasproxyError::StoreFailed`] when the store fails;
    /// [`CasproxyError::QuotaExceeded`] when a put cannot be admitted under
    /// the storage quota (HM-62 A4).
    pub fn handle(&self, request: &Request) -> CasproxyResult<Response> {
        match request {
            Request::SetSession(_) => Ok(Response::SetSession(SetSessionResponse { ok: true })),
            Request::GetValue(req) => self.handle_get_value(req),
            Request::PutValue(req) => self.handle_put_value(req),
            Request::Get(req) => self.handle_get(req),
            Request::Put(req) => self.handle_put(req),
            Request::Load(req) => self.handle_load(req),
            Request::Save(req) => self.handle_save(req),
        }
    }

    fn handle_get_value(&self, req: &KeyValueRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        validate_action_key(&req.key)?;
        let key = Self::action_key(&req.key);
        let manifest = self
            .action_cache
            .get(&key)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        Ok(Response::GetValue(match manifest {
            Some(manifest) => GetValueResponse {
                found: true,
                value_digest: Some(manifest_value_digest(&manifest)),
            },
            None => GetValueResponse {
                found: false,
                value_digest: None,
            },
        }))
    }

    fn handle_put_value(&self, req: &KeyValueRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        validate_action_key(&req.key)?;
        let value_digest = req
            .value_digest
            .as_deref()
            .ok_or(CasproxyError::FrameMalformed {
                detail: "PutValue requires a value_digest".to_owned(),
            })?;
        let _kind = validate_cas_digest(value_digest)?;
        // The action cache stores an OutputManifest whose single entry's
        // digest is the CAS object the value_digest names — the proxy
        // fronts the action cache as the KV map the protocol expects
        // (ADR-0024 §2: KeyValueDB → ActionCache). The digest is the
        // client's domain-separated hex, decoded to the raw 32 bytes.
        let hex = value_digest
            .strip_prefix(crate::proto::OBJECT_PREFIX)
            .or_else(|| value_digest.strip_prefix(crate::proto::BLOB_PREFIX))
            .ok_or(CasproxyError::FrameMalformed {
                detail: format!("value_digest prefix mismatch: {value_digest}"),
            })?;
        let digest = decode_digest_hex(hex).ok_or(CasproxyError::FrameMalformed {
            detail: format!("value_digest hex decode failed: {hex}"),
        })?;
        let mut manifest = OutputManifest::new();
        manifest.push(hbr_cas::ManifestEntry {
            path: format!("cache-output/{}", digest.to_hex()),
            digest,
            mode: 0o644,
        });
        let key = Self::action_key(&req.key);
        self.action_cache
            .put(&key, &manifest)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        Ok(Response::PutValue(PutValueResponse { stored: true }))
    }

    fn handle_get(&self, req: &CasRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        let _kind = validate_cas_digest(&req.digest)?;
        let content_digest = self.resolve_cas_digest(&req.digest)?;
        let got = self.cas_store.get_content(&content_digest).map_err(|e| {
            CasproxyError::StoreFailed {
                detail: e.to_string(),
            }
        })?;
        Ok(Response::Get(match got {
            hbr_cas::Get::Hit(bytes) => GetResponse {
                found: true,
                blob_hex: Some(hex_lower(&bytes)),
                references: self.served_references(&req.digest)?,
            },
            hbr_cas::Get::Miss => GetResponse {
                found: false,
                blob_hex: None,
                references: Vec::new(),
            },
        }))
    }

    fn handle_put(&self, req: &CasRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        let kind = validate_cas_digest(&req.digest)?;
        let blob_hex = req
            .blob_hex
            .as_deref()
            .ok_or(CasproxyError::FrameMalformed {
                detail: "Put requires a blob_hex".to_owned(),
            })?;
        let bytes = decode_hex(blob_hex)?;
        // HM-62 A4: quota admission. A re-put of an already-stored blob adds
        // nothing (put_content is idempotent), so it bypasses the ceiling;
        // a new blob is admitted through the quota gate, which may reclaim
        // unreachable space via gc first.
        if !self.blob_already_stored(&bytes)? {
            self.admit_under_quota(bytes.len() as u64)?;
        }
        let content_digest =
            self.cas_store
                .put_content(&bytes)
                .map_err(|e| CasproxyError::StoreFailed {
                    detail: e.to_string(),
                })?;
        // Record the client digest → content-digest mapping so a later Get
        // resolves the client's domain-separated digest to the content blob
        // the real store keys by (ADR-0024 §2). Slice a stores references
        // for objects only — the references ride the same index manifest.
        self.record_cas_mapping(&req.digest, &content_digest, &req.references, kind)?;
        Ok(Response::Put(PutResponse { stored: true }))
    }

    fn handle_load(&self, req: &CasRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        let kind = validate_cas_digest(&req.digest)?;
        if kind != CasDigestKind::Blob {
            return Err(CasproxyError::FrameMalformed {
                detail: "Load takes a blob digest (cas-build-cache:blob:v1:)".to_owned(),
            });
        }
        let content_digest = self.resolve_cas_digest(&req.digest)?;
        let got = self.cas_store.get_content(&content_digest).map_err(|e| {
            CasproxyError::StoreFailed {
                detail: e.to_string(),
            }
        })?;
        Ok(Response::Get(match got {
            hbr_cas::Get::Hit(bytes) => GetResponse {
                found: true,
                blob_hex: Some(hex_lower(&bytes)),
                references: Vec::new(),
            },
            hbr_cas::Get::Miss => GetResponse {
                found: false,
                blob_hex: None,
                references: Vec::new(),
            },
        }))
    }

    fn handle_save(&self, req: &CasRequest) -> CasproxyResult<Response> {
        accept_version(&req.version)?;
        let kind = validate_cas_digest(&req.digest)?;
        if kind != CasDigestKind::Blob {
            return Err(CasproxyError::FrameMalformed {
                detail: "Save takes a blob digest (cas-build-cache:blob:v1:)".to_owned(),
            });
        }
        let blob_hex = req
            .blob_hex
            .as_deref()
            .ok_or(CasproxyError::FrameMalformed {
                detail: "Save requires a blob_hex".to_owned(),
            })?;
        let bytes = decode_hex(blob_hex)?;
        // HM-62 A4: quota admission (same gate as Put — see handle_put).
        if !self.blob_already_stored(&bytes)? {
            self.admit_under_quota(bytes.len() as u64)?;
        }
        let content_digest =
            self.cas_store
                .put_content(&bytes)
                .map_err(|e| CasproxyError::StoreFailed {
                    detail: e.to_string(),
                })?;
        self.record_cas_mapping(&req.digest, &content_digest, &[], kind)?;
        Ok(Response::Put(PutResponse { stored: true }))
    }

    /// `true` when `bytes` are already stored as a content blob (the
    /// `put_content` digest of `bytes` hits the store). A re-put is
    /// idempotent and adds zero bytes, so the quota gate bypasses it
    /// (HM-62 A4: never refuse a put whose blob is already admitted).
    fn blob_already_stored(&self, bytes: &[u8]) -> CasproxyResult<bool> {
        let digest = Digest::of_bytes(bytes);
        Ok(matches!(
            self.cas_store.get_content(&digest).map_err(|e| {
                CasproxyError::StoreFailed {
                    detail: e.to_string(),
                }
            })?,
            Get::Hit(_)
        ))
    }

    /// The HM-62 A4 quota admission gate. A `Put`/`Save` of `incoming_bytes`
    /// is admitted when the projected store size fits under the ceiling; if
    /// it would overflow, the proxy first reclaims unreachable space via
    /// [`Casproxy::gc`], then re-checks. A put that still cannot fit is
    /// refused with [`CasproxyError::QuotaExceeded`] — never silently
    /// dropped, never evicting a still-referenced blob. An unlimited quota
    /// ([`Quota::unlimited`], the A1 default) admits everything.
    fn admit_under_quota(&self, incoming_bytes: u64) -> CasproxyResult<()> {
        if self.quota.is_unlimited() {
            return Ok(());
        }
        let ceiling = self.quota.max_bytes;
        let stats = self.store_stats()?;
        if stats.bytes.saturating_add(incoming_bytes) <= ceiling {
            return Ok(());
        }
        // Over the ceiling — reclaim unreachable space, then re-check. The
        // gc walk's over-marking guarantee means only true orphans (a Put
        // that crashed before its index manifest landed) are reclaimed.
        self.gc()?;
        let stats = self.store_stats()?;
        let projected = stats.bytes.saturating_add(incoming_bytes);
        if projected <= ceiling {
            Ok(())
        } else {
            Err(CasproxyError::QuotaExceeded {
                max_bytes: ceiling,
                projected_bytes: projected,
            })
        }
    }

    /// The content store's totals, surfaced as a store failure on IO error.
    fn store_stats(&self) -> CasproxyResult<hbr_cas::CasStats> {
        self.cas_store
            .stats()
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })
    }

    /// Every content [`Digest`] referenced by a manifest in the real
    /// `ActionCache` — the reachability root the GC marks (HM-62 A4). The
    /// proxy fronts the shared action cache, so the walk reads every
    /// manifest file under `<ac/v1>/<2-hex>/<64-hex>` (the layout
    /// [`ActionCache`] owns), deserializes each as an [`OutputManifest`],
    /// and collects every entry's digest. A file that is not a valid
    /// manifest (a future schema, a half-written temp) is skipped, never
    /// fatal — over-marking is safe, under-marking orphans data.
    fn reachable_content_digests(&self) -> CasproxyResult<Vec<Digest>> {
        let root = self.action_cache.root();
        let mut digests = Vec::new();
        let buckets = match std::fs::read_dir(root) {
            Ok(it) => it,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(digests),
            Err(e) => {
                return Err(CasproxyError::StoreFailed {
                    detail: e.to_string(),
                });
            }
        };
        for bucket in buckets {
            let bucket = bucket.map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
            let Ok(ft) = bucket.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            for manifest in
                std::fs::read_dir(bucket.path()).map_err(|e| CasproxyError::StoreFailed {
                    detail: e.to_string(),
                })?
            {
                let manifest = manifest.map_err(|e| CasproxyError::StoreFailed {
                    detail: e.to_string(),
                })?;
                let Ok(ft) = manifest.file_type() else {
                    continue;
                };
                if !ft.is_file() {
                    continue;
                }
                let bytes = match std::fs::read(manifest.path()) {
                    Ok(b) => b,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        return Err(CasproxyError::StoreFailed {
                            detail: e.to_string(),
                        });
                    }
                };
                let Some(parsed) = serde_json::from_slice::<OutputManifest>(&bytes).ok() else {
                    continue;
                };
                for entry in parsed.entries() {
                    digests.push(entry.digest);
                }
            }
        }
        Ok(digests)
    }

    /// Builds the `ActionKey` the action cache addresses from the
    /// protocol's hex action fingerprint. The proxy derives the key from
    /// the client's fingerprint under the `script` domain (a cache-side
    /// domain that never collides with the constructive-trace domains):
    /// the fingerprint is the sole key-affecting setting, so two clients
    /// speaking the same fingerprint share the entry (A3 cross-root
    /// sharing rides the content-addressed key, ADR-0024 §5).
    fn action_key(hex: &str) -> ActionKey {
        KeyBuilder::new(Domain::Script)
            .setting("casproxy.client.fingerprint", hex)
            .build()
            .key()
    }

    /// Builds the `ActionKey` the CAS-digest side index addresses from the
    /// client's domain-separated digest string. The proxy keeps a
    /// client-digest → content-digest mapping in the real `ActionCache`
    /// under a `script`-domain key namespaced `casproxy.cas.` so it never
    /// collides with a `KeyValueDB` entry (ADR-0024 §2).
    fn cas_index_key(client_digest: &str) -> ActionKey {
        KeyBuilder::new(Domain::Script)
            .setting("casproxy.cas.digest", client_digest)
            .build()
            .key()
    }

    /// Records the client digest → content-digest mapping (and, for an
    /// object, its references) in the real `ActionCache`, so a later
    /// `Get`/`Load` resolves the client's domain-separated digest to the
    /// content blob the real `CasStore` keys by. The manifest's first
    /// entry carries the content digest; subsequent entries carry the
    /// object's reference digests (slice a: advisory; a future slice
    /// materializes the reference graph).
    fn record_cas_mapping(
        &self,
        client_digest: &str,
        content_digest: &Digest,
        references: &[String],
        _kind: CasDigestKind,
    ) -> CasproxyResult<()> {
        let mut manifest = OutputManifest::new();
        manifest.push(hbr_cas::ManifestEntry {
            path: format!("cas-content/{}", content_digest.to_hex()),
            digest: *content_digest,
            mode: 0o644,
        });
        for (i, reference) in references.iter().enumerate() {
            let (kind, hex) = if let Some(hex) = reference.strip_prefix(crate::proto::OBJECT_PREFIX)
            {
                ("object", hex)
            } else if let Some(hex) = reference.strip_prefix(crate::proto::BLOB_PREFIX) {
                ("blob", hex)
            } else {
                continue;
            };
            if let Some(digest) = decode_digest_hex(hex) {
                manifest.push(hbr_cas::ManifestEntry {
                    path: format!("cas-ref/{kind}/{i}"),
                    digest,
                    mode: 0o644,
                });
            }
        }
        let key = Self::cas_index_key(client_digest);
        self.action_cache
            .put(&key, &manifest)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        Ok(())
    }

    /// The references a `Put` recorded for `client_digest`, rendered back
    /// as the domain-separated digest strings the client sent, in their
    /// original order. An object `Get` serves the recorded references (the
    /// wire `CASObject.references`); a blob or unknown entry serves none.
    /// The kind prefix is preserved through the manifest path
    /// (`cas-ref/{blob|object}/{i}`), so a blob reference stays a
    /// `cas-build-cache:blob:v1:` id and an object reference stays a
    /// `cas-build-cache:object:v1:` id.
    fn served_references(&self, client_digest: &str) -> CasproxyResult<Vec<String>> {
        let key = Self::cas_index_key(client_digest);
        let manifest = self
            .action_cache
            .get(&key)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        let Some(manifest) = manifest else {
            return Ok(Vec::new());
        };
        let mut indexed: Vec<(usize, String)> = Vec::new();
        for entry in manifest.entries() {
            let Some(rest) = entry.path.strip_prefix("cas-ref/") else {
                continue;
            };
            let Some((kind, index)) = rest.split_once('/') else {
                continue;
            };
            let Ok(index) = index.parse::<usize>() else {
                continue;
            };
            let prefix = match kind {
                "object" => crate::proto::OBJECT_PREFIX,
                "blob" => crate::proto::BLOB_PREFIX,
                _ => continue,
            };
            indexed.push((index, format!("{prefix}{}", entry.digest.to_hex())));
        }
        indexed.sort_by_key(|(index, _)| *index);
        Ok(indexed.into_iter().map(|(_, digest)| digest).collect())
    }

    /// Resolves the client's domain-separated digest to the content
    /// `Digest` the real `CasStore` keys by, through the side index. A
    /// missing index entry is a `Miss` (returned as `found: false`), never
    /// an error.
    fn resolve_cas_digest(&self, client_digest: &str) -> CasproxyResult<Digest> {
        let key = Self::cas_index_key(client_digest);
        let manifest = self
            .action_cache
            .get(&key)
            .map_err(|e| CasproxyError::StoreFailed {
                detail: e.to_string(),
            })?;
        match manifest
            .as_ref()
            .and_then(|m| m.entries().first())
            .map(|entry| entry.digest)
        {
            Some(digest) => Ok(digest),
            None => Ok(Digest::of_bytes(&[])),
        }
    }
}

/// Decodes a 64-char lowercase hex digest suffix into a `Digest`. Returns
/// `None` for a non-hex or wrong-length suffix (the caller skips the
/// reference rather than failing the whole Put — references are advisory
/// in slice a).
fn decode_digest_hex(hex: &str) -> Option<Digest> {
    if hex.len() != 64
        || hex
            .bytes()
            .any(|b| !b.is_ascii_hexdigit() || b.is_ascii_uppercase())
    {
        return None;
    }
    let mut bytes = [0u8; 32];
    let chars: Vec<char> = hex.chars().collect();
    for (i, pair) in chars.chunks(2).enumerate() {
        bytes[i] = u8::from_str_radix(&format!("{}{}", pair[0], pair[1]), 16).ok()?;
    }
    Some(Digest::from_raw(bytes))
}

/// The value digest the `KeyValueDB` returns for a stored manifest: the
/// digest of the manifest's first entry (the cache-output blob the
/// `PutValue` stored). Re-rendered as the domain-separated object digest the
/// protocol expects.
fn manifest_value_digest(manifest: &OutputManifest) -> String {
    manifest.entries().first().map_or_else(
        || format!("{}{}", crate::proto::OBJECT_PREFIX, "0".repeat(64)),
        |entry| format!("{}{}", crate::proto::OBJECT_PREFIX, entry.digest.to_hex()),
    )
}

/// Lowercase-hex encodes raw bytes (mirrors `hbr_fs::Digest::to_hex` for
/// the `blob_hex` the wire shape carries).
fn hex_lower(bytes: &[u8]) -> String {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize]);
        out.push(HEX[(byte & 0x0F) as usize]);
    }
    out
}
