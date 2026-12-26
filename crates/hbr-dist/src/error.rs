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
    /// `HBR-1514`: the zip source tree is unreadable or the target unwritable.
    pub const ZIP_SOURCE_INVALID: u16 = 1514;
    /// `HBR-1515`: the zip container does not read.
    pub const ZIP_CONTAINER_UNREADABLE: u16 = 1515;
    /// `HBR-1531`: the zip carries an unsafe entry (HM-123 A2).
    pub const ZIP_ENTRY_UNSAFE: u16 = 1531;
    /// `HBR-1516`: the pkg's payload tree or spec is invalid.
    pub const PKG_SOURCE_INVALID: u16 = 1516;
    /// `HBR-1517`: the pkg container does not read.
    pub const PKG_CONTAINER_UNREADABLE: u16 = 1517;
    /// `HBR-1518`: the pkg signature step failed.
    pub const PKG_SIGNATURE_FAILED: u16 = 1518;
    /// `HBR-1519`: the dmg source tree or digest record is unreadable.
    pub const DMG_SOURCE_INVALID: u16 = 1519;
    /// `HBR-1520`: the tree digest does not match the record.
    pub const DMG_DIGEST_MISMATCH: u16 = 1520;
    /// `HBR-1521`: the dmg delegation cannot run on this host.
    pub const DMG_UNAVAILABLE: u16 = 1521;
    /// `HBR-1522`: the hdiutil tool itself exited non-zero.
    pub const DMG_FAILED: u16 = 1522;
    /// `HBR-1523`: the upload source file or spec is invalid.
    pub const ASC_UPLOAD_SOURCE_INVALID: u16 = 1523;
    /// `HBR-1524`: an ASC build-processing error (the code is preserved).
    pub const ASC_PROCESSING_ERROR: u16 = 1524;
    /// `HBR-1525`: the ASC upload response does not parse.
    pub const ASC_UPLOAD_RESPONSE_INVALID: u16 = 1525;
    /// `HBR-1526`: a chunk upload reported a non-2xx status.
    pub const ASC_CHUNK_UPLOAD_FAILED: u16 = 1526;
    /// `HBR-1527`: the iTMSTransporter delegation cannot run on this host.
    pub const ASC_TRANSPORTER_UNAVAILABLE: u16 = 1527;
    /// `HBR-1528`: the iTMSTransporter tool itself exited non-zero.
    pub const ASC_TRANSPORTER_FAILED: u16 = 1528;
    /// `HBR-1529`: the pre-signature digest's input does not read.
    pub const IDENTITY_SOURCE_UNREADABLE: u16 = 1529;
    /// `HBR-1530`: the Linux pre-signature digest differs from the macOS reference.
    pub const SHIP_IDENTITY_MISMATCH: u16 = 1530;
    /// `HBR-1532`: the stapled ticket at the documented location does not read.
    pub const TICKET_UNREADABLE: u16 = 1532;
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
    /// The stapled ticket at the documented bundle location
    /// (`Contents/CodeResources`) is missing, malformed or escapes the
    /// bundle by symlink.
    #[error("the stapled ticket does not read: {detail}")]
    TicketUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// The zip writer's source tree is unreadable (the walk failed, an
    /// entry vanished mid-walk) or the target archive unwritable.
    #[error("the zip source tree is unreadable or the target unwritable: {detail}")]
    ZipSourceInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// The zip container does not parse as the stored-method zip the
    /// writer produces (short EOCD, bad signature, deflate entry, CRC
    /// failure).
    #[error("the zip container does not read: {detail}")]
    ZipContainerUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// The zip carries an entry that would escape its extraction root —
    /// a parent-directory (`..`) or absolute entry name, or a symlink
    /// record whose target is absolute or climbs out (HM-123 A2: the
    /// record boundary every extractor builds on refuses before any
    /// extraction, `HBR-1531`).
    #[error("the zip carries an unsafe entry: {detail}")]
    ZipEntryUnsafe {
        /// The refusal detail text.
        detail: String,
    },
    /// The flat .pkg's payload tree is unreadable or the spec/target
    /// invalid (the walk failed, an entry vanished mid-build).
    #[error("the pkg payload tree is unreadable or the spec invalid: {detail}")]
    PkgSourceInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// The flat .pkg does not parse as the container the builder writes
    /// (short xar header, bad magic, unparseable TOC, gzip/cpio/Bom
    /// layer failures).
    #[error("the pkg container does not read: {detail}")]
    PkgContainerUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// The flat .pkg's signature step failed (the CMS emission rejected
    /// the identity, or the DER is past the signature reservation).
    #[error("the pkg signature step failed: {detail}")]
    PkgSignatureFailed {
        /// The refusal detail text.
        detail: String,
    },
    /// The dmg flow's source tree or digest record is unreadable (the
    /// walk failed, the sidecar does not parse).
    #[error("the dmg source tree or digest record is unreadable: {detail}")]
    DmgSourceInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// The tree digest recomputed over the mounted image does not match
    /// the record the creation wrote.
    #[error("the tree digest does not match the record: recorded {recorded}, computed {computed}")]
    DmgDigestMismatch {
        /// The digest the record carries.
        recorded: String,
        /// The digest recomputed over the mounted tree.
        computed: String,
    },
    /// The dmg delegation cannot run on this host: the spawn failed
    /// (the macOS lane is the only host where `hdiutil` exists).
    #[error("the dmg delegation cannot run on this host: {detail}")]
    DmgUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// The hdiutil tool itself exited non-zero (the detail carries the
    /// tool's own diagnostics).
    #[error("the hdiutil tool failed (exit {exit}): {detail}")]
    DmgFailed {
        /// The tool's exit status.
        exit: i32,
        /// The tool's captured diagnostics text.
        detail: String,
    },
    /// The upload's source file or spec is invalid (an empty file name
    /// or platform, empty bytes, or a chunk plan that exceeds the
    /// source bytes).
    #[error("the upload source file or spec is invalid: {detail}")]
    UploadSourceInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// App Store Connect reported a build-processing error while
    /// processing the upload (the documented `AppMediaStateError`
    /// entry): the ASC error code and description are preserved
    /// verbatim (A3).
    #[error("App Store Connect reported a build-processing error (ASC code {code}): {description}")]
    AscProcessingError {
        /// The ASC error code (preserved in context).
        code: i64,
        /// The ASC error description (preserved verbatim).
        description: String,
    },
    /// An upload response body (recorded fixture or transport payload)
    /// does not parse as the documented buildUploads/buildUploadFiles
    /// envelope, or carries an undocumented delivery state.
    #[error("the App Store Connect upload response does not parse: {detail}")]
    UploadResponseInvalid {
        /// The parse failure text.
        detail: String,
    },
    /// A chunk PUT reported a non-2xx status (the presigned upload
    /// refused that part; the resume retries exactly that chunk).
    #[error("the chunk upload failed (chunk {index}, status {status})")]
    ChunkUploadFailed {
        /// The failed chunk's index in the plan.
        index: usize,
        /// The HTTP status the chunk edge observed.
        status: u16,
    },
    /// The iTMSTransporter delegation cannot run on this host: the
    /// spawn failed (the macOS lane is the only host where the tool
    /// exists).
    #[error("the iTMSTransporter delegation cannot run on this host: {detail}")]
    TransporterUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// The iTMSTransporter tool itself exited non-zero (the detail
    /// carries the tool's own diagnostics).
    #[error("the iTMSTransporter tool failed (exit {exit}): {detail}")]
    TransporterFailed {
        /// The tool's exit status.
        exit: i32,
        /// The tool's captured diagnostics text.
        detail: String,
    },
    /// The pre-signature digest's input does not read: the executable file
    /// is unreadable, or its Mach-O header or a load command does not parse.
    #[error("the pre-signature digest's input does not read: {detail}")]
    IdentitySourceUnreadable {
        /// The refusal detail text.
        detail: String,
    },
    /// The cross-host identity gate refused (HM-102 A1): the Linux ship's
    /// pre-signature digest is not the macOS host's reference.
    #[error("the Linux pre-signature digest {linux} differs from the macOS reference {macos}")]
    ShipIdentityMismatch {
        /// The Linux host's pre-signature digest.
        linux: String,
        /// The macOS host's reference digest.
        macos: String,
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
    /// `HBR-1513` the stapler tool failed, `HBR-1514` the zip source
    /// tree unreadable or target unwritable, `HBR-1515` the zip
    /// container unreadable, `HBR-1516` the pkg payload tree or spec
    /// invalid, `HBR-1517` the pkg container unreadable, `HBR-1518`
    /// the pkg signature step failed, `HBR-1519` the dmg source or
    /// record unreadable, `HBR-1520` the tree digest mismatch,
    /// `HBR-1521` the dmg delegation unavailable on this host,
    /// `HBR-1522` the hdiutil tool failed, `HBR-1523` the upload
    /// source or spec invalid, `HBR-1524` an ASC build-processing
    /// error (code preserved), `HBR-1525` the upload response
    /// unparseable, `HBR-1526` the chunk upload failed, `HBR-1527`
    /// the transporter delegation unavailable on this host,
    /// `HBR-1528` the transporter tool failed, `HBR-1532` the stapled
    /// ticket at the documented location does not read (HM-81 slice d,
    /// HM-83 slice c, HM-84, HM-85 slices a/b/c and the ticket-location
    /// slice, HM-86 slices a/b/c, HM-87).
    ///
    /// # Panics
    ///
    /// Never for the variants this enum defines: all three helper
    /// matches carry a fallback arm, so the `expect` below is the
    /// exhaustive coverage contract, not a reachable panic.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        self.client_diagnostic()
            .or_else(|| self.packaging_diagnostic())
            .or_else(|| self.upload_diagnostic())
            .or_else(|| self.identity_diagnostic())
            .expect("every DistError variant carries a registered code")
    }

    /// The diagnostics the ASC/notary/staple surface carries
    /// (`HBR-1501`..`HBR-1513`).
    #[must_use]
    fn client_diagnostic(&self) -> Option<Diagnostic> {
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
            DistError::TicketUnreadable { detail } => (
                codes::TICKET_UNREADABLE,
                format!("the stapled ticket does not read: {detail}"),
                "staple the notarized bundle with xcrun stapler staple and keep its ticket \
                 at the documented Contents/CodeResources location; the reader refuses a \
                 missing, malformed or symlink-escaping ticket before trusting it",
            ),
            _ => return None,
        };
        Some(Diagnostic::new(Code::new(code), message, remediation))
    }

    /// The diagnostics the packaging surface carries (HM-86:
    /// `HBR-1514`..`HBR-1522`).
    #[must_use]
    fn packaging_diagnostic(&self) -> Option<Diagnostic> {
        let (code, message, remediation) = match self {
            DistError::ZipSourceInvalid { detail } => (
                codes::ZIP_SOURCE_INVALID,
                format!("the zip source tree is unreadable or the target unwritable: {detail}"),
                "point the writer at a readable source tree and a writable .zip target; \
                 the walk records symlinks verbatim and never follows them, so no entry \
                 needs to resolve outside the tree",
            ),
            DistError::ZipContainerUnreadable { detail } => (
                codes::ZIP_CONTAINER_UNREADABLE,
                format!("the zip container does not read: {detail}"),
                "the reader parses the stored-method containers hobereau writes (fixed \
                 timestamps, the tree's real modes); rebuild the archive with write_zip \
                 or point the reader at the container it produced",
            ),
            DistError::ZipEntryUnsafe { detail } => (
                codes::ZIP_ENTRY_UNSAFE,
                format!("the zip carries an unsafe entry: {detail}"),
                "the container carries a traversal, absolute or symlink-escape entry and \
                 is refused before any extraction; check the archive's source — an \
                 honest container never carries these shapes",
            ),
            DistError::PkgSourceInvalid { detail } => (
                codes::PKG_SOURCE_INVALID,
                format!("the pkg payload tree is unreadable or the spec invalid: {detail}"),
                "point the builder at a readable payload tree and a writable .pkg target; \
                 the walk records symlinks verbatim and never follows them, and the \
                 Distribution fields come from the PkgSpec, not the build host",
            ),
            DistError::PkgContainerUnreadable { detail } => (
                codes::PKG_CONTAINER_UNREADABLE,
                format!("the pkg container does not read: {detail}"),
                "the readers parse the flat .pkg containers hobereau writes (the xar \
                 header, the stored zlib TOC, the stored gzip cpio payload, the \
                 mkbom-shaped Bom); rebuild the package with build_pkg or point the \
                 reader at the container it produced",
            ),
            DistError::PkgSignatureFailed { detail } => (
                codes::PKG_SIGNATURE_FAILED,
                format!("the pkg signature step failed: {detail}"),
                "signing rides the hbr-sign CMS seam with a file-loaded identity (a \
                 PKCS#12 or PEM pair, no Keychain); check the identity loads and the \
                 Developer ID Installer certificate chain is complete, then re-sign",
            ),
            DistError::DmgSourceInvalid { detail } => (
                codes::DMG_SOURCE_INVALID,
                format!("the dmg source tree or digest record is unreadable: {detail}"),
                "point the digest at a readable source tree (the walk records links, \
                 never follows them) and keep the <image>.hbr-digest.json sidecar next \
                 to the image the creation wrote",
            ),
            DistError::DmgDigestMismatch { recorded, computed } => (
                codes::DMG_DIGEST_MISMATCH,
                format!(
                    "the tree digest does not match the record: recorded {recorded}, \
                     computed {computed}"
                ),
                "the mounted image's contents changed since the creation recorded the \
                 digest; rebuild the image from a source tree you trust, or re-record \
                 the digest after verifying the change is intentional",
            ),
            DistError::DmgUnavailable { detail } => (
                codes::DMG_UNAVAILABLE,
                format!("the dmg delegation cannot run on this host: {detail}"),
                "creating images delegates to the macOS hdiutil (Xcode's toolchain); \
                 run the create-and-record flow on a macOS host, or let the corpus lane \
                 carry it — the tree digest, the record sidecar and the comparison run \
                 on every host",
            ),
            DistError::DmgFailed { exit, detail } => (
                codes::DMG_FAILED,
                format!("the hdiutil tool failed (exit {exit}): {detail}"),
                "read the tool's own diagnostics in the detail; hdiutil reports the \
                 failing stage (in-memory image creation, format conversion, \
                 encryption), fix the source tree or the image options and create again",
            ),
            _ => return None,
        };
        Some(Diagnostic::new(Code::new(code), message, remediation))
    }

    /// The diagnostics the upload surface carries (HM-87:
    /// `HBR-1523`..`HBR-1528`).
    #[must_use]
    fn upload_diagnostic(&self) -> Option<Diagnostic> {
        let (code, message, remediation) = match self {
            DistError::UploadSourceInvalid { detail } => (
                codes::ASC_UPLOAD_SOURCE_INVALID,
                format!("the upload source file or spec is invalid: {detail}"),
                "the reservation declares the file's name, platform and byte size and the \
                 commit compares the received bytes against the declared size; check the \
                 spec's fileName and platform values and the bytes that ride the chunk PUTs",
            ),
            DistError::AscProcessingError { code, description } => (
                codes::ASC_PROCESSING_ERROR,
                format!(
                    "App Store Connect reported a build-processing error (ASC code {code}): \
                     {description}"
                ),
                "the ASC error code is preserved in this message (A3); look the code up in \
                 Apple's build-upload documentation, fix what the description names in the \
                 bundle or the build, and upload a new build — the FAILED delivery state is \
                 terminal and never re-processes",
            ),
            DistError::UploadResponseInvalid { detail } => (
                codes::ASC_UPLOAD_RESPONSE_INVALID,
                format!("the App Store Connect upload response does not parse: {detail}"),
                "the upload responses answer with the JSON:API envelopes the buildUploads \
                 and buildUploadFiles resources document (the reservation record, the file \
                 record with its uploadOperations, the delivery state with its errors \
                 array); verify the recorded fixture or the transport payload against \
                 those shapes before parsing",
            ),
            DistError::ChunkUploadFailed { index, status } => (
                codes::ASC_CHUNK_UPLOAD_FAILED,
                format!("the chunk upload failed (chunk {index}, status {status})"),
                "the presigned PUT for that part reported a non-2xx status; resume the \
                 upload — the journal records exactly the completed chunks, so the retry \
                 re-sends only the missing part (Apple: a part can be resent any time \
                 before the commit) — or restart with a fresh reservation if the URLs \
                 expired (the Expires timestamp in the upload URL)",
            ),
            DistError::TransporterUnavailable { detail } => (
                codes::ASC_TRANSPORTER_UNAVAILABLE,
                format!("the iTMSTransporter delegation cannot run on this host: {detail}"),
                "the legacy transporter is the macOS lane's fallback backend; run the \
                 upload on a macOS host with the tool installed, or use the asc-api \
                 backend whose chunked resumable flow runs on every host",
            ),
            DistError::TransporterFailed { exit, detail } => (
                codes::ASC_TRANSPORTER_FAILED,
                format!("the iTMSTransporter tool failed (exit {exit}): {detail}"),
                "read the tool's own diagnostics in the detail (the delegation prints the \
                 tool's log), fix what the transporter reports and upload again",
            ),
            _ => return None,
        };
        Some(Diagnostic::new(Code::new(code), message, remediation))
    }

    /// The diagnostics the cross-host identity gate carries (HM-102 slice
    /// c, A1: `HBR-1529`..`HBR-1530`).
    #[must_use]
    fn identity_diagnostic(&self) -> Option<Diagnostic> {
        let (code, message, remediation) = match self {
            DistError::IdentitySourceUnreadable { detail } => (
                codes::IDENTITY_SOURCE_UNREADABLE,
                format!("the pre-signature digest's input does not read: {detail}"),
                "the digest reads the executable as a Mach-O and strips its embedded signature; \
                 point it at a complete executable image the linker produced, not a truncated \
                 or partially copied file",
            ),
            DistError::ShipIdentityMismatch { linux, macos } => (
                codes::SHIP_IDENTITY_MISMATCH,
                format!(
                    "the Linux pre-signature digest {linux} differs from the macOS reference {macos}"
                ),
                "both hosts must build the same source with the same Swift version and SDK \
                 (the ADR-0031 matrix); a differing digest means the toolchains, the linkers or \
                 the inputs differ — compare the two build reports, align the versions, and \
                 ship the macOS reference build until they agree",
            ),
            _ => return None,
        };
        Some(Diagnostic::new(Code::new(code), message, remediation))
    }
}

/// The `hbr-dist` result alias: every failure is a typed [`DistError`].
pub type DistResult<T> = Result<T, DistError>;
