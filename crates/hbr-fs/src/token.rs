//! The [`PathToken`] hermetic-path type and the [`CaseFoldSet`] collision
//! detector (docs/ARCHITECTURE.md A.6 "Digests and paths";
//! milestones/HM-05.md).
//!
//! A token renders `@repo/<rel>` or `@cas/<digest>`; it never contains an
//! absolute path or `..`, so the same file at two different checkout roots
//! yields an identical token.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use crate::error::{FsError, FsResult};

/// Which namespace a token lives in. The order (`Repo` before `Cas`) is the
/// stable sort order across mixed sets: repo tokens keep their lexicographic
/// order, cas tokens sort after them by digest text.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum TokenKind {
    /// A path inside the worktree, rendered `@repo/<rel>`.
    Repo,
    /// A CAS-resident blob, rendered `@cas/<digest>` (HM-05 adds the
    /// variant; the digest text is validated on construction).
    Cas,
}

/// A hermetic token: a repo-relative normalized path or a CAS digest. The
/// value is stored as the normalized string; the `@repo/`/`@cas/` prefixes
/// are rendering conventions, not storage.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PathToken {
    kind: TokenKind,
    value: String,
}

impl PathToken {
    /// Creates a repo token from a relative path. `.` components are
    /// normalized away; absolute paths, `..`, prefixes, empty inputs and
    /// non-UTF-8 components are rejected with `HBR-0003`.
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidToken`] when the input is not a normalized
    /// repo-relative path.
    pub fn new(rel: impl AsRef<Path>) -> FsResult<Self> {
        let path = rel.as_ref();
        let reject = || FsError::InvalidToken {
            token: path.display().to_string(),
        };

        let mut parts: Vec<&OsStr> = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => parts.push(part),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) | Component::ParentDir => {
                    return Err(reject());
                }
            }
        }
        if parts.is_empty() {
            return Err(reject());
        }

        let mut rel = String::new();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                rel.push('/');
            }
            let bytes = part.as_bytes();
            let text = std::str::from_utf8(bytes).map_err(|_| reject())?;
            rel.push_str(text);
        }
        Ok(PathToken {
            kind: TokenKind::Repo,
            value: rel,
        })
    }

    /// Creates a token for `path` interpreted relative to `root`, rejecting
    /// paths outside the worktree root (the root itself maps to no token).
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidToken`] when `path` is not under `root` or does not
    /// produce a non-empty relative path.
    pub fn relative_to(root: &Path, path: &Path) -> FsResult<Self> {
        let rel = path.strip_prefix(root).map_err(|_| FsError::InvalidToken {
            token: path.display().to_string(),
        })?;
        PathToken::new(rel)
    }

    /// Creates a CAS token from a 64-lowercase-hex digest text
    /// (milestones/HM-05.md scope: "`@cas/<digest>` variant").
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidDigest`] (`HBR-0009`) when the text is not 64
    /// lowercase hex characters.
    pub fn cas(hex: impl AsRef<str>) -> FsResult<Self> {
        let text = hex.as_ref();
        if !is_canon_digest(text) {
            return Err(FsError::InvalidDigest {
                input: text.to_owned(),
            });
        }
        Ok(PathToken {
            kind: TokenKind::Cas,
            value: text.to_owned(),
        })
    }

    /// True when this token names a CAS-resident blob (`@cas/`).
    #[must_use]
    pub const fn is_cas(&self) -> bool {
        matches!(self.kind, TokenKind::Cas)
    }

    /// True when this token names a worktree path (`@repo/`).
    #[must_use]
    pub const fn is_repo(&self) -> bool {
        matches!(self.kind, TokenKind::Repo)
    }

    /// The stored value: the normalized repo-relative path for repo tokens,
    /// the digest text for cas tokens.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// The value as a `PathBuf`. For cas tokens this is the digest text —
    /// it is not a filesystem path; callers materializing cas blobs resolve
    /// them against the store instead.
    #[must_use]
    pub fn as_path(&self) -> PathBuf {
        PathBuf::from(&self.value)
    }
}

/// 64 lowercase hex characters, exactly.
fn is_canon_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl fmt::Display for PathToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            TokenKind::Repo => write!(f, "@repo/{}", self.value),
            TokenKind::Cas => write!(f, "@cas/{}", self.value),
        }
    }
}

impl fmt::Debug for PathToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PathToken({self})")
    }
}

impl FromStr for PathToken {
    type Err = FsError;

    /// Parses a token from its canonical `@repo/<rel>` or `@cas/<digest>`
    /// rendering.
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidToken`] when the string lacks a known prefix or the
    /// remainder is invalid; [`FsError::InvalidDigest`] for malformed
    /// `@cas/` digests.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(hex) = s.strip_prefix("@cas/") {
            return PathToken::cas(hex);
        }
        let rel = s
            .strip_prefix("@repo/")
            .ok_or_else(|| FsError::InvalidToken {
                token: s.to_owned(),
            })?;
        PathToken::new(rel)
    }
}

/// Detects tokens that collide beyond letter case on a case-insensitive
/// volume (milestones/HM-05.md A3: "Two paths differing only by case on a
/// case-insensitive volume produce a typed collision diagnostic instead of
/// two tokens").
///
/// The set is seeded with the volume's case sensitivity (from
/// [`crate::volume::VolumeCaps`]); on a case-sensitive volume every token
/// is distinct and inserts never collide.
#[derive(Debug)]
pub struct CaseFoldSet {
    case_sensitive: bool,
    by_fold: BTreeMap<String, PathToken>,
}

impl CaseFoldSet {
    /// A set for a volume with this case sensitivity.
    #[must_use]
    pub fn new(case_sensitive: bool) -> Self {
        CaseFoldSet {
            case_sensitive,
            by_fold: BTreeMap::new(),
        }
    }

    /// Whether the volume this set models distinguishes case.
    #[must_use]
    pub const fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// Registers `token`, refusing case-fold duplicates with the typed
    /// collision diagnostic (`HBR-0012`) when the volume is
    /// case-insensitive. On a case-sensitive volume every insert is
    /// distinct.
    ///
    /// # Errors
    ///
    /// [`FsError::TokenCollision`] when an already-registered token differs
    /// from `token` only by letter case on this case-insensitive volume.
    pub fn insert(&mut self, token: PathToken) -> FsResult<()> {
        if self.case_sensitive {
            let key = token.to_string();
            self.by_fold.insert(key, token);
            return Ok(());
        }
        let fold = token.to_string().to_lowercase();
        if let Some(existing) = self.by_fold.get(&fold) {
            return Err(FsError::TokenCollision {
                existing: existing.to_string(),
                new: token.to_string(),
            });
        }
        self.by_fold.insert(fold, token);
        Ok(())
    }

    /// Whether this exact token is already registered (under this volume's
    /// case folding).
    #[must_use]
    pub fn contains(&self, token: &PathToken) -> bool {
        let key = token.to_string();
        if self.case_sensitive {
            self.by_fold.contains_key(&key)
        } else {
            self.by_fold.contains_key(&key.to_lowercase())
        }
    }

    /// How many distinct tokens (under this volume's case folding) are
    /// registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_fold.len()
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_fold.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_display_and_from_str() {
        let token = PathToken::new("src/app/main.swift").expect("valid");
        let text = token.to_string();
        assert_eq!(text, "@repo/src/app/main.swift");
        assert_eq!(PathToken::from_str(&text).expect("parses back"), token);
        assert!(token.is_repo() && !token.is_cas());
    }

    #[test]
    fn normalizes_dot_components() {
        let token = PathToken::new("./src/./app/main.swift").expect("valid");
        assert_eq!(token.as_str(), "src/app/main.swift");
    }

    #[test]
    fn cas_tokens_round_trip_and_sort_after_repo_tokens() {
        let hex = "b".repeat(64);
        let cas = PathToken::cas(&hex).expect("valid digest");
        assert_eq!(cas.to_string(), format!("@cas/{hex}"));
        assert!(cas.is_cas() && !cas.is_repo());
        assert_eq!(
            PathToken::from_str(&format!("@cas/{hex}")).expect("parse"),
            cas
        );

        let repo = PathToken::new("z.rs").expect("repo");
        let mut tokens = [cas.clone(), repo];
        tokens.sort();
        assert!(tokens[0].is_repo(), "repo tokens sort before cas tokens");
    }

    #[test]
    fn cas_rejects_non_canon_digest_text() {
        for bad in ["", "zz", &"a".repeat(63), &"a".repeat(65), &"A".repeat(64)] {
            let error = PathToken::cas(bad).expect_err("non-canon digest");
            assert_eq!(error.diagnostic().code().to_string(), "HBR-0009");
        }
    }

    #[test]
    fn case_fold_set_distinguishes_volumes() {
        let mut sensitive = CaseFoldSet::new(true);
        sensitive
            .insert(PathToken::new("a.txt").expect("t"))
            .expect("first");
        sensitive
            .insert(PathToken::new("A.txt").expect("T"))
            .expect("case-sensitive volume keeps both");
        assert_eq!(sensitive.len(), 2);

        let mut insensitive = CaseFoldSet::new(false);
        insensitive
            .insert(PathToken::new("a.txt").expect("t"))
            .expect("first");
        let error = insensitive
            .insert(PathToken::new("A.txt").expect("T"))
            .expect_err("fold collision");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0012");
        assert!(insensitive.contains(&PathToken::new("a.txt").expect("t")));
    }
}
