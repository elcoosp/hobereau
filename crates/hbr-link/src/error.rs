//! The `hbr-link` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0701`…`HBR-0709`, docs/ARCHITECTURE.md §8, HM-10 + HM-26).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0701`: the link request is structurally invalid.
    pub const REQUEST_INVALID: u16 = 701;
    /// `HBR-0702`: unknown linker flag (A1: refused with a fix string).
    pub const UNKNOWN_FLAG: u16 = 702;
    /// `HBR-0703`: the linker probe failed (A1: fail closed).
    pub const PROBE_FAILED: u16 = 703;
    /// `HBR-0704`: the linker binary could not be located.
    pub const LINKER_MISSING: u16 = 704;
    /// `HBR-0705`: the link tool invocation reported failure.
    pub const TOOL_FAILED: u16 = 705;
    /// `HBR-0706`: the link output is missing or not a parseable Mach-O.
    pub const OUTPUT_INVALID: u16 = 706;
    /// `HBR-0707`: the double-link verification found differing outputs.
    pub const VERIFY_MISMATCH: u16 = 707;
    /// `HBR-0708`: a library kind the backend cannot synthesize (refused
    /// with a fix, HM-26).
    pub const LIBRARY_KIND_UNSUPPORTED: u16 = 708;
    /// `HBR-0709`: the link key preimage is invalid (HM-26).
    pub const KEY_INVALID: u16 = 709;
}

/// Errors raised by `hbr-link` while locating, probing and driving
/// linkers. Every variant maps to a registered HBR code via
/// [`LinkError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    /// The link request is structurally invalid (no inputs, empty output).
    #[error("link request is invalid: {detail}")]
    RequestInvalid {
        /// What is wrong with the request.
        detail: String,
    },
    /// An unknown linker flag was refused (A4: with a fix string).
    #[error("unknown linker flag: {flag}")]
    UnknownFlag {
        /// The offending flag.
        flag: String,
        /// The fix: the known-flag table the flag must come from.
        fix: String,
    },
    /// The linker probe failed (A1: fail closed with remediation).
    #[error("linker probe failed: {detail}")]
    ProbeFailed {
        /// The tool and the underlying problem.
        detail: String,
    },
    /// The linker binary could not be located.
    #[error("linker binary is unavailable: {detail}")]
    LinkerMissing {
        /// What was searched and not found.
        detail: String,
    },
    /// The link tool invocation reported failure.
    #[error("link tool invocation failed: {detail}")]
    ToolFailed {
        /// The tool, exit code and captured stderr.
        detail: String,
    },
    /// The link output is missing or not a parseable Mach-O.
    #[error("link output is invalid: {detail}")]
    OutputInvalid {
        /// The path and the underlying problem.
        detail: String,
    },
    /// The double-link verification found differing outputs (A3).
    #[error("link verification failed: outputs differ: {detail}")]
    VerifyMismatch {
        /// The two output paths and digests.
        detail: String,
    },
    /// A library kind the backend cannot synthesize into argv — refused
    /// with a fix string, never silently dropped (HM-26; the plan's own
    /// risk mitigation: "refuse the rest loudly").
    #[error("the linker cannot synthesize the library kind: {kind}")]
    LibraryKindUnsupported {
        /// The unsupported kind's model name (`framework_hidden`).
        kind: String,
        /// The fix: the real ld64 spelling or the backend that owns it.
        fix: String,
    },
    /// The link key preimage is invalid: an out-of-worktree absolute path
    /// cannot enter the A.6 preimage (HM-26 A2).
    #[error("the link key preimage is invalid: {detail}")]
    KeyInvalid {
        /// The offending element and the underlying rejection.
        detail: String,
    },
}

impl LinkError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0701` invalid request, `HBR-0702` unknown flag, `HBR-0703`
    /// probe failure, `HBR-0704` missing linker, `HBR-0705` tool failure,
    /// `HBR-0706` invalid output, `HBR-0707` verification mismatch,
    /// `HBR-0708` unsupported library kind, `HBR-0709` invalid key
    /// preimage.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            LinkError::RequestInvalid { detail } => (
                codes::REQUEST_INVALID,
                format!("link request is invalid: {detail}"),
                "the request needs at least one object/archive input and a non-empty output \
                 path; check the graph builder that assembled it",
                detail.clone(),
            ),
            LinkError::UnknownFlag { flag, fix } => (
                codes::UNKNOWN_FLAG,
                format!("unknown linker flag: {flag}"),
                fix.as_str(),
                flag.clone(),
            ),
            LinkError::ProbeFailed { detail } => (
                codes::PROBE_FAILED,
                format!("linker probe failed: {detail}"),
                "check the pgr/ld binary, the fixture link output and that the backend config \
                 matches reality; backend=peregrine fails closed on probe failure (§5.5, HM-10 \
                 A1)",
                detail.clone(),
            ),
            LinkError::LinkerMissing { detail } => (
                codes::LINKER_MISSING,
                format!("linker binary is unavailable: {detail}"),
                "set [link].peregrine in hobereau.toml, the HBR_PGR env var, or put pgr on \
                 PATH; ld lives under <DEVELOPER_DIR>/Toolchains/XcodeDefault.xctoolchain/usr/bin",
                detail.clone(),
            ),
            LinkError::ToolFailed { detail } => (
                codes::TOOL_FAILED,
                format!("link tool invocation failed: {detail}"),
                "check the captured stderr and the ld64-shaped argv; the linker must exit 0 \
                 for the action to produce output",
                detail.clone(),
            ),
            LinkError::OutputInvalid { detail } => (
                codes::OUTPUT_INVALID,
                format!("link output is invalid: {detail}"),
                "the linker must produce a readable Mach-O at the -o path; probe parses it \
                 with the object crate (§5.5)",
                detail.clone(),
            ),
            LinkError::VerifyMismatch { detail } => (
                codes::VERIFY_MISMATCH,
                format!("link verification failed: outputs differ: {detail}"),
                "the double-linked outputs are not byte-identical; check for nondeterministic \
                 inputs or linker flags and re-run hobereau verify",
                detail.clone(),
            ),
            LinkError::LibraryKindUnsupported { kind, fix } => (
                codes::LIBRARY_KIND_UNSUPPORTED,
                format!("the linker cannot synthesize the library kind: {kind}"),
                fix.as_str(),
                kind.clone(),
            ),
            LinkError::KeyInvalid { detail } => (
                codes::KEY_INVALID,
                format!("the link key preimage is invalid: {detail}"),
                "keep object, archive and search paths repo-relative tokens under the \
                 worktree root and avoid out-of-root absolute rpaths; SDK identity rides the \
                 key's sdk fingerprint, never its argv",
                detail.clone(),
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-link")
            .with_context("detail", detail)
    }
}

/// Convenience alias for `hbr-link` results.
pub type LinkResult<T> = Result<T, LinkError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                LinkError::RequestInvalid {
                    detail: "empty".to_owned(),
                },
                "HBR-0701",
            ),
            (
                LinkError::UnknownFlag {
                    flag: "-x".to_owned(),
                    fix: "use -dead_strip".to_owned(),
                },
                "HBR-0702",
            ),
            (
                LinkError::ProbeFailed {
                    detail: "exit 1".to_owned(),
                },
                "HBR-0703",
            ),
            (
                LinkError::LinkerMissing {
                    detail: "no pgr".to_owned(),
                },
                "HBR-0704",
            ),
            (
                LinkError::ToolFailed {
                    detail: "ld exited 1".to_owned(),
                },
                "HBR-0705",
            ),
            (
                LinkError::OutputInvalid {
                    detail: "garbage".to_owned(),
                },
                "HBR-0706",
            ),
            (
                LinkError::VerifyMismatch {
                    detail: "digests differ".to_owned(),
                },
                "HBR-0707",
            ),
            (
                LinkError::LibraryKindUnsupported {
                    kind: "framework_hidden".to_owned(),
                    fix: "use a static-library token".to_owned(),
                },
                "HBR-0708",
            ),
            (
                LinkError::KeyInvalid {
                    detail: "absolute path".to_owned(),
                },
                "HBR-0709",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        // A4: the unknown-flag refusal carries the fix string verbatim.
        let refused = LinkError::UnknownFlag {
            flag: "-frobnicate".to_owned(),
            fix: "use one of the known flags".to_owned(),
        };
        assert_eq!(
            refused.diagnostic().remediation(),
            "use one of the known flags"
        );
    }
}
