//! Synchronized-folder enumeration (HM-36 scope:
//! `"PBXFileSystemSynchronizedRootGroup` with membership exception sets
//! (Xcode 16 folders), enumerated sorted at import"; pin A2: "Synchronized
//! folders enumerate files deterministically and apply membership
//! exceptions").
//!
//! ADR-0017 decision 6: membership is *include everything under the
//! folder, minus the target's exception sets* — file exception sets
//! (`PBXFileSystemSynchronizedBuildFileExceptionSet`) remove the named
//! files for their target, folder exception sets
//! (`PBXFileSystemSynchronizedFolderExceptionSet`) remove the named
//! subtrees. The walk is a sorted recursive `read_dir` over the REAL
//! directory (the filesystem edge this milestone adds to the importer),
//! and classification follows Xcode's picked-up-from-disk behavior:
//! compiler-source extensions lower to sources, headers to headers,
//! everything else to resources (fonts, `.xcassets`, `.xcstrings`
//! automatically become resources — no build-phase list exists for
//! synchronized targets).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{PbxprojError, PbxprojResult};

/// The classification of one enumerated file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncFileKind {
    /// A compiler source (`.swift`, `.m`, `.mm`, `.c`, `.cc`, `.cpp`,
    /// `.cxx`, `.s`).
    Source,
    /// A header (`.h`, `.hh`, `.hpp`).
    Header,
    /// Everything else — resources by Xcode's on-disk classification.
    Resource,
}

impl SyncFileKind {
    /// The canonical lowercase name (`"source"`, `"header"`, `"resource"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            SyncFileKind::Source => "source",
            SyncFileKind::Header => "header",
            SyncFileKind::Resource => "resource",
        }
    }
}

/// One enumerated file: its repo-relative path (inside `@repo`) and its
/// classification.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnumeratedFile {
    /// The repo-relative path (`Sources/main.swift`).
    pub rel: String,
    /// The file's classification.
    pub kind: SyncFileKind,
}

/// The membership exceptions of one target over one synchronized group:
/// file sets remove exact relative paths, folder sets remove subtrees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncExceptions {
    /// Files carved out of the target's membership (paths relative to the
    /// group directory, e.g. `Info.plist` or `Sub/inner.swift`).
    pub files: BTreeSet<String>,
    /// Subtrees carved out of the target's membership (folder paths
    /// relative to the group directory).
    pub folders: BTreeSet<String>,
}

impl SyncExceptions {
    /// True when `rel` (relative to the group directory) is excluded for
    /// this target.
    #[must_use]
    pub fn excludes(&self, rel: &str) -> bool {
        if self.files.contains(rel) {
            return true;
        }
        // A folder exception excludes every path under the named folder.
        self.folders.iter().any(|folder| {
            rel == folder
                || rel
                    .strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

/// The extensions that lower to [`SyncFileKind::Source`] (Xcode's
/// compiled-sources classification for synchronized folders).
const SOURCE_EXTENSIONS: &[&str] = &["swift", "m", "mm", "c", "cc", "cpp", "cxx", "s"];
/// The extensions that lower to [`SyncFileKind::Header`].
const HEADER_EXTENSIONS: &[&str] = &["h", "hh", "hpp"];

/// Classifies one file by extension.
#[must_use]
pub fn classify(rel: &str) -> SyncFileKind {
    let extension = Path::new(rel)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some(ext) if SOURCE_EXTENSIONS.contains(&ext) => SyncFileKind::Source,
        Some(ext) if HEADER_EXTENSIONS.contains(&ext) => SyncFileKind::Header,
        _ => SyncFileKind::Resource,
    }
}

/// Enumerates the real directory `rel_dir` (repo-relative, e.g.
/// `Sources`) under `root`, sorted deterministically, minus the target's
/// membership exceptions.
///
/// # Errors
///
/// [`PbxprojError::FilesystemLoweringUnavailable`] (`HBR-0424`) when
/// `rel_dir` escapes the root, the folder does not exist or is unreadable,
/// or any `read_dir` fails — synchronized membership is disk-backed and
/// cannot be faked.
pub fn enumerate(
    root: &Path,
    rel_dir: &str,
    exceptions: &SyncExceptions,
) -> PbxprojResult<Vec<EnumeratedFile>> {
    if rel_dir.split('/').any(|component| component == "..") || rel_dir.starts_with('/') {
        return Err(PbxprojError::FilesystemLoweringUnavailable {
            detail: format!("synchronized folder {rel_dir:?} escapes the project root"),
        });
    }
    let dir = root.join(rel_dir);
    let dir = dir
        .canonicalize()
        .map_err(|detail| PbxprojError::FilesystemLoweringUnavailable {
            detail: format!("synchronized folder {rel_dir:?} is unreadable: {detail}"),
        })?;
    if !dir.is_dir() {
        return Err(PbxprojError::FilesystemLoweringUnavailable {
            detail: format!("synchronized folder {rel_dir:?} is not a directory"),
        });
    }

    let mut files = Vec::new();
    walk(&dir, rel_dir, rel_dir, exceptions, &mut files)?;
    // Sorted at import (the pin): two runs — and two checkout roots —
    // produce identical order.
    files.sort();
    Ok(files)
}

/// Recursive sorted walk; `rel_prefix` is the walked directory's
/// repo-relative rendering and `group_prefix` the synchronized folder's
/// (fixed across the recursion — the membership exceptions are
/// GROUP-relative, e.g. `Sub/inner.swift`, so the subtraction below
/// must always run against the folder the enumerate call named, never
/// against the nested directory the walk descended into).
fn walk(
    dir: &Path,
    rel_prefix: &str,
    group_prefix: &str,
    exceptions: &SyncExceptions,
    out: &mut Vec<EnumeratedFile>,
) -> PbxprojResult<()> {
    let entries =
        fs::read_dir(dir).map_err(|detail| PbxprojError::FilesystemLoweringUnavailable {
            detail: format!("cannot read {}: {detail}", dir.display()),
        })?;
    let mut names: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .collect();
    names.sort();
    for path in names {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| PbxprojError::FilesystemLoweringUnavailable {
                detail: format!("non-UTF-8 file name under {}", dir.display()),
            })?;
        let rel_in_group = if rel_prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{rel_prefix}/{name}")
        };
        let rel_from_group = rel_in_group
            .strip_prefix(group_prefix)
            .unwrap_or(&rel_in_group)
            .trim_start_matches('/')
            .to_owned();
        if path.is_dir() {
            if exceptions.excludes(&rel_from_group) {
                continue;
            }
            walk(&path, &rel_in_group, group_prefix, exceptions, out)?;
        } else if !exceptions.excludes(&rel_from_group) {
            let kind = classify(&rel_in_group);
            out.push(EnumeratedFile {
                rel: rel_in_group,
                kind,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-pbxproj-sync-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn enumeration_is_sorted_and_exceptions_apply() {
        let root = scratch("walk");
        fs::create_dir_all(root.join("Sources/Sub")).expect("dirs");
        for file in ["Sources/b.swift", "Sources/a.swift", "Sources/Sub/c.swift"] {
            fs::write(root.join(file), "//").expect("file");
        }
        let exceptions = SyncExceptions {
            files: BTreeSet::from(["a.swift".to_owned()]),
            folders: BTreeSet::new(),
        };
        let files = enumerate(&root, "Sources", &exceptions).expect("walks");
        assert_eq!(
            files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
            vec!["Sources/Sub/c.swift", "Sources/b.swift"],
            "sorted, with the exception carved out"
        );
    }

    #[test]
    fn folder_exceptions_remove_whole_subtrees() {
        let root = scratch("folder-ex");
        fs::create_dir_all(root.join("Sources/Excluded")).expect("dirs");
        fs::write(root.join("Sources/Excluded/x.swift"), "//").expect("file");
        fs::write(root.join("Sources/kept.swift"), "//").expect("file");
        let exceptions = SyncExceptions {
            files: BTreeSet::new(),
            folders: BTreeSet::from(["Excluded".to_owned()]),
        };
        let files = enumerate(&root, "Sources", &exceptions).expect("walks");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].rel, "Sources/kept.swift");
    }

    // The membership exceptions are GROUP-relative at every depth (the
    // `SyncExceptions` doc's `Sub/inner.swift` example): a nested file
    // exception must carve the nested file out, not just top-level
    // entries. (HM-110 exposed this walk subtracting the NESTED
    // directory prefix below depth 1, which never matched a nested
    // exception.)
    #[test]
    fn nested_file_exceptions_are_group_relative() {
        let root = scratch("nested-file-ex");
        fs::create_dir_all(root.join("Sources/Sub/Deeper")).expect("dirs");
        for file in [
            "Sources/kept.swift",
            "Sources/Sub/inner.swift",
            "Sources/Sub/Deeper/innermost.swift",
        ] {
            fs::write(root.join(file), "//").expect("file");
        }
        let exceptions = SyncExceptions {
            files: BTreeSet::from([
                "Sub/inner.swift".to_owned(),
                "Sub/Deeper/innermost.swift".to_owned(),
            ]),
            folders: BTreeSet::new(),
        };
        let files = enumerate(&root, "Sources", &exceptions).expect("walks");
        assert_eq!(
            files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
            vec!["Sources/kept.swift"],
            "both nested exceptions carved out, group-relative"
        );
    }

    #[test]
    fn classification_follows_the_extension() {
        assert_eq!(classify("a/main.swift"), SyncFileKind::Source);
        assert_eq!(classify("a/main.mm"), SyncFileKind::Source);
        assert_eq!(classify("a/include.h"), SyncFileKind::Header);
        assert_eq!(classify("a/Info.plist"), SyncFileKind::Resource);
        assert_eq!(classify("a/logo.png"), SyncFileKind::Resource);
    }
}
