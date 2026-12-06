//! The [`FixtureTree`] builder (HM-08 A4): a deterministic set of files
//! that can be placed under any root, so hermeticity tests build the same
//! tree under two different checkout roots and compare the outputs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{FixturesError, FixturesResult};

/// A deterministic tree of repo-relative files. Every placement writes
/// exactly the same bytes at the same relative paths, so two roots host
/// byte-identical trees (HM-08 A4) — the basis of the R0 cross-root
/// checkout tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FixtureTree {
    files: BTreeMap<PathBuf, Vec<u8>>,
}

impl FixtureTree {
    /// Builds an empty tree.
    #[must_use]
    pub fn new() -> Self {
        FixtureTree {
            files: BTreeMap::new(),
        }
    }

    /// Adds one file at a repo-relative path (no `..`, no absolute
    /// components; normalized like a token).
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when the path is absolute, escapes
    /// the root or normalizes to nothing.
    pub fn file(
        mut self,
        relative: impl Into<PathBuf>,
        bytes: impl Into<Vec<u8>>,
    ) -> FixturesResult<Self> {
        let relative = relative.into();
        if relative.is_absolute() {
            return Err(FixturesError::InvalidInput {
                detail: format!(
                    "fixture tree paths are repo-relative: {}",
                    relative.display()
                ),
            });
        }
        let mut normalized = PathBuf::new();
        for component in relative.components() {
            match component {
                std::path::Component::Normal(part) => normalized.push(part),
                std::path::Component::CurDir => {}
                _ => {
                    return Err(FixturesError::InvalidInput {
                        detail: format!(
                            "fixture tree paths cannot escape the root: {}",
                            relative.display()
                        ),
                    });
                }
            }
        }
        if normalized.as_os_str().is_empty() {
            return Err(FixturesError::InvalidInput {
                detail: "a fixture tree path must name at least one component".to_owned(),
            });
        }
        self.files.insert(normalized, bytes.into());
        Ok(self)
    }

    /// The files of this tree, sorted by relative path (deterministic).
    #[must_use]
    pub fn files(&self) -> &BTreeMap<PathBuf, Vec<u8>> {
        &self.files
    }

    /// Places every file of the tree under `root`, creating parent
    /// directories. Two placements of the same tree under two roots differ
    /// only by the root prefix (HM-08 A4).
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when a directory or file cannot be
    /// created.
    pub fn place(&self, root: impl AsRef<Path>) -> FixturesResult<()> {
        let root = root.as_ref();
        for (relative, bytes) in &self.files {
            let target = root.join(relative);
            std::fs::create_dir_all(target.parent().unwrap_or(root)).map_err(|source| {
                FixturesError::InvalidInput {
                    detail: format!(
                        "fixture tree directory {} is not creatable: {source}",
                        target.display()
                    ),
                }
            })?;
            std::fs::write(&target, bytes).map_err(|source| FixturesError::InvalidInput {
                detail: format!(
                    "fixture file {} is not writable: {source}",
                    target.display()
                ),
            })?;
        }
        Ok(())
    }
}
