//! The `hbr-fs` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0003`…`HBR-0015`, docs/ARCHITECTURE.md A.10 / append-only registry).

use std::io;
use std::path::{Path, PathBuf};

use hbr_diag::codes;
use hbr_diag::{Code, Diagnostic};

// The diagnostic codes for this crate are the codegen constants generated
// from crates/hbr-diag/registry.toml (HM-06 A1: adding a code requires
// editing only the registry; `cargo xtask codegen` regenerates constants).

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
    /// Digest text is not 64 lowercase hex characters.
    #[error("digest is not 64 lowercase hex characters: {input}")]
    InvalidDigest {
        /// The offending input text.
        input: String,
    },
    /// The persisted stat-cache file is corrupt: bad magic, truncated,
    /// trailing garbage, or a checksum mismatch.
    #[error("stat cache file is corrupt: {path}")]
    CacheCorrupt {
        /// The cache file.
        path: PathBuf,
        /// What made it corrupt.
        detail: String,
    },
    /// The persisted stat-cache file version is unsupported (the on-disk
    /// format moved on and the file must be rebuilt).
    #[error("stat cache file version unsupported: {detail}")]
    CacheVersion {
        /// The cache file.
        path: PathBuf,
        /// What was found.
        detail: String,
    },
    /// Two paths differ only by case on a case-insensitive volume, so only
    /// one of them can exist as a distinct token.
    #[error("path token collides on a case-insensitive volume: {existing} vs {new}")]
    TokenCollision {
        /// The token already registered.
        existing: String,
        /// The token that collided with it.
        new: String,
    },
    /// A symlink was refused by the active symlink policy: either the policy
    /// rejects links outright, or the link resolves outside the policy root.
    #[error("symlink is not allowed by the policy: {link}: {detail}")]
    SymlinkPolicy {
        /// The offending symlink.
        link: PathBuf,
        /// Why the policy refused it (reject, or the resolved target).
        detail: String,
    },
    /// A hard-link materialization (`HardlinkReadOnly`) failed; the policy
    /// is explicit, so this never falls back silently.
    #[error("hard link failed: {src} -> {dst}")]
    Hardlink {
        /// The source path.
        src: PathBuf,
        /// The destination path.
        dst: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A deterministic tree copy could not create or normalize a
    /// destination directory.
    #[error("tree copy failed: {root}")]
    TreeCopy {
        /// The destination directory that failed.
        root: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
}

/// The result alias every `hbr-fs` operation returns.
pub type FsResult<T> = Result<T, FsError>;

/// One diagnostic mapping result: code, remediation, rendered message,
/// context pairs.
type Parts = (u16, &'static str, String, Vec<(&'static str, String)>);

impl FsError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0003` invalid token, `HBR-0004` stat, `HBR-0005` hash,
    /// `HBR-0006` atomic write, `HBR-0007` walk, `HBR-0008` copy,
    /// `HBR-0009` invalid digest, `HBR-0010` cache corrupt,
    /// `HBR-0011` cache version, `HBR-0012` case-fold collision,
    /// `HBR-0013` symlink policy, `HBR-0014` hard link, `HBR-0015` tree
    /// copy.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (raw, remediation, message, context) = match self {
            FsError::InvalidToken { token } | FsError::InvalidDigest { input: token } => {
                let code = match self {
                    FsError::InvalidToken { .. } => codes::FS_INVALID_TOKEN,
                    _ => codes::FS_INVALID_DIGEST,
                };
                let remediation = match self {
                    FsError::InvalidToken { .. } => {
                        "use paths that are relative to the worktree root with no '..' or \
                         absolute components"
                    }
                    _ => "pass the output of Digest::to_hex or parse a 64 lowercase hex digest",
                };
                let message = match self {
                    FsError::InvalidToken { .. } => {
                        format!("path token is not repo-relative: {token}")
                    }
                    _ => format!("digest is not 64 lowercase hex characters: {token}"),
                };
                let key = match self {
                    FsError::InvalidToken { .. } => "token",
                    _ => "input",
                };
                (code, remediation, message, vec![(key, token.clone())])
            }
            _ => self.diagnostic_rest(),
        };
        let code = Code::new(raw);
        let mut diagnostic =
            Diagnostic::new(code, message, remediation).with_context("origin", "hbr-fs");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }

    /// The mapping for every variant except the two text-validation ones.
    fn diagnostic_rest(&self) -> Parts {
        match self {
            FsError::InvalidToken { .. } | FsError::InvalidDigest { .. } => {
                unreachable!("handled by diagnostic()")
            }
            FsError::Stat { path, source: _ } => (
                codes::FS_STAT,
                "check that the input file exists and is readable",
                format!("file metadata unavailable: {}", path.display()),
                vec![("path", path.display().to_string())],
            ),
            FsError::Hash { path, source: _ } => (
                codes::FS_HASH,
                "check that the file is readable; report a bug if it disappears mid-hash",
                format!("hashing failed: {}", path.display()),
                vec![("path", path.display().to_string())],
            ),
            FsError::AtomicWrite { path, source: _ } => (
                codes::FS_ATOMIC_WRITE,
                "check directory permissions and free space for the target path",
                format!("atomic write failed: {}", path.display()),
                vec![("path", path.display().to_string())],
            ),
            FsError::Walk { root, source: _ } => (
                codes::FS_WALK,
                "check that the directory exists and is readable",
                format!("sorted walk failed: {}", root.display()),
                vec![("root", root.display().to_string())],
            ),
            FsError::Copy {
                src,
                dst,
                source: _,
            } => (
                codes::FS_COPY,
                "the fallback copy also failed; check permissions and free space",
                format!(
                    "reflink copy failed: {} -> {}",
                    src.display(),
                    dst.display()
                ),
                vec![
                    ("src", src.display().to_string()),
                    ("dst", dst.display().to_string()),
                ],
            ),
            FsError::CacheCorrupt { path, detail } => (
                codes::FS_CACHE_CORRUPT,
                "delete the file and let the next run rebuild it; the cache is a heuristic and \
                 never authoritative",
                format!("stat cache file is corrupt: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            FsError::CacheVersion { path, detail } => (
                codes::FS_CACHE_VERSION,
                "delete the stale cache file; versions are bumped when the on-disk format \
                 changes",
                format!("stat cache file version unsupported: {detail}"),
                vec![
                    ("path", path.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            _ => self.diagnostic_materialize(),
        }
    }

    /// The mapping for the materialize-policy variants (HM-05).
    fn diagnostic_materialize(&self) -> Parts {
        match self {
            FsError::TokenCollision { existing, new } => (
                codes::FS_TOKEN_COLLISION,
                "rename one of the two paths so they differ beyond case; apfs and other macos \
                 volumes fold case by default",
                format!("path token collides on a case-insensitive volume: {existing} vs {new}"),
                vec![("existing", existing.clone()), ("new", new.clone())],
            ),
            FsError::SymlinkPolicy { link, detail } => (
                codes::FS_SYMLINK_POLICY,
                "remove the symlink or pick the symlink policy that matches the volume layout; \
                 links resolving outside the worktree root are never followed",
                format!(
                    "symlink is not allowed by the policy: {}: {detail}",
                    link.display()
                ),
                vec![
                    ("link", link.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            FsError::Hardlink { src, dst, source } => (
                codes::FS_HARDLINK,
                "fall back to the copy policy for cross-device destinations; hard links stay \
                 inside one filesystem",
                format!("hard link failed: {} -> {}", src.display(), dst.display()),
                vec![
                    ("src", src.display().to_string()),
                    ("dst", dst.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            FsError::TreeCopy { root, source: _ } => (
                codes::FS_TREE_COPY,
                "check directory permissions and free space at the copy destination",
                format!("tree copy failed: {}", root.display()),
                vec![("root", root.display().to_string())],
            ),
            _ => unreachable!("handled by diagnostic() and diagnostic_rest()"),
        }
    }
}

/// Builds an [`FsError::Stat`] from a path and an io error.
pub(crate) fn io_stat<P: AsRef<Path>>(path: P, source: io::Error) -> FsError {
    FsError::Stat {
        path: path.as_ref().to_path_buf(),
        source,
    }
}

/// Builds an [`FsError::AtomicWrite`] from a path and an io error.
pub(crate) fn io_atomic<P: AsRef<Path>>(path: P, source: io::Error) -> FsError {
    FsError::AtomicWrite {
        path: path.as_ref().to_path_buf(),
        source,
    }
}

/// Builds an [`FsError::Hash`] from a path and an io error.
pub(crate) fn io_hash<P: AsRef<Path>>(path: P, source: io::Error) -> FsError {
    FsError::Hash {
        path: path.as_ref().to_path_buf(),
        source,
    }
}

/// Builds an [`FsError::Walk`] from a root and an io error.
pub(crate) fn io_walk<P: AsRef<Path>>(root: P, source: io::Error) -> FsError {
    FsError::Walk {
        root: root.as_ref().to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every variant paired with its registered code (the append-only
    /// registry block for hbr-fs).
    fn registered_cases() -> [(FsError, &'static str); 13] {
        [
            (
                FsError::InvalidToken {
                    token: "t".to_owned(),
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
            (
                FsError::InvalidDigest {
                    input: "i".to_owned(),
                },
                "HBR-0009",
            ),
            (
                FsError::CacheCorrupt {
                    path: PathBuf::from("c"),
                    detail: "bad magic".to_owned(),
                },
                "HBR-0010",
            ),
            (
                FsError::CacheVersion {
                    path: PathBuf::from("c"),
                    detail: "found 99".to_owned(),
                },
                "HBR-0011",
            ),
            (
                FsError::TokenCollision {
                    existing: "src/App.swift".to_owned(),
                    new: "src/app.swift".to_owned(),
                },
                "HBR-0012",
            ),
            (
                FsError::SymlinkPolicy {
                    link: PathBuf::from("escape.lnk"),
                    detail: "resolves outside the root".to_owned(),
                },
                "HBR-0013",
            ),
            (
                FsError::Hardlink {
                    src: PathBuf::from("s"),
                    dst: PathBuf::from("d"),
                    source: io::Error::other("x"),
                },
                "HBR-0014",
            ),
            (
                FsError::TreeCopy {
                    root: PathBuf::from("r"),
                    source: io::Error::other("x"),
                },
                "HBR-0015",
            ),
        ]
    }

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        for (error, expected) in registered_cases() {
            let diagnostic = error.diagnostic();
            assert_eq!(
                diagnostic.code().to_string(),
                expected,
                "diagnostic: {diagnostic:?}"
            );
        }
    }

    #[test]
    fn remediations_start_with_a_lowercase_verb() {
        let error = FsError::InvalidToken {
            token: "t".to_owned(),
        };
        let diagnostic = error.diagnostic();
        let remediation = diagnostic.remediation();
        let first_word = remediation.split(' ').next().unwrap_or_default();
        assert!(
            first_word
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase()),
            "remediation starts with a lowercase verb: {remediation}"
        );
    }
}
