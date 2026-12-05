//! The [`PathToken`] hermetic-path type (docs/ARCHITECTURE.md §5.1).

use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use crate::error::{FsError, FsResult};

/// A repo-relative, `/`-separated, normalized path rendered as
/// `@repo/<rel>` (docs/ARCHITECTURE.md §5.1). A token never contains an
/// absolute path, a `..` component, or the worktree root itself, so the same
/// file at two different checkout roots yields an identical token.
///
/// The value is stored as the normalized relative path string; `@repo/` is a
/// rendering convention, not storage.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PathToken {
    rel: String,
}

impl PathToken {
    /// Creates a token from a relative path. `.` components are normalized
    /// away; absolute paths, `..`, prefixes and empty inputs are rejected
    /// with `HBR-0003`.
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
        Ok(PathToken { rel })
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

    /// The normalized relative path, `/`-separated, without the `@repo/`
    /// prefix.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.rel
    }

    /// The relative path as a `PathBuf` (for filesystem joins).
    #[must_use]
    pub fn as_path(&self) -> PathBuf {
        PathBuf::from(&self.rel)
    }
}

impl fmt::Display for PathToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@repo/{}", self.rel)
    }
}

impl fmt::Debug for PathToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PathToken({self})")
    }
}

impl FromStr for PathToken {
    type Err = FsError;

    /// Parses a token from its canonical `@repo/<rel>` rendering.
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidToken`] when the string lacks the `@repo/` prefix
    /// or the remainder is not a valid relative path.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let rel = s
            .strip_prefix("@repo/")
            .ok_or_else(|| FsError::InvalidToken {
                token: s.to_owned(),
            })?;
        PathToken::new(rel)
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
    }

    #[test]
    fn normalizes_dot_components() {
        let token = PathToken::new("./src/./app/main.swift").expect("valid");
        assert_eq!(token.as_str(), "src/app/main.swift");
    }
}
