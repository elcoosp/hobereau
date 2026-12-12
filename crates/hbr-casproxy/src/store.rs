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

use hbr_cas::{ActionCache, ActionKey, CasStore, Domain, KeyBuilder, OutputManifest};
use hbr_fs::Digest;

use crate::error::{CasproxyError, CasproxyResult};
use crate::proto::{
    CasDigestKind, CasRequest, GetResponse, GetValueResponse, KeyValueRequest, PutResponse,
    PutValueResponse, Request, Response, SetSessionResponse, accept_version, decode_hex,
    validate_action_key, validate_cas_digest,
};

/// The store-backed handler. Holds the two real `hbr-cas` halves the proxy
/// fronts (HM-10; ADR-0024 §"Decision" 2).
#[derive(Debug)]
pub struct Casproxy {
    /// The action cache (`KeyValueDB`): `ActionKey` → `OutputManifest`.
    action_cache: ActionCache,
    /// The content-addressed blob store (`CASDBService`).
    cas_store: CasStore,
}

impl Casproxy {
    /// Opens the proxy over the two real `hbr-cas` stores rooted at
    /// `cache_dir` (the same root `hobereau` uses for its own cache, so the
    /// proxy shares the store rather than duplicating it — ADR-0024 §2).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when either store cannot be opened.
    pub fn open(cache_dir: &Path) -> CasproxyResult<Self> {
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
        })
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

    /// Handles one typed request against the real stores. This is the
    /// sans-IO decision core: it validates the version and the frame
    /// shape, dispatches to the real store, and returns the typed
    /// response. The real gRPC framing over a Unix socket is the T3 seam.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::VersionUnknown`] for an unknown protocol version
    /// (HM-62 A1); [`CasproxyError::FrameMalformed`] for a bad key or
    /// digest; [`CasproxyError::StoreFailed`] when the store fails.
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
                references: Vec::new(),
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
        let content_digest =
            self.cas_store
                .put_content(&bytes)
                .map_err(|e| CasproxyError::StoreFailed {
                    detail: e.to_string(),
                })?;
        self.record_cas_mapping(&req.digest, &content_digest, &[], kind)?;
        Ok(Response::Put(PutResponse { stored: true }))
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
            if let Some(hex) = reference
                .strip_prefix(crate::proto::OBJECT_PREFIX)
                .or_else(|| reference.strip_prefix(crate::proto::BLOB_PREFIX))
                && let Some(digest) = decode_digest_hex(hex)
            {
                manifest.push(hbr_cas::ManifestEntry {
                    path: format!("cas-ref/{i}"),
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
