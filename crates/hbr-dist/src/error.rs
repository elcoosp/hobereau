//! The `hbr-dist` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1501`…`HBR-1505` from HM-81 slice d; the codes are appended to the
//! registry, never reused).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-1501`: the App Store Connect API key is unreadable.
    pub const ASC_KEY_UNREADABLE: u16 = 1501;
    /// `HBR-1502`: the ES256 token signature failed.
    pub const ASC_JWT_SIGN_FAILED: u16 = 1502;
    /// `HBR-1503`: a write operation was refused because writes are not allowed.
    pub const ASC_WRITES_BLOCKED: u16 = 1503;
    /// `HBR-1504`: the App Store Connect request is invalid.
    pub const ASC_REQUEST_INVALID: u16 = 1504;
    /// `HBR-1505`: the App Store Connect response does not parse.
    pub const ASC_RESPONSE_INVALID: u16 = 1505;
}

/// Errors raised by `hbr-dist` while building or sending App Store Connect
/// requests. Every variant maps to a registered HBR code via
/// [`DistError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DistError {
    /// The ASC API key does not decode as PKCS#8 EC private key material or
    /// as a raw 32-byte P-256 scalar.
    #[error("the App Store Connect API key is unreadable: {detail}")]
    KeyUnreadable {
        /// The decode failure text.
        detail: String,
    },
    /// Signing the ES256 bearer token failed.
    #[error("the ES256 token signature failed: {detail}")]
    JwtSignFailed {
        /// The signing failure text.
        detail: String,
    },
    /// A write operation was attempted while the client runs in the default
    /// dry-run mode (A3: writes need `--allow-writes`).
    #[error("a write operation was refused because writes are not allowed: {op}")]
    WritesBlocked {
        /// The refused operation, as the wire-level summary text.
        op: String,
    },
    /// A request cannot be built: a parameter violates the ASC wire shapes.
    #[error("the App Store Connect request is invalid: {detail}")]
    RequestInvalid {
        /// The invalid-parameter detail text.
        detail: String,
    },
    /// A response body (recorded fixture or transport payload) does not
    /// parse as the JSON:API envelope.
    #[error("the App Store Connect response does not parse: {detail}")]
    ResponseInvalid {
        /// The parse failure text.
        detail: String,
    },
}

impl DistError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1501` unreadable key, `HBR-1502` token signature failure,
    /// `HBR-1503` writes blocked, `HBR-1504` invalid request, `HBR-1505`
    /// unparseable response (HM-81 slice d).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            DistError::KeyUnreadable { detail } => (
                codes::ASC_KEY_UNREADABLE,
                format!("the App Store Connect API key is unreadable: {detail}"),
                "decode the key material as a PKCS#8 EC private key (the .p8 file Apple \
                 issues) or a raw 32-byte P-256 scalar before building the client; \
                 re-download the key from the App Store Connect users-and-access page",
            ),
            DistError::JwtSignFailed { detail } => (
                codes::ASC_JWT_SIGN_FAILED,
                format!("the ES256 token signature failed: {detail}"),
                "the signing key must be a P-256 EC key whose arithmetic the signer \
                 supports; verify the key material and the token claims, then rebuild \
                 the bearer token",
            ),
            DistError::WritesBlocked { op } => (
                codes::ASC_WRITES_BLOCKED,
                format!("a write operation was refused because writes are not allowed: {op}"),
                "writes are dry-run by default: plan the write for a preview, or pass \
                 --allow-writes to enable creating, patching and deleting App Store \
                 Connect records",
            ),
            DistError::RequestInvalid { detail } => (
                codes::ASC_REQUEST_INVALID,
                format!("the App Store Connect request is invalid: {detail}"),
                "the request path, query or body must match the ASC wire shapes (the /v1 \
                 resources and the JSON:API envelope); check the operation's parameters \
                 and rebuild the request",
            ),
            DistError::ResponseInvalid { detail } => (
                codes::ASC_RESPONSE_INVALID,
                format!("the App Store Connect response does not parse: {detail}"),
                "the response body must be the JSON:API envelope the ASC API documents \
                 (a data array of typed resources); verify the recorded fixture or the \
                 transport payload before extracting resources",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The `hbr-dist` result alias: every failure is a typed [`DistError`].
pub type DistResult<T> = Result<T, DistError>;
