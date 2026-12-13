//! The `hbr-sign` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0807`…`HBR-0810` from HM-13, `HBR-1401`…`HBR-1403` from HM-78;
//! the codes are appended to the registry, never reused).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0807`: bundle signature inputs are unreadable.
    pub const INPUTS_UNREADABLE: u16 = 807;
    /// `HBR-0808`: an existing embedded signature is malformed.
    pub const MALFORMED_SIGNATURE: u16 = 808;
    /// `HBR-0809`: the re-sealed blob does not fit its reserved space.
    pub const BLOB_SPACE_EXHAUSTED: u16 = 809;
    /// `HBR-0810`: the `Info.plist` carries no `CFBundleIdentifier`.
    pub const MISSING_IDENTIFIER: u16 = 810;
    /// `HBR-1403`: the Mach-O signature edit (strip / re-append) failed.
    pub const MACH_O_EDIT: u16 = 1403;
}

/// Errors raised by `hbr-sign` while re-sealing an assembled bundle.
/// Every variant maps to a registered HBR code via
/// [`SignError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// `Contents/Info.plist` or `Contents/MacOS/<executable>` is missing
    /// or unreadable (the bundle was never assembled, or was cleaned).
    #[error("bundle signature inputs are unreadable at {path}: {detail}")]
    InputsUnreadable {
        /// The unread file, relative to the bundle root.
        path: String,
        /// The underlying error text or the missing-key detail.
        detail: String,
    },
    /// The executable carries a trailing signature magic that does not
    /// parse as a well-formed embedded `CS_SuperBlob`.
    #[error("existing code signature is malformed: {detail}")]
    MalformedSignature {
        /// What failed to parse.
        detail: String,
    },
    /// The emitted blob exceeds the reserved `LC_CODE_SIGNATURE` space,
    /// or the executable exceeds the 32-bit `CodeDirectory` extent.
    #[error("the re-sealed signature does not fit: {detail}")]
    BlobSpaceExhausted {
        /// The concrete size mismatch.
        detail: String,
    },
    /// The `Info.plist` has no `CFBundleIdentifier`; the identifier is the
    /// `CodeDirectory`'s identity and cannot be invented.
    #[error("Info.plist carries no CFBundleIdentifier")]
    MissingIdentifier,
    /// The Mach-O strip / re-append edit failed: the image does not take
    /// load-command edits (no `__LINKEDIT`, no header-page room, wrong
    /// filetype, or an existing region that must be stripped first).
    #[error("the Mach-O signature edit failed: {detail}")]
    MachOEdit {
        /// The concrete edit that could not be applied.
        detail: String,
    },
}

impl SignError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0807` unreadable inputs, `HBR-0808` malformed existing
    /// signature, `HBR-0809` blob space exhausted, `HBR-0810` missing
    /// bundle identifier, `HBR-1403` Mach-O signature edit failure
    /// (HM-78).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            SignError::InputsUnreadable { path, detail } => (
                codes::INPUTS_UNREADABLE,
                format!("bundle signature inputs are unreadable at {path}: {detail}"),
                "the bundle tree must be assembled (HM-11) before re-sealing; \
                 Contents/Info.plist and Contents/MacOS/<executable> must exist and be \
                 readable",
            ),
            SignError::MalformedSignature { detail } => (
                codes::MALFORMED_SIGNATURE,
                format!("existing code signature is malformed: {detail}"),
                "the executable carries a trailing signature magic that does not parse as \
                 an embedded CS_SuperBlob; re-link the binary before re-sealing",
            ),
            SignError::BlobSpaceExhausted { detail } => (
                codes::BLOB_SPACE_EXHAUSTED,
                format!("the re-sealed signature does not fit: {detail}"),
                "the emitted blob exceeds the reserved LC_CODE_SIGNATURE space (or the \
                 32-bit CodeDirectory extent); re-link the binary with additional \
                 signature space",
            ),
            SignError::MissingIdentifier => (
                codes::MISSING_IDENTIFIER,
                "Info.plist carries no CFBundleIdentifier".to_owned(),
                "set the bundle identifier via PRODUCT_BUNDLE_IDENTIFIER / \
                 INFOPLIST_KEY_CFBundleIdentifier or the [project].bundle_identifier \
                 manifest field (HM-12)",
            ),
            SignError::MachOEdit { detail } => (
                codes::MACH_O_EDIT,
                format!("the Mach-O signature edit failed: {detail}"),
                "the executable must be a Mach-O execute-family image with a __LINKEDIT \
                 segment and header-page room for an LC_CODE_SIGNATURE load command; \
                 re-link the binary, or strip its declared signature region first",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The result alias for `hbr-sign` operations.
pub type SignResult<T> = Result<T, SignError>;
