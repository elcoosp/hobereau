//! The `hbr-pbxproj` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0405`…`HBR-0408`, docs/ARCHITECTURE.md §8; the platform code
//! `HBR-0404` is owned by `hbr-model` and emitted unchanged by the importer).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0405`:  parse error.
    pub const PARSE: u16 = 405;
    /// `HBR-0406`: the `pbxproj` document is invalid (no root dict / no
    /// `objects`).
    pub const INVALID_DOCUMENT: u16 = 406;
    /// `HBR-0407`: a `pbxproj` object is invalid (missing name, broken
    /// reference, non-string build setting).
    pub const INVALID_OBJECT: u16 = 407;
    /// `HBR-0408`: unsupported product type (A3: fail closed).
    pub const UNSUPPORTED_PRODUCT_TYPE: u16 = 408;
    /// `HBR-0404`: unknown platform (owned by `hbr-model`).
    pub const UNSUPPORTED_PLATFORM: u16 = 404;
}

/// Errors raised by the  parser and the model importer. Every
/// variant maps to a registered HBR code via [`PbxprojError::diagnostic`]
/// (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PbxprojError {
    /// The  text does not parse (unterminated string, bad
    /// delimiter, non-string dictionary key, trailing content).
    #[error("OpenStep parse error: {detail}")]
    Parse {
        /// What failed and at which offset.
        detail: String,
    },
    /// The document parses as  but is not a `.pbxproj` (root not a
    /// dictionary, `objects` missing or not a dictionary).
    #[error("pbxproj document is invalid: {detail}")]
    InvalidDocument {
        /// What is missing or has the wrong shape.
        detail: String,
    },
    /// An object referenced by the target graph is invalid.
    #[error("pbxproj object is invalid: {detail}")]
    InvalidObject {
        /// The object id and the missing or wrong-shaped field.
        detail: String,
    },
    /// A `productType` outside the seven §5.6 products — unknown product
    /// types produce a diagnostic, never a silent skip (HM-07 A3).
    #[error("unsupported product type: {detail}")]
    UnsupportedProductType {
        /// The offending `productType` string (or its absence).
        detail: String,
    },
    /// An `SDKROOT` outside the phase-1 platform set (macOS only, §1).
    #[error("unknown platform: {detail}")]
    UnsupportedPlatform {
        /// The offending `SDKROOT` value.
        detail: String,
    },
}

impl PbxprojError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0405` parse, `HBR-0406` document, `HBR-0407` object,
    /// `HBR-0408` product type, `HBR-0404` platform (`hbr-model` owner).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            PbxprojError::Parse { detail } => (
                codes::PARSE,
                format!("OpenStep parse error: {detail}"),
                "check quotes, dictionary separators and array commas around the reported \
                 offset",
                detail,
            ),
            PbxprojError::InvalidDocument { detail } => (
                codes::INVALID_DOCUMENT,
                format!("pbxproj document is invalid: {detail}"),
                "the document must be the // !$*UTF8*$! prologue followed by a root dictionary \
                 carrying archiveVersion and objects",
                detail,
            ),
            PbxprojError::InvalidObject { detail } => (
                codes::INVALID_OBJECT,
                format!("pbxproj object is invalid: {detail}"),
                "objects referenced by the target graph must carry an isa and the fields the \
                 importer consumes",
                detail,
            ),
            PbxprojError::UnsupportedProductType { detail } => (
                codes::UNSUPPORTED_PRODUCT_TYPE,
                format!("unsupported product type: {detail}"),
                "map the productType to a §5.6 product or reject the target; unknown product \
                 types fail closed, never silently skip",
                detail,
            ),
            PbxprojError::UnsupportedPlatform { detail } => (
                codes::UNSUPPORTED_PLATFORM,
                format!("unknown platform: {detail}"),
                "phase 1 targets macOS only (docs/ARCHITECTURE.md §1 non-goals)",
                detail,
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-pbxproj")
            .with_context("detail", detail.clone())
    }
}

/// Convenience alias for `hbr-pbxproj` results.
pub type PbxprojResult<T> = Result<T, PbxprojError>;

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                PbxprojError::Parse {
                    detail: "at offset 3".to_owned(),
                },
                "HBR-0405",
            ),
            (
                PbxprojError::InvalidDocument {
                    detail: "no objects".to_owned(),
                },
                "HBR-0406",
            ),
            (
                PbxprojError::InvalidObject {
                    detail: "target X has no name".to_owned(),
                },
                "HBR-0407",
            ),
            (
                PbxprojError::UnsupportedProductType {
                    detail: "weird".to_owned(),
                },
                "HBR-0408",
            ),
            (
                PbxprojError::UnsupportedPlatform {
                    detail: "iphoneos".to_owned(),
                },
                "HBR-0404",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-pbxproj")
            );
        }
    }
}
