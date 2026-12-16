//! The typed `hbr-casproxy` errors, mapped into the registry's `HBR-20xx`
//! block (HM-62, ADR-0024): every protocol refusal — an unknown protocol
//! version, a malformed frame, a backing-store failure — is a stable
//! diagnostic, never a silent drop (the HM-62 A1 contract: "rejects
//! unknown protocol versions with a typed diagnostic").

use hbr_diag::codes::{
    CASPROXY_CASPROXY_DIGEST_MISMATCH, CASPROXY_CASPROXY_FRAME_MALFORMED,
    CASPROXY_CASPROXY_QUOTA_EXCEEDED, CASPROXY_CASPROXY_STORE_FAILED,
    CASPROXY_CASPROXY_TOKEN_INVALID, CASPROXY_CASPROXY_VERSION_UNKNOWN,
    CASPROXY_CASPROXY_WRITE_UNAUTHENTICATED,
};
use hbr_diag::{Code, Diagnostic};

use crate::proto::PROTO_VERSION;

/// The typed casproxy error (HM-62 deliverable): every variant maps to its
/// registry diagnostic via [`CasproxyError::diagnostic`].
#[derive(Debug, thiserror::Error)]
pub enum CasproxyError {
    /// The client spoke a protocol version the proxy does not know
    /// (`HBR-2001`, HM-62 A1: "rejects unknown protocol versions with a
    /// typed diagnostic"). The proxy answers every version it does not
    /// recognize with this refusal, never a best-effort guess.
    #[error("the proxy rejected an unknown protocol version: {version}")]
    VersionUnknown {
        /// The version string the client sent.
        version: String,
    },
    /// A request frame does not match any recorded `KeyValueDB` /
    /// `CASDBService` / `SetSession` shape (`HBR-2002`): a missing method, an
    /// unknown method, a non-hex key, or a digest that is not the
    /// domain-separated `cas-build-cache:blob:v1:`/`cas-build-cache:object:v1:`
    /// shape the real server keys on (ADR-0024).
    #[error("the proxy received a malformed frame: {detail}")]
    FrameMalformed {
        /// What exactly failed.
        detail: String,
    },
    /// The backing `hbr-cas` store failed (`HBR-2003`): the proxy fronts
    /// the real store (HM-10), so a store read or write failure is
    /// surfaced as a typed refusal, never silently swallowed.
    #[error("the proxy's backing store failed: {detail}")]
    StoreFailed {
        /// What exactly failed.
        detail: String,
    },
    /// A `Put`/`Save` would push the proxy's content store over its
    /// byte-budget quota, and [`crate::store::Casproxy::gc`] could not
    /// reclaim enough space to admit it (`HBR-2004`, HM-62 A4: "GC and
    /// quota apply"). The proxy refuses the put rather than silently
    /// dropping it or evicting a still-referenced blob; the rejected blob
    /// is never stored.
    #[error("the proxy refused a put over the quota: {projected_bytes}/{max_bytes} bytes")]
    QuotaExceeded {
        /// The quota ceiling in bytes.
        max_bytes: u64,
        /// The projected store size after admitting the put, in bytes.
        projected_bytes: u64,
    },
    /// An uploaded blob does not hash to the digest it names (`HBR-2005`,
    /// HM-100: the REAPI server enforces the content identity the cache
    /// contract rests on). The blob is refused and never enters the
    /// content store.
    #[error("the uploaded blob does not hash to the digest it names: {detail}")]
    DigestMismatch {
        /// Which digest refused which body shape.
        detail: String,
    },
    /// A write verb ran while tokens are required and presented no
    /// credential (`HBR-2007`, HM-100 A3: "Unauthenticated writes are
    /// refused when tokens are required"). The write never touches the
    /// store; reads stay open — the gate is a write gate.
    #[error("the server refused an unauthenticated write: {detail}")]
    WriteUnauthenticated {
        /// What the refusal saw (never the token itself).
        detail: String,
    },
    /// A write presented a credential that does not match the required
    /// token (`HBR-2008`, HM-100 A3): a wrong bearer token or a foreign
    /// scheme. The comparison is constant-time, so the refusal cannot
    /// leak how much of the token matched.
    #[error("the server refused the presented credential: {detail}")]
    TokenInvalid {
        /// What the refusal saw (never the token itself).
        detail: String,
    },
}

impl CasproxyError {
    /// The registry code of the content-identity refusal (`HBR-2005`) —
    /// the conformance suite asserts the typed surface, not the string.
    #[must_use]
    pub fn identity_code() -> u16 {
        CASPROXY_CASPROXY_DIGEST_MISMATCH
    }
}

/// A convenience alias.
pub type CasproxyResult<T> = Result<T, CasproxyError>;

impl CasproxyError {
    /// The registry diagnostic for this error (A.10: stable codes; the
    /// remediation never names an absolute path).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::VersionUnknown { version } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_VERSION_UNKNOWN),
                format!("the proxy rejected an unknown protocol version: {version}"),
                "the proxy speaks the LLVM RemoteCacheProto v1 (ADR-0024); ensure the \
                 client and the proxy agree on the protocol version before retrying",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("accepted_version", PROTO_VERSION)
            .with_context("rejected_version", version.as_str()),
            Self::FrameMalformed { detail } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_FRAME_MALFORMED),
                format!("the proxy received a malformed frame: {detail}"),
                "the frame must match a recorded KeyValueDB / CASDBService / SetSession \
                 shape (fixtures/casproxy/protocol-frames.yaml); re-record the fixture \
                 against the pinned toolchain at the T3 seam",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("detail", detail.as_str()),
            Self::StoreFailed { detail } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_STORE_FAILED),
                format!("the proxy's backing store failed: {detail}"),
                "the proxy fronts the real hbr-cas store (HM-10); check the cache \
                 directory permissions and free space, then re-issue the request",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("detail", detail.as_str()),
            Self::QuotaExceeded {
                max_bytes,
                projected_bytes,
            } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_QUOTA_EXCEEDED),
                format!(
                    "the proxy refused a put over the quota: {projected_bytes}/{max_bytes} bytes"
                ),
                "raise the proxy quota, run `hobereau cas gc` to reclaim unreachable \
                 content, or stop submitting new content; the proxy never silently \
                 drops a put it cannot admit",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("max_bytes", max_bytes.to_string())
            .with_context("projected_bytes", projected_bytes.to_string()),
            Self::DigestMismatch { detail } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_DIGEST_MISMATCH),
                format!("the uploaded blob does not hash to the digest it names: {detail}"),
                "the blob was refused and never entered the content store; re-upload                  the blob under the digest its own bytes hash to, and check the                  uploading client's digest function configuration",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("detail", detail.as_str()),
            Self::WriteUnauthenticated { detail } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_WRITE_UNAUTHENTICATED),
                format!("the server refused an unauthenticated write: {detail}"),
                "present the configured bearer token in the Authorization header of every \
                 write request; reads stay open when tokens are required, only the write \
                 verbs are gated",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("detail", detail.as_str()),
            Self::TokenInvalid { detail } => Diagnostic::new(
                Code::new(CASPROXY_CASPROXY_TOKEN_INVALID),
                format!("the server refused the presented credential: {detail}"),
                "check the credential against the token the server operator configured; \
                 the comparison is constant-time and the token never reaches a log line, \
                 so the refusal cannot leak which part matched",
            )
            .with_context("origin", "hbr-casproxy")
            .with_context("detail", detail.as_str()),
        }
    }
}
