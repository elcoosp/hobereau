//! The typed `hbr-sdk` errors, mapped into the registry's `HBR-26xx` block
//! (HM-101, ADR-0031): every refusal — a malformed xar container, an
//! unknown payload encoding, a corrupt pbzx chunk, a malformed cpio entry,
//! a not-an-Apple-archive input, an unsupported (Swift, SDK) pair, a failed
//! extraction — is a stable diagnostic, never a silent drop or a partial
//! extraction.

use hbr_diag::codes::{
    SDK_SDK_CPIO_MALFORMED, SDK_SDK_CROSS_COMPILE_FAILED, SDK_SDK_EXTRACT_FAILED,
    SDK_SDK_IMPORT_REFUSED, SDK_SDK_PAIR_UNSUPPORTED, SDK_SDK_PAYLOAD_CORRUPT,
    SDK_SDK_PAYLOAD_ENCODING_UNKNOWN, SDK_SDK_SWIFT_RESOURCE_DIR_INVALID, SDK_SDK_XAR_MALFORMED,
};
use hbr_diag::{Code, Diagnostic};

/// The typed hbr-sdk error (HM-101 deliverable): every variant maps to its
/// registry diagnostic via [`SdkError::diagnostic`].
#[derive(Debug, thiserror::Error)]
pub enum SdkError {
    /// The archive's xar container is malformed (`HBR-2601`): a bad magic,
    /// a header that claims more TOC than the file holds, an unparseable
    /// TOC document, a TOC entry whose heap slice runs past the file end,
    /// or a stored checksum that does not match the bytes. The importer
    /// reads the container as-is and never repairs it.
    #[error("the archive's xar container is malformed: {detail}")]
    XarMalformed {
        /// What exactly failed.
        detail: String,
    },
    /// The payload entry is stored under an encoding the importer does not
    /// decode (`HBR-2602`): Apple's XIP packaging stores the payload as the
    /// raw pbzx stream; a gzip/bzip2/base64-encoded payload entry is not
    /// an Xcode XIP, and decoding one would be a best-effort guess.
    #[error("the xip payload entry uses an encoding the importer does not decode: {encoding}")]
    PayloadEncodingUnknown {
        /// The encoding attribute the TOC named.
        encoding: String,
    },
    /// The pbzx payload failed to decode (`HBR-2603`): a chunk header that
    /// claims an absurd size, or an xz stream that errors mid-chunk. The
    /// chunks are independent, so a failure means the archive is truncated
    /// or corrupt — never silently skipped.
    #[error("the pbzx payload failed to decode: {detail}")]
    PayloadCorrupt {
        /// What exactly failed.
        detail: String,
    },
    /// The decoded payload is not a well-formed cpio tree (`HBR-2604`): a
    /// bad magic, a truncated header, a name or file body that runs past
    /// the stream end, or a missing trailer. The import stops rather than
    /// extracting a partial SDK.
    #[error("the payload's cpio archive is malformed: {detail}")]
    CpioMalformed {
        /// What exactly failed.
        detail: String,
    },
    /// The input is not an archive the importer accepts (`HBR-2605`): the
    /// file is not an xar container, or the xar holds no `payload` file
    /// entry (an Xcode.xip and an SDK archive both carry one). The FENCE
    /// holds: the importer never downloads or redistributes SDK content.
    #[error("the archive is not an Xcode or SDK archive the importer accepts: {detail}")]
    ImportRefused {
        /// What exactly failed.
        detail: String,
    },
    /// The (Swift, SDK) pair is not in ADR-0031's supported matrix
    /// (`HBR-2606`, the A4 matrix's conservative default row): an
    /// unsupported pair is a typed refusal, never a best-effort build.
    #[error("the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}")]
    PairUnsupported {
        /// What the matrix looked up.
        detail: String,
    },
    /// The extraction could not write the tree (`HBR-2607`): an I/O failure
    /// writing a file, a directory, or the final marker. The staging tree
    /// is removed on any failure, so the cache never holds a half-written
    /// SDK.
    #[error("the SDK extraction failed to write the tree: {detail}")]
    ExtractFailed {
        /// What exactly failed.
        detail: String,
    },
    /// The cross-compile action failed (`HBR-2608`): the driver refused,
    /// `swiftc` exited non-zero, or no artifact landed. The plan is
    /// deterministic, so a failing action is a host-lane disagreement —
    /// the detail carries the tool's own stderr.
    #[error("the cross-compile action failed: {detail}")]
    CrossCompileFailed {
        /// What executed and what failed.
        detail: String,
    },
    /// The user-supplied Darwin Swift resource root is unusable
    /// (`HBR-2609`): the directory or the target's platform support
    /// directory under it is missing. A wrong host resource root would
    /// otherwise fail deep inside `swiftc`, so the plan refuses first.
    #[error("the Darwin Swift resource directory is not usable: {detail}")]
    ResourceDirInvalid {
        /// What exactly is missing.
        detail: String,
    },
}

/// A convenience alias.
pub type SdkResult<T> = Result<T, SdkError>;

impl SdkError {
    /// The registry diagnostic for this error (A.10: stable codes; the
    /// remediation never names an absolute path).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            Self::XarMalformed { detail } => (
                Code::new(SDK_SDK_XAR_MALFORMED),
                format!("the archive's xar container is malformed: {detail}"),
                "re-obtain the archive from the source the user supplied; the importer \
                 reads the xar table of contents as-is and never repairs a truncated or \
                 edited container",
            ),
            Self::PayloadEncodingUnknown { encoding } => (
                Code::new(SDK_SDK_PAYLOAD_ENCODING_UNKNOWN),
                format!(
                    "the xip payload entry uses an encoding the importer does not \
                     decode: {encoding}"
                ),
                "the importer decodes the raw pbzx stream Apple's XIP packaging stores; \
                 an additionally encoded (gzip, bzip2 or base64) payload entry is not an \
                 Xcode XIP — verify the archive is a genuine Xcode.xip or SDK archive \
                 and re-run the import",
            ),
            Self::PayloadCorrupt { detail } => (
                Code::new(SDK_SDK_PAYLOAD_CORRUPT),
                format!("the pbzx payload failed to decode: {detail}"),
                "the payload chunks are independent xz streams; a failure mid-stream \
                 means the archive is truncated or corrupt — re-obtain the archive and \
                 re-run the import",
            ),
            Self::CpioMalformed { detail } => (
                Code::new(SDK_SDK_CPIO_MALFORMED),
                format!("the payload's cpio archive is malformed: {detail}"),
                "the pbzx payload must decode to a newc-format cpio tree; a malformed \
                 entry stops the import rather than extracting a partial SDK — \
                 re-obtain the archive and re-run the import",
            ),
            Self::ImportRefused { detail } => (
                Code::new(SDK_SDK_IMPORT_REFUSED),
                format!(
                    "the archive is not an Xcode or SDK archive the importer accepts: \
                     {detail}"
                ),
                "supply the Xcode.xip, Xcode.app or SDK archive itself; the importer \
                 looks for the xar payload entry, decodes it and fingerprints the \
                 result — it never repairs, downloads or redistributes SDK content \
                 (ADR-0031)",
            ),
            Self::PairUnsupported { detail } => (
                Code::new(SDK_SDK_PAIR_UNSUPPORTED),
                format!("the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}"),
                "ADR-0031 records the supported (Swift, SDK) matrix; upgrade the \
                 toolchain or supply the SDK version the pair row names, or record a \
                 matrix pass with evidence before extending support",
            ),
            Self::ExtractFailed { detail } => (
                Code::new(SDK_SDK_EXTRACT_FAILED),
                format!("the SDK extraction failed to write the tree: {detail}"),
                "check the cache root's permissions and free space; a failed extraction \
                 is removed before the fingerprinted directory is created, so the cache \
                 never holds a half-written SDK",
            ),
            Self::CrossCompileFailed { detail } => (
                Code::new(SDK_SDK_CROSS_COMPILE_FAILED),
                format!("the cross-compile action failed: {detail}"),
                "read the tool's stderr in the detail; the plan the lane executes is \
                 deterministic (ADR-0031), so a failing action means the toolchain or the \
                 SDK disagrees with the plan — fix the host lane, never patch the plan",
            ),
            Self::ResourceDirInvalid { detail } => (
                Code::new(SDK_SDK_SWIFT_RESOURCE_DIR_INVALID),
                format!("the Darwin Swift resource directory is not usable: {detail}"),
                "supply the Xcode toolchain's usr/lib/swift directory (or an SE-0387 \
                 Swift SDK's Swift resources) that carries the target platform's \
                 support files under iphoneos, iphonesimulator or macosx; never point \
                 at the platform SDK itself",
            ),
        };
        Diagnostic::new(code, message, remediation).with_context("origin", "hbr-sdk")
    }
}
