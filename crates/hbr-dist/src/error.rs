//! The `hbr-dist` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1501`…`HBR-1505` from HM-81 slice d; the codes are appended to the
//! registry, never reused).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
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
    /// `HBR-1506`: the export found no matching provisioning profile.
    pub const EXPORT_PROFILE_UNMATCHED: u16 = 1506;
    /// `HBR-1507`: the preflight input is not a supported bundle.
    pub const PREFLIGHT_INPUT_INVALID: u16 = 1507;
    /// `HBR-1508`: the IPA container does not read.
    pub const IPA_CONTAINER_UNREADABLE: u16 = 1508;
    /// `HBR-1509`: the Notary API response does not parse.
    pub const NOTARY_RESPONSE_INVALID: u16 = 1509;
    /// `HBR-1510`: an issue the notarization log reports.
    pub const NOTARY_LOG_ISSUE: u16 = 1510;
    /// `HBR-1511`: the notarization log does not read.
    pub const NOTARY_LOG_UNREADABLE: u16 = 1511;
    /// `HBR-1512`: the stapler delegation cannot run on this host.
    pub const STAPLER_UNAVAILABLE: u16 = 1512;
    /// `HBR-1513`: the stapler tool itself exited non-zero.
    pub const STAPLER_FAILED: u16 = 1513;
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
    /// The export flow found no profile of the method's class that passes
    /// the HM-81 matcher (A2: the failure carries the profile-matching
    /// explanation — every refusing rule with its fix guidance).
    #[error("the export found no matching provisioning profile: {explanation}")]
    NoMatchingProfile {
        /// The profile-matching explanation: the per-candidate refusals
        /// (rule, detail, fix guidance) the HM-81 matcher reports.
        explanation: String,
    },
    /// The preflight input is not an `.app`, `.xcarchive` or `.ipa`
    /// bundle, or a bundle the rules need does not parse.
    #[error("the preflight input is not a supported bundle: {detail}")]
    PreflightInputInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// The IPA container does not parse as the stored-method ZIP the
    /// exporter writes (short EOCD, bad signature, deflate entry, CRC
    /// failure).
    #[error("the IPA container does not read: {detail}")]
    IpaContainerUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// A Notary API response body (recorded fixture or transport
    /// payload) does not parse as the documented `{data, meta}` shape,
    /// or carries a status string outside the documented set.
    #[error("the Notary API response does not parse: {detail}")]
    NotaryResponseInvalid {
        /// The parse failure text.
        detail: String,
    },
    /// A notarization log body does not read as the documented shape
    /// (unparseable JSON, a non-array `issues` member, an issue without
    /// its message or severity, an undocumented severity).
    #[error("the notarization log does not read: {detail}")]
    NotaryLogUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// The stapler delegation cannot run on this host: the spawn failed
    /// (the macOS lane is the only host where `xcrun stapler` exists).
    #[error("the stapler delegation cannot run on this host: {detail}")]
    StaplerUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// The stapler tool itself exited non-zero (the man page's sysexits
    /// codes; the detail carries the tool's own diagnostics).
    #[error("the stapler tool failed (exit {exit}): {detail}")]
    StaplerFailed {
        /// The tool's exit status.
        exit: i32,
        /// The tool's captured diagnostics text.
        detail: String,
    },
}

impl DistError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1501` unreadable key, `HBR-1502` token signature failure,
    /// `HBR-1503` writes blocked, `HBR-1504` invalid request, `HBR-1505`
    /// unparseable response, `HBR-1506` no matching export profile,
    /// `HBR-1507` unsupported preflight input, `HBR-1508` unreadable IPA
    /// container, `HBR-1509` unparseable Notary API response, `HBR-1510`
    /// a notarization-log issue (per issue), `HBR-1511` unreadable
    /// notarization log, `HBR-1512` stapler unavailable on this host,
    /// `HBR-1513` the stapler tool failed (HM-81 slice d, HM-83 slice c,
    /// HM-84, HM-85 slices a/b/c).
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
            DistError::NoMatchingProfile { explanation } => (
                codes::EXPORT_PROFILE_UNMATCHED,
                format!("the export found no matching provisioning profile: {explanation}"),
                "match the export method against a profile of its class \
                 (app-store-connect and developer-id take the device-less distribution \
                 profiles, release-testing the device-bound ad-hoc ones, debugging the \
                 development ones, enterprise the ProvisionsAllDevices ones) or pin one \
                 with the provisioningProfiles map; the explanation names every refusing \
                 rule with its fix",
            ),
            DistError::PreflightInputInvalid { detail } => (
                codes::PREFLIGHT_INPUT_INVALID,
                format!("the preflight input is not a supported bundle: {detail}"),
                "point the preflight at an .app directory, an .xcarchive or the .ipa the \
                 export writes; the input must be a complete bundle whose Info.plist, \
                 binaries and privacy manifest read",
            ),
            DistError::IpaContainerUnreadable { detail } => (
                codes::IPA_CONTAINER_UNREADABLE,
                format!("the IPA container does not read: {detail}"),
                "the preflight reads the stored (uncompressed) IPA containers hobereau \
                 writes; export with hobereau or point the preflight at the .app or \
                 .xcarchive tree",
            ),
            DistError::NotaryResponseInvalid { detail } => (
                codes::NOTARY_RESPONSE_INVALID,
                format!("the Notary API response does not parse: {detail}"),
                "the notary service answers with the {data, meta} envelopes its \
                 documentation publishes (the submission record, the status report \
                 with the documented In Progress / Accepted / Rejected / Invalid \
                 status strings, and the log-URL record); verify the recorded fixture \
                 or the transport payload against those shapes before parsing",
            ),
            DistError::NotaryLogUnreadable { detail } => (
                codes::NOTARY_LOG_UNREADABLE,
                format!("the notarization log does not read: {detail}"),
                "the notarization log is the JSON document the developerLogUrl serves; \
                 fetch a fresh URL (the log URL is valid only a few hours) and compare \
                 the payload against the documented log shape (the issues array with \
                 per-issue path, message, severity and doc URL)",
            ),
            DistError::StaplerUnavailable { detail } => (
                codes::STAPLER_UNAVAILABLE,
                format!("the stapler delegation cannot run on this host: {detail}"),
                "stapling delegates to the macOS stapler (xcrun stapler, Xcode's \
                 toolchain); run the staple and validate flow on a macOS host, or let \
                 the corpus lane carry it — the notary client, the log reader and the \
                 recorded-fixture replay run on every host",
            ),
            DistError::StaplerFailed { exit, detail } => (
                codes::STAPLER_FAILED,
                format!("the stapler tool failed (exit {exit}): {detail}"),
                "read the tool's own diagnostics in the detail (the stapler exits with \
                 sysexits codes: 65 invalid ticket data, 66 missing or invalid ticket, \
                 77 revoked ticket), fix the bundle and staple again",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The `hbr-dist` result alias: every failure is a typed [`DistError`].
pub type DistResult<T> = Result<T, DistError>;
