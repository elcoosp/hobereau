//! The `hbr-fixtures` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0301`…`HBR-0304`, docs/ARCHITECTURE.md §8).

use std::io;
use std::path::PathBuf;

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0301`: fake driver received an unexpected tool invocation.
    pub const UNEXPECTED_ARGV: u16 = 301;
    /// `HBR-0302`: fixture builder input is invalid.
    pub const INVALID_INPUT: u16 = 302;
    /// `HBR-0303`: golden mismatch.
    pub const GOLDEN_MISMATCH: u16 = 303;
    /// `HBR-0304`: golden harness I/O failed.
    pub const GOLDEN_IO: u16 = 304;
}

/// Errors raised by `hbr-fixtures` helpers. Every variant maps to a
/// registered HBR code via [`FixturesError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum FixturesError {
    /// The [`FakeDriver`](crate::FakeDriver) received an argv that no
    /// scripted step prefixes.
    #[error("fake driver has no scripted response for argv: {argv}")]
    UnexpectedArgv {
        /// The full unmatched argv, space-joined.
        argv: String,
        /// The argv diff naming the closest scripted candidate.
        detail: String,
    },
    /// A fixture builder or golden renderer received invalid input
    /// (duplicate object keys, oversized names, non-finite reals,
    /// over-deep nesting).
    #[error("fixture builder input is invalid: {detail}")]
    InvalidInput {
        /// What was wrong and why.
        detail: String,
    },
    /// A golden comparison failed; the file on disk was left untouched.
    #[error("golden mismatch: {path}")]
    GoldenMismatch {
        /// The golden file that differs.
        path: PathBuf,
        /// BLAKE3 digest of the golden bytes on disk.
        expected: String,
        /// BLAKE3 digest of the rendered bytes.
        actual: String,
    },
    /// Reading or writing a golden file failed I/O-wise.
    #[error("golden harness I/O failed: {path}")]
    GoldenIo {
        /// The golden file involved.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
}

impl FixturesError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0301` unexpected argv, `HBR-0302` invalid input,
    /// `HBR-0303` golden mismatch, `HBR-0304` golden harness I/O.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, message, context) = match self {
            FixturesError::UnexpectedArgv { argv, detail } => (
                codes::UNEXPECTED_ARGV,
                "add a scripted step whose argv pattern prefixes this invocation; the detail \
                 context carries the argv diff",
                format!("fake driver has no scripted response for argv: {argv}"),
                vec![("argv", argv.clone()), ("detail", detail.clone())],
            ),
            FixturesError::InvalidInput { detail } => (
                codes::INVALID_INPUT,
                "fix the fixture builder arguments; builders are deterministic and never fall \
                 back silently",
                format!("fixture builder input is invalid: {detail}"),
                vec![("detail", detail.clone())],
            ),
            FixturesError::GoldenMismatch {
                path,
                expected,
                actual,
            } => (
                codes::GOLDEN_MISMATCH,
                "re-run with HBR_UPDATE_GOLDENS=1 to refresh the golden file if the new render \
                 is intentional",
                format!("golden mismatch: {}", path.display()),
                vec![("expected", expected.clone()), ("actual", actual.clone())],
            ),
            FixturesError::GoldenIo { path, source } => (
                codes::GOLDEN_IO,
                "check that the golden directory exists and is writable",
                format!("golden harness I/O failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-fixtures");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-fixtures` results.
pub type FixturesResult<T> = Result<T, FixturesError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let variants = [
            (FixturesError::UnexpectedArgv {
                argv: "clang -c x.c".to_owned(),
                detail: "argv diff: argv[0]".to_owned(),
            }),
            (FixturesError::InvalidInput {
                detail: "empty name".to_owned(),
            }),
            (FixturesError::GoldenMismatch {
                path: PathBuf::from("golden.json"),
                expected: "aa".repeat(32),
                actual: "bb".repeat(32),
            }),
            (FixturesError::GoldenIo {
                path: PathBuf::from("golden.json"),
                source: io::Error::other("disk"),
            }),
        ];
        let expected = [301, 302, 303, 304];
        for (error, code) in variants.iter().zip(expected) {
            assert_eq!(error.diagnostic().code(), Code::new(code));
        }
    }

    #[test]
    fn display_matches_thiserror_template() {
        let error = FixturesError::InvalidInput {
            detail: "empty name".to_owned(),
        };
        assert_eq!(
            error.to_string(),
            "fixture builder input is invalid: empty name"
        );
    }
}
