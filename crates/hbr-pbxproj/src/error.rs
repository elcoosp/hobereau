//! The `hbr-pbxproj` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0405`…`HBR-0408` and the `HBR-30xx` block allocated by HM-35 per
//! the ROADMAP A.5 crate table "HBR-04xx+30xx"; the platform code
//! `HBR-0404` is owned by `hbr-model` and emitted unchanged by the
//! importer).
//!
//! Every parse-level failure carries the [`Span`] of the offending token
//! (HM-35 A3: "Malformed input yields span-labeled diagnostics, never a
//! panic"); the lowering-level variants stay shape-only because the
//! importer works on an already-parsed AST without a file identity.

use hbr_diag::{Code, Diagnostic, Span};

/// The 1-based diagnostic codes for this crate, per the append-only
/// registry (`crates/hbr-diag/registry.toml`).
mod codes {
    /// `HBR-0405`: `OpenStep` parse error (bad delimiter, unterminated
    /// string/comment/data blob, non-string dictionary key, trailing
    /// content).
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
    /// `HBR-3001`: the document nests deeper than [`ParseLimits::max_depth`]
    /// (`crates/hbr-pbxproj/src/parser.rs`).
    pub const DEPTH_LIMIT: u16 = 3001;
    /// `HBR-3002`: the input is larger than [`ParseLimits::max_size`].
    pub const SIZE_LIMIT: u16 = 3002;
}

/// The caller-tunable parse limits (HM-35 scope: "`ParseLimits` (depth, size
/// returning typed diagnostics"). Defaults: 128 levels of nesting (an order
/// of magnitude beyond real documents, and shallow enough that the
/// recursive-descent parser can never overflow the stack on adversarial
/// input) and 64 MiB of input (a 5 MB corpus document parses with room to
/// spare; the budget is recorded by the `pbxproj_parse` bench).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseLimits {
    /// The maximum dict/array nesting depth; exceeding it fails with
    /// [`PbxprojError::DepthLimitExceeded`] (`HBR-3001`).
    pub max_depth: u32,
    /// The maximum input size in bytes; exceeding it fails with
    /// [`PbxprojError::SizeLimitExceeded`] (`HBR-3002`) before any scan.
    pub max_size: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        ParseLimits {
            max_depth: 128,
            max_size: 64 * 1024 * 1024,
        }
    }
}

/// Errors raised by the `OpenStep` parser and the model importer. Every
/// variant maps to a registered HBR code via [`PbxprojError::diagnostic`]
/// (§A.10 convention); the parse-level variants carry the [`Span`] of the
/// offending source text (HM-35 A3).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PbxprojError {
    /// The `OpenStep` text does not parse: an unterminated string, comment
    /// or data blob, a bad delimiter, a non-string dictionary key, or
    /// trailing content after the root value. The span covers the
    /// offending token (for unterminated constructs, from the opening
    /// delimiter to the end of input).
    #[error("OpenStep parse error: {message}")]
    Parse {
        /// What failed, in the registry message template's `{detail}` slot.
        message: String,
        /// The span of the offending token or construct.
        span: Span,
    },
    /// The document nests deeper than [`ParseLimits::max_depth`]. The span
    /// points at the container token that crossed the limit.
    #[error("document nesting exceeds the {limit}-level parse limit")]
    DepthLimitExceeded {
        /// The limit that was exceeded.
        limit: u32,
        /// The container token that crossed the limit.
        span: Span,
    },
    /// The input is larger than [`ParseLimits::max_size`]. Reported before
    /// any scan; the span anchors the whole input (start to end position).
    #[error("input of {actual} bytes exceeds the {limit}-byte parse limit")]
    SizeLimitExceeded {
        /// The limit that was exceeded.
        limit: usize,
        /// The actual input size in bytes.
        actual: usize,
        /// The span anchoring the input (start to end position).
        span: Span,
    },
    /// The document parses as `OpenStep` but is not a `.pbxproj` (root not a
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
    /// `HBR-0408` product type, `HBR-0404` platform (`hbr-model` owner),
    /// `HBR-3001` depth limit, `HBR-3002` size limit (the `HBR-30xx` block
    /// allocated by HM-35). Parse-level variants carry exactly one primary
    /// label over the offending span.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            PbxprojError::Parse { message, .. } => (
                codes::PARSE,
                format!("OpenStep parse error: {message}"),
                "check quotes, dictionary separators and array commas around the reported span",
                message.clone(),
            ),
            PbxprojError::DepthLimitExceeded { limit, .. } => (
                codes::DEPTH_LIMIT,
                format!("document nesting exceeds the {limit}-level parse limit"),
                "raise ParseLimits::max_depth if the document is meant to nest this deep, or \
                 flatten the object graph",
                format!("nesting exceeded {limit} levels"),
            ),
            PbxprojError::SizeLimitExceeded { limit, actual, .. } => (
                codes::SIZE_LIMIT,
                format!("input of {actual} bytes exceeds the {limit}-byte parse limit"),
                "raise ParseLimits::max_size if the document is meant to be this large, or \
                 split the project into referenced sub-documents",
                format!("{actual} bytes over the {limit}-byte limit"),
            ),
            PbxprojError::InvalidDocument { detail } => (
                codes::INVALID_DOCUMENT,
                format!("pbxproj document is invalid: {detail}"),
                "the document must be the // !$*UTF8*$! prologue followed by a root dictionary \
                 carrying archiveVersion and objects",
                detail.clone(),
            ),
            PbxprojError::InvalidObject { detail } => (
                codes::INVALID_OBJECT,
                format!("pbxproj object is invalid: {detail}"),
                "objects referenced by the target graph must carry an isa and the fields the \
                 importer consumes",
                detail.clone(),
            ),
            PbxprojError::UnsupportedProductType { detail } => (
                codes::UNSUPPORTED_PRODUCT_TYPE,
                format!("unsupported product type: {detail}"),
                "map the productType to a §5.6 product or reject the target; unknown product \
                 types fail closed, never silently skip",
                detail.clone(),
            ),
            PbxprojError::UnsupportedPlatform { detail } => (
                codes::UNSUPPORTED_PLATFORM,
                format!("unknown platform: {detail}"),
                "phase 1 targets macOS only (docs/ARCHITECTURE.md §1 non-goals)",
                detail.clone(),
            ),
        };
        let diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-pbxproj")
            .with_context("detail", detail);
        match self {
            PbxprojError::Parse { message, span } => {
                diagnostic.with_label(span.clone(), message.clone(), true)
            }
            PbxprojError::DepthLimitExceeded { limit, span } => diagnostic.with_label(
                span.clone(),
                format!("nesting exceeds {limit} levels"),
                true,
            ),
            PbxprojError::SizeLimitExceeded {
                limit,
                actual,
                span,
            } => diagnostic.with_label(
                span.clone(),
                format!("{actual} bytes over the {limit}-byte limit"),
                true,
            ),
            PbxprojError::InvalidDocument { .. }
            | PbxprojError::InvalidObject { .. }
            | PbxprojError::UnsupportedProductType { .. }
            | PbxprojError::UnsupportedPlatform { .. } => diagnostic,
        }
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
        let span = Span::new("doc.pbxproj", 1, 1, 1, 5);
        let cases = [
            (
                PbxprojError::Parse {
                    message: "at the opening brace".to_owned(),
                    span: span.clone(),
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
            (
                PbxprojError::DepthLimitExceeded {
                    limit: 128,
                    span: span.clone(),
                },
                "HBR-3001",
            ),
            (
                PbxprojError::SizeLimitExceeded {
                    limit: 64,
                    actual: 65,
                    span,
                },
                "HBR-3002",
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

    #[test]
    fn parse_level_variants_carry_one_primary_span_label() {
        let span = Span::new("doc.pbxproj", 2, 3, 2, 9);
        let spanned = [
            PbxprojError::Parse {
                message: "unterminated quoted string".to_owned(),
                span: span.clone(),
            },
            PbxprojError::DepthLimitExceeded {
                limit: 128,
                span: span.clone(),
            },
            PbxprojError::SizeLimitExceeded {
                limit: 64,
                actual: 65,
                span,
            },
        ];
        for error in spanned {
            let diagnostic = error.diagnostic();
            let primary = diagnostic
                .labels()
                .iter()
                .filter(|label| label.primary)
                .count();
            assert_eq!(primary, 1, "{error:?} carries exactly one primary label");
            assert_eq!(diagnostic.severity(), hbr_diag::Severity::Error);
        }
    }

    #[test]
    fn default_limits_match_the_documented_budget() {
        let limits = ParseLimits::default();
        assert_eq!(limits.max_depth, 128);
        assert_eq!(limits.max_size, 64 * 1024 * 1024);
    }
}
