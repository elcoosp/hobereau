//! The LLVM `RemoteCacheProto` protocol surface the proxy speaks
//! (ADR-0024 §"Decision"): two gRPC services — `KeyValueDB` (the action
//! cache) and `CASDBService` (the content-addressed blob store) — plus a
//! `SetSession` frame carrying the invocation id. This module defines the
//! sans-IO request/response *shapes* the decoder and the store-backed
//! handler exchange; the real gRPC framing over a Unix socket is the T3
//! macOS-only seam (the `corpus`-feature-gated, `#[ignore]`d tests that
//! ride `.github/workflows/macos.yml`).
//!
//! The shapes mirror `fixtures/casproxy/protocol-frames.yaml` exactly: the
//! `version` field every request carries, the hex action key the
//! `KeyValueDB` keys on, and the domain-separated
//! `cas-build-cache:blob:v1:`/`cas-build-cache:object:v1:` digest the
//! `CASDBService` keys on (the `CASBuildCache` server's domain separation,
//! ADR-0024 §"Method and evidence").

/// The protocol version the proxy accepts. ADR-0024: the proxy speaks the
/// LLVM `RemoteCacheProto` v1. A request carrying any other `version` is
/// rejected with [`crate::error::CasproxyError::VersionUnknown`] (HM-62
/// A1: "rejects unknown protocol versions with a typed diagnostic").
pub const PROTO_VERSION: &str = "v1";

/// The domain-separation prefix the `CASDBService` keys a **blob** (no
/// references) under — the `CASBuildCache` server's `cas-build-cache:blob:v1:`
/// prefix (ADR-0024 §"Method and evidence").
pub const BLOB_PREFIX: &str = "cas-build-cache:blob:v1:";

/// The domain-separation prefix the `CASDBService` keys an **object**
/// (blob + references) under — the `CASBuildCache` server's
/// `cas-build-cache:object:v1:` prefix.
pub const OBJECT_PREFIX: &str = "cas-build-cache:object:v1:";

/// A `SetSession` request (the Bitrise blog's `SetSession called with
/// invocation ID` log line). Carries no `version` field — the session is
/// established before any versioned request — so it is never rejected for
/// an unknown version (ADR-0024).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetSessionRequest {
    /// The invocation id the client establishes the session under.
    pub invocation_id: String,
}

/// The `SetSession` response: an ack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetSessionResponse {
    /// Whether the session was established.
    pub ok: bool,
}

/// A `KeyValueDB` `GetValue` / `PutValue` request (the action cache). The
/// `key` is the action fingerprint (a hex digest); the `version` is the
/// protocol version the proxy accepts or rejects (HM-62 A1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyValueRequest {
    /// The protocol version the client speaks (`v1` accepted; anything
    /// else rejected — HM-62 A1).
    pub version: String,
    /// The action fingerprint: a 64-char lowercase hex digest.
    pub key: String,
    /// The value digest a `PutValue` stores; `None` for a `GetValue`.
    pub value_digest: Option<String>,
}

/// A `KeyValueDB` `GetValue` response: the stored value digest, or not
/// found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GetValueResponse {
    /// Whether a value was stored under the key.
    pub found: bool,
    /// The stored value digest (`Some` when `found`, `None` otherwise).
    pub value_digest: Option<String>,
}

/// A `KeyValueDB` `PutValue` response: an ack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutValueResponse {
    /// Whether the value was stored.
    pub stored: bool,
}

/// A `CASDBService` `Get` / `Put` (blob + references) or `Load` / `Save`
/// (blob only) request. The `digest` is the domain-separated content id;
/// the `version` is the protocol version the proxy accepts or rejects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CasRequest {
    /// The protocol version the client speaks (`v1` accepted; anything
    /// else rejected — HM-62 A1).
    pub version: String,
    /// The domain-separated digest (`cas-build-cache:blob:v1:<hex>` or
    /// `cas-build-cache:object:v1:<hex>`).
    pub digest: String,
    /// The blob bytes a `Put`/`Save` stores (hex-encoded in the wire
    /// shape; the decoder validates the hex and yields the raw bytes);
    /// `None` for a `Get`/`Load`.
    pub blob_hex: Option<String>,
    /// The reference digests an object `Put` carries; empty for a blob
    /// `Save`/`Load`.
    pub references: Vec<String>,
}

/// A `CASDBService` `Get`/`Load` response: the stored blob (and, for a
/// `Get`, its references), or not found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GetResponse {
    /// Whether a blob was stored under the digest.
    pub found: bool,
    /// The stored blob (hex-encoded; `Some` when `found`, `None`
    /// otherwise).
    pub blob_hex: Option<String>,
    /// The object's reference digests (`Get` only; empty for a `Load`).
    pub references: Vec<String>,
}

/// A `CASDBService` `Put`/`Save` response: an ack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutResponse {
    /// Whether the blob was stored.
    pub stored: bool,
}

/// The unified request the decoder produces: one variant per recorded
/// method (ADR-0024 §"Decision" 1: the two services the proto files name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// `SetSession` (no version field).
    SetSession(SetSessionRequest),
    /// `KeyValueDB.GetValue`.
    GetValue(KeyValueRequest),
    /// `KeyValueDB.PutValue`.
    PutValue(KeyValueRequest),
    /// `CASDBService.Get` (blob + references).
    Get(CasRequest),
    /// `CASDBService.Put` (blob + references).
    Put(CasRequest),
    /// `CASDBService.Load` (blob only).
    Load(CasRequest),
    /// `CASDBService.Save` (blob only).
    Save(CasRequest),
}

/// The unified response the store-backed handler produces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// `SetSession` ack.
    SetSession(SetSessionResponse),
    /// `KeyValueDB.GetValue` reply.
    GetValue(GetValueResponse),
    /// `KeyValueDB.PutValue` ack.
    PutValue(PutValueResponse),
    /// `CASDBService.Get`/`Load` reply.
    Get(GetResponse),
    /// `CASDBService.Put`/`Save` ack.
    Put(PutResponse),
}

/// The recorded method names (the `method` field of
/// `fixtures/casproxy/protocol-frames.yaml`), used by the decoder to route
/// a frame to its typed request.
pub mod methods {
    /// The session-establishment method.
    pub const SET_SESSION: &str = "SetSession";
    /// The `KeyValueDB` get method.
    pub const GET_VALUE: &str = "GetValue";
    /// The `KeyValueDB` put method.
    pub const PUT_VALUE: &str = "PutValue";
    /// The `CASDBService` get method (blob + references).
    pub const GET: &str = "Get";
    /// The `CASDBService` put method (blob + references).
    pub const PUT: &str = "Put";
    /// The `CASDBService` load method (blob only).
    pub const LOAD: &str = "Load";
    /// The `CASDBService` save method (blob only).
    pub const SAVE: &str = "Save";
}

/// Decodes a hex string into raw bytes, rejecting non-hex input (the wire
/// shape carries `blob_hex`; the store takes raw bytes). Mirrors the
/// `hbr-cas` key's lowercase-hex acceptance.
///
/// # Errors
///
/// [`crate::error::CasproxyError::FrameMalformed`] when the string is not
/// even-length lowercase hex.
pub fn decode_hex(hex: &str) -> crate::error::CasproxyResult<Vec<u8>> {
    if !hex.len().is_multiple_of(2)
        || hex
            .bytes()
            .any(|b| !b.is_ascii_hexdigit() || b.is_ascii_uppercase())
    {
        return Err(crate::error::CasproxyError::FrameMalformed {
            detail: format!("blob_hex must be even-length lowercase hex: {hex}"),
        });
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    let chars: Vec<char> = hex.chars().collect();
    for pair in chars.chunks(2) {
        let byte = u8::from_str_radix(&format!("{}{}", pair[0], pair[1]), 16).map_err(|e| {
            crate::error::CasproxyError::FrameMalformed {
                detail: format!("blob_hex decode failed: {e}"),
            }
        })?;
        bytes.push(byte);
    }
    Ok(bytes)
}

/// Validates a `KeyValueDB` action key: 64 lowercase hex characters (the
/// `hbr-cas` digest shape, ADR-0024).
///
/// # Errors
///
/// [`crate::error::CasproxyError::FrameMalformed`] when the key is not
/// 64-char lowercase hex.
pub fn validate_action_key(key: &str) -> crate::error::CasproxyResult<()> {
    if key.len() != 64
        || key
            .bytes()
            .any(|b| !b.is_ascii_hexdigit() || b.is_ascii_uppercase())
    {
        return Err(crate::error::CasproxyError::FrameMalformed {
            detail: format!("key must be 64-char lowercase hex: {key}"),
        });
    }
    Ok(())
}

/// Validates a `CASDBService` digest: one of the two domain-separated
/// prefixes followed by 64-char lowercase hex (ADR-0024 §"Method and
/// evidence").
///
/// # Errors
///
/// [`crate::error::CasproxyError::FrameMalformed`] when the digest is not
/// a domain-separated `<prefix><64-hex>` shape.
pub fn validate_cas_digest(digest: &str) -> crate::error::CasproxyResult<CasDigestKind> {
    if let Some(hex) = digest.strip_prefix(BLOB_PREFIX) {
        validate_digest_hex(hex)?;
        return Ok(CasDigestKind::Blob);
    }
    if let Some(hex) = digest.strip_prefix(OBJECT_PREFIX) {
        validate_digest_hex(hex)?;
        return Ok(CasDigestKind::Object);
    }
    Err(crate::error::CasproxyError::FrameMalformed {
        detail: format!("digest must be {BLOB_PREFIX}<hex> or {OBJECT_PREFIX}<hex>: {digest}"),
    })
}

/// The kind of `CASDBService` digest, after the prefix is stripped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasDigestKind {
    /// A blob (no references) — `Load`/`Save`.
    Blob,
    /// An object (blob + references) — `Get`/`Put`.
    Object,
}

/// Validates a 64-char lowercase hex digest suffix.
fn validate_digest_hex(hex: &str) -> crate::error::CasproxyResult<()> {
    if hex.len() != 64
        || hex
            .bytes()
            .any(|b| !b.is_ascii_hexdigit() || b.is_ascii_uppercase())
    {
        return Err(crate::error::CasproxyError::FrameMalformed {
            detail: format!("digest hex must be 64-char lowercase hex: {hex}"),
        });
    }
    Ok(())
}

/// Accepts a request's `version` field, rejecting any version other than
/// [`PROTO_VERSION`] (HM-62 A1: "rejects unknown protocol versions with a
/// typed diagnostic"). `SetSession` carries no version and is never
/// rejected here.
///
/// # Errors
///
/// [`crate::error::CasproxyError::VersionUnknown`] when `version` is not
/// [`PROTO_VERSION`].
pub fn accept_version(version: &str) -> crate::error::CasproxyResult<()> {
    if version == PROTO_VERSION {
        Ok(())
    } else {
        Err(crate::error::CasproxyError::VersionUnknown {
            version: version.to_owned(),
        })
    }
}
