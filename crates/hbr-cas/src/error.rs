//! The `hbr-cas` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0101`…`HBR-0111`, docs/ARCHITECTURE.md A.10).

use std::io;
use std::path::{Path, PathBuf};

use hbr_diag::{Code, Diagnostic};

/// The diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0101`: action key is invalid.
    pub const INVALID_KEY: u16 = 101;
    /// `HBR-0102`: absolute path cannot be rewritten to a token.
    pub const UNREWRITABLE_PATH: u16 = 102;
    /// `HBR-0103`: CAS write failed.
    pub const WRITE: u16 = 103;
    /// `HBR-0104`: CAS read failed.
    pub const READ: u16 = 104;
    /// `HBR-0105`: CAS content mismatch (same key, different bytes).
    pub const CONTENT_MISMATCH: u16 = 105;
    /// `HBR-0106`: CAS metadata unavailable.
    pub const META: u16 = 106;
    /// `HBR-0107`: CAS garbage collection failed.
    pub const GC: u16 = 107;
    /// `HBR-0108`: CAS clone-out failed.
    pub const CLONE_OUT: u16 = 108;
    /// `HBR-0109`: CAS blob failed verification and was quarantined.
    pub const VERIFY_MISMATCH: u16 = 109;
    /// `HBR-0110`: action cache manifest is invalid.
    pub const MANIFEST_INVALID: u16 = 110;
    /// `HBR-0111`: CAS manifest replay failed.
    pub const REPLAY: u16 = 111;
}

/// Remediation hints for the registry codes this crate emits, kept in
/// registry order (`HBR-0101`…`HBR-0111`).
mod remediations {
    /// `HBR-0101`
    pub const INVALID_KEY: &str = "build keys through hbr_cas::KeyBuilder (and the KeyRewriter \
                                   for raw argv) so the format stays hbr:v1:<domain>:<blake3-hex>";
    /// `HBR-0102`
    pub const UNREWRITABLE_PATH: &str = "rewrite absolute paths to @repo tokens through the \
                                         worktree-root prefix map before keying";
    /// `HBR-0103`
    pub const WRITE: &str = "check cache directory permissions and free space for the CAS blob \
                             path";
    /// `HBR-0104`
    pub const READ: &str =
        "check cache directory permissions; rebuild the action to regenerate the blob";
    /// `HBR-0105`
    pub const CONTENT_MISMATCH: &str =
        "the cache blob for this key holds different bytes; run hobereau clean and rebuild";
    /// `HBR-0106`
    pub const META: &str =
        "metadata is observational; rebuild the action or re-put the blob to regenerate it";
    /// `HBR-0107`
    pub const GC: &str =
        "check cache directory permissions; run hobereau clean if the sweep stays broken";
    /// `HBR-0108`
    pub const CLONE_OUT: &str = "check the destination directory permissions and free space";
    /// `HBR-0109`
    pub const VERIFY_MISMATCH: &str = "rebuild the action or re-put the content to regenerate \
                                       the blob; the quarantined copy is kept under the CAS \
                                       quarantine directory for inspection";
    /// `HBR-0110`
    pub const MANIFEST_INVALID: &str = "rebuild the action so the manifest is regenerated; \
                                        manifests are observational caches keyed by the action \
                                        key";
    /// `HBR-0111`
    pub const REPLAY: &str = "check destination directory permissions and free space; ensure \
                              every manifest entry is in the store before replaying";
}

/// Errors raised by `hbr-cas` operations. Every variant maps to a registered
/// HBR code via [`CasError::diagnostic`] (A.10 convention).
#[derive(Debug, thiserror::Error)]
pub enum CasError {
    /// A key or domain string does not match the `hbr:v1:<domain>:<blake3-hex>`
    /// contract.
    #[error("action key is invalid: {detail}")]
    InvalidKey {
        /// What is wrong with the key text.
        detail: String,
    },
    /// An argv element is an absolute path that cannot be rewritten to a
    /// `@repo/...` token (outside the worktree root, or containing `..`).
    #[error("action key input contains an absolute path outside the worktree root: {path}")]
    UnrewritablePath {
        /// The offending absolute path.
        path: String,
    },
    /// Writing a blob or meta sidecar failed.
    #[error("CAS write failed: {path}")]
    Write {
        /// The path that could not be written.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// Reading a blob failed (other than a plain miss, which is
    /// [`crate::store::Get::Miss`]).
    #[error("CAS read failed: {path}")]
    Read {
        /// The path that could not be read.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// The same key already stores different bytes — a content-addressing
    /// invariant violation that must never be papered over.
    #[error("CAS content mismatch: {key}")]
    ContentMismatch {
        /// The key whose stored bytes disagree with the new payload.
        key: String,
    },
    /// Reading or parsing the observational meta sidecar failed.
    #[error("CAS metadata unavailable: {path}")]
    Meta {
        /// The meta sidecar path.
        path: PathBuf,
        /// The underlying OS or JSON error.
        source: io::Error,
    },
    /// Mark-sweep GC failed while walking or removing store entries.
    #[error("CAS garbage collection failed: {path}")]
    Gc {
        /// The path being swept or removed.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// Materializing a blob onto the filesystem failed.
    #[error("CAS clone-out failed: {key} -> {dst}")]
    CloneOut {
        /// The key being materialized.
        key: String,
        /// The destination path.
        dst: PathBuf,
        /// The underlying copy error (hbr-fs).
        source: hbr_fs::FsError,
    },
    /// A stored blob's bytes no longer hash to its name: verify detected
    /// corruption and quarantined the copy (HM-10 A4).
    #[error("CAS blob failed verification and was quarantined: {digest}")]
    VerifyMismatch {
        /// The content digest that failed verification.
        digest: String,
    },
    /// An action-cache manifest is missing, unreadable or invalid JSON
    /// (HM-10: the manifest is an observational cache entry).
    #[error("action cache manifest is invalid: {path}")]
    ManifestInvalid {
        /// The manifest path.
        path: PathBuf,
        /// What exactly is wrong.
        detail: String,
    },
    /// Replaying a manifest failed: a content blob is missing from the
    /// store or a write failed, so no partial tree is left behind (HM-10
    /// A5).
    #[error("CAS manifest replay failed: {path}")]
    Replay {
        /// The entry path that could not be materialized.
        path: String,
        /// What exactly failed.
        detail: String,
    },
}

impl CasError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0101` invalid key, `HBR-0102` unrewritable path, `HBR-0103`
    /// write, `HBR-0104` read, `HBR-0105` content mismatch, `HBR-0106` meta,
    /// `HBR-0107` GC, `HBR-0108` clone-out, `HBR-0109` verify mismatch,
    /// `HBR-0110` manifest invalid, `HBR-0111` replay.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, message, context) = match self {
            CasError::InvalidKey { detail } => (
                codes::INVALID_KEY,
                remediations::INVALID_KEY,
                format!("action key is invalid: {detail}"),
                vec![("detail", detail.clone())],
            ),
            CasError::UnrewritablePath { path } => (
                codes::UNREWRITABLE_PATH,
                remediations::UNREWRITABLE_PATH,
                format!(
                    "action key input contains an absolute path outside the worktree root: {path}"
                ),
                vec![("path", path.clone())],
            ),
            CasError::Write { path, source } => (
                codes::WRITE,
                remediations::WRITE,
                format!("CAS write failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            CasError::Read { path, source } => (
                codes::READ,
                remediations::READ,
                format!("CAS read failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            CasError::ContentMismatch { key } => (
                codes::CONTENT_MISMATCH,
                remediations::CONTENT_MISMATCH,
                format!("CAS content mismatch: {key}"),
                vec![("key", key.clone())],
            ),
            CasError::Meta { path, source } => (
                codes::META,
                remediations::META,
                format!("CAS metadata unavailable: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            CasError::Gc { path, source } => (
                codes::GC,
                remediations::GC,
                format!("CAS garbage collection failed: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            CasError::CloneOut { key, dst, source } => (
                codes::CLONE_OUT,
                remediations::CLONE_OUT,
                format!("CAS clone-out failed: {key} -> {}", dst.display()),
                vec![
                    ("key", key.clone()),
                    ("dst", dst.display().to_string()),
                    ("source", source.to_string()),
                ],
            ),
            CasError::VerifyMismatch { digest } => (
                codes::VERIFY_MISMATCH,
                remediations::VERIFY_MISMATCH,
                format!("CAS blob failed verification and was quarantined: {digest}"),
                vec![("digest", digest.clone())],
            ),
            CasError::ManifestInvalid { path, detail } => (
                codes::MANIFEST_INVALID,
                remediations::MANIFEST_INVALID,
                format!("action cache manifest is invalid: {}", path.display()),
                vec![
                    ("path", path.display().to_string()),
                    ("detail", detail.clone()),
                ],
            ),
            CasError::Replay { path, detail } => (
                codes::REPLAY,
                remediations::REPLAY,
                format!("CAS manifest replay failed: {path}"),
                vec![("path", path.clone()), ("detail", detail.clone())],
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-cas");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-cas` results.
pub type CasResult<T> = Result<T, CasError>;

pub(crate) fn io_write(path: &Path, source: io::Error) -> CasError {
    CasError::Write {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_read(path: &Path, source: io::Error) -> CasError {
    CasError::Read {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_meta(path: &Path, source: io::Error) -> CasError {
    CasError::Meta {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_gc(path: &Path, source: io::Error) -> CasError {
    CasError::Gc {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn io_of_fs(error: hbr_fs::FsError) -> io::Error {
    match error {
        hbr_fs::FsError::AtomicWrite { source, .. }
        | hbr_fs::FsError::Copy { source, .. }
        | hbr_fs::FsError::Hash { source, .. }
        | hbr_fs::FsError::Stat { source, .. }
        | hbr_fs::FsError::Walk { source, .. } => source,
        hbr_fs::FsError::InvalidToken { token } => {
            io::Error::other(format!("invalid path token: {token}"))
        }
        hbr_fs::FsError::InvalidDigest { input } => {
            io::Error::other(format!("invalid digest text: {input}"))
        }
        hbr_fs::FsError::CacheCorrupt { path, detail } => io::Error::other(format!(
            "stat cache corrupt at {}: {detail}",
            path.display()
        )),
        hbr_fs::FsError::CacheVersion { path, detail } => io::Error::other(format!(
            "stat cache version unsupported at {}: {detail}",
            path.display()
        )),
        hbr_fs::FsError::TokenCollision { existing, new } => {
            io::Error::other(format!("case-fold collision: {existing} vs {new}"))
        }
        hbr_fs::FsError::SymlinkPolicy { link, detail } => io::Error::other(format!(
            "symlink refused by policy at {}: {detail}",
            link.display()
        )),
        hbr_fs::FsError::Hardlink { src, dst, source } => {
            let _ = (src, dst);
            source
        }
        hbr_fs::FsError::TreeCopy { root, source } => {
            let _ = root;
            source
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(CasError, &str); 11] = [
            (
                CasError::InvalidKey {
                    detail: "missing hbr:v1: prefix: x".to_owned(),
                },
                "HBR-0101",
            ),
            (
                CasError::UnrewritablePath {
                    path: "/etc/passwd".to_owned(),
                },
                "HBR-0102",
            ),
            (
                CasError::Write {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0103",
            ),
            (
                CasError::Read {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0104",
            ),
            (
                CasError::ContentMismatch {
                    key: "hbr:v1:scan:aa".to_owned(),
                },
                "HBR-0105",
            ),
            (
                CasError::Meta {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0106",
            ),
            (
                CasError::Gc {
                    path: PathBuf::from("p"),
                    source: io::Error::other("x"),
                },
                "HBR-0107",
            ),
            (
                CasError::CloneOut {
                    key: "hbr:v1:link:aa".to_owned(),
                    dst: PathBuf::from("d"),
                    source: hbr_fs::FsError::InvalidToken {
                        token: "/abs".to_owned(),
                    },
                },
                "HBR-0108",
            ),
            (
                CasError::VerifyMismatch {
                    digest: "aa".repeat(32),
                },
                "HBR-0109",
            ),
            (
                CasError::ManifestInvalid {
                    path: PathBuf::from("m"),
                    detail: "bad json".to_owned(),
                },
                "HBR-0110",
            ),
            (
                CasError::Replay {
                    path: "Contents/MacOS/Demo".to_owned(),
                    detail: "blob missing".to_owned(),
                },
                "HBR-0111",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
            assert_ne!(
                error.diagnostic().remediation(),
                "",
                "remediation present for {code}"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-cas")
            );
        }
    }

    #[test]
    fn every_registered_cas_code_has_a_remediation() {
        let registry = hbr_diag::registry();
        for entry in registry.entries() {
            if entry.crate_name() == "hbr-cas" {
                assert_ne!(entry.remediation().trim(), "");
            }
        }
    }
}
