//! The `hbr-fs` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0003`…`HBR-0008`, docs/ARCHITECTURE.md §8).

use std::io;
use std::path::{Path, PathBuf};

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0003`: path token is not repo-relative.
    pub const INVALID_TOKEN: u16 = 3;
    /// `HBR-0004`: file metadata unavailable.
    pub const STAT: u16 = 4;
    /// `HBR-0005`: hashing failed.
    pub const HASH: u16 = 5;
    /// `HBR-0006`: atomic write failed.
    pub const ATOMIC_WRITE: u16 = 6;
    /// `HBR-0007`: sorted walk failed.
    pub const WALK: u16 = 7;
    /// `HBR-0008`: reflink copy failed.
    pub const COPY: u16 = 8;
}

/// Errors raised by `hbr-fs` operations. Every variant maps to a registered
/// HBR code via [`FsError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum FsError {
    /// A path is not a repo-relative token (absolute, `..`, empty, or
    /// outside the worktree root).
    #[error("path token is not repo-relative: {token}")]
    InvalidToken {
        /// The offending path or token text.
        token: String,
    },
    /// File metadata could not be read.
    #[error("file metadata unavailable: {path}")]
    Stat {
        /// The file whose metadata was needed.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A file could not be read for hashing.
    #[error("hashing failed: {path}")]
    Hash {
        /// The file being hashed.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// An atomic write (temp + rename) failed.
    #[error("atomic write failed: {path}")]
    AtomicWrite {
        /// The final target path.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A sorted directory walk failed.
    #[error("sorted walk failed: {root}")]
    Walk {
        /// The directory that was being walked.
        root: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A copy failed on both the reflink path and the plain-copy fallback.
    #[error("reflink copy failed: {src} -> {dst}")]
    Copy {
        /// The source path.
        src: PathBuf,
        /// The destination path.
        dst: PathBuf,
        /// The underlying OS error from the last attempt.
        source: io::Error,
    },
}

impl FsError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0003` invalid token, `HBR-0004` stat, `HBR-0005` hash,
    /// `HBR-0006` atomic write, `HBR-0007` walk, `HBR-0008` copy.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let remediation = |code: u16| -> &'static str {
            match code {
                codes::INVALID_TOKEN => {
                    "use paths that are relative to the worktree root with no '..' or absolute \
                     components"
                }
                codes::STAT => "check that the input file exists and is readable",
                codes::HASH => {
                    "check that the file is readable; report a bug if it disappears \
                                mid-hash"
                }
                codes::ATOMIC_WRITE => {
                    "check directory permissions and free space for the \
                                        target path"
                }
                codes::WALK => "check that the directory exists and is readable",
                _ => "the fallback copy also failed; check permissions and free space",
            }
        };
        let (code, message, context) = match self {
            FsError::InvalidToken { token } => (
                codes::INVALID_TOKEN,
                format!("path token is not repo-relative: {token}"),
                vec![("token", token.clone())],
            ),
            FsError::Stat { path, source } => (
                codes::STAT,
                format!("file metadata unavailable: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            FsError::Hash { path, source } => (
                codes::HASH,
                format!("hashing failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            FsError::AtomicWrite { path, source } => (
                codes::ATOMIC_WRITE,
                format!("atomic write failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            FsError::Walk { root, source } => (
                codes::WALK,
                format!("sorted walk failed: {}", root.display()),
                vec![
                    ("root", root.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            FsError::Copy { src, dst, source } => (
                codes::COPY,
                format!(
                    "reflink copy failed: {} -> {}",
                    src.display(),
                    dst.display()
                ),
                vec![
                    ("src", src.display().to_string()),
                    ("dst", dst.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation(code))
            .with_context("origin", "hbr-fs");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-fs` results.
pub type FsResult<T> = Result<T, FsError>;

pub(crate) fn io_stat(path: &Path, source: io::Error) -> FsError {
    FsError::Stat {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_hash(path: &Path, source: io::Error) -> FsError {
    FsError::Hash {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_atomic(path: &Path, source: io::Error) -> FsError {
    FsError::AtomicWrite {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_walk(root: &Path, source: io::Error) -> FsError {
    FsError::Walk {
        root: root.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(FsError, &str); 6] = [
            (
                FsError::InvalidToken {
                    token: "/abs".to_owned(),
                },
                "HBR-0003",
            ),
            (
                FsError::Stat {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0004",
            ),
            (
                FsError::Hash {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0005",
            ),
            (
                FsError::AtomicWrite {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0006",
            ),
            (
                FsError::Walk {
                    root: PathBuf::from("r"),
                    source: io::Error::other("x"),
                },
                "HBR-0007",
            ),
            (
                FsError::Copy {
                    src: PathBuf::from("s"),
                    dst: PathBuf::from("d"),
                    source: io::Error::other("x"),
                },
                "HBR-0008",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
            assert!(
                !error.diagnostic().remediation().is_empty(),
                "remediation present for {code}"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-fs")
            );
        }
    }
}
