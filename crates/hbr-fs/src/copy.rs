//! In-process materialization: reflink-preferred copies, materialize
//! policies, symlink policies and deterministic tree copies
//! (milestones/HM-05.md).
//!
//! The v1 architecture spawned `/bin/cp -c` once per file; v2 replaces it
//! with the audited `reflink-copy` leaf dependency (ADR-0005, decision D5),
//! so the reflink path performs zero process spawns (HM-05 A1). Every
//! invocation of a real Apple tool still rides the `ToolDriver` seam in
//! `hbr-exec`; this crate performs none.

use std::collections::HashSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::{FsError, FsResult, io_stat};
use crate::volume::{CloneFn, ProbeFn, VolumeCache};

/// How a successful copy materialized the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMechanism {
    /// The file was cloned in-process via clonefile/FICLONE (no process
    /// spawned; HM-05 A1).
    Reflink,
    /// The destination is a hard link to the source (`HardlinkReadOnly`).
    Hardlink,
    /// The file was copied with `std::fs::copy`.
    Fallback,
}

/// Which materialization strategy [`FileCopy`] applies
/// (milestones/HM-05.md scope: "Materialize policy: `Reflink` | `Copy` |
/// `HardlinkReadOnly`").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaterializePolicy {
    /// Try the in-process reflink first; fall back to `std::fs::copy` when
    /// the clone fails (cross-device, unsupported volume).
    #[default]
    Reflink,
    /// Always copy bytes; the reflink attempt is skipped even on volumes
    /// that support it.
    Copy,
    /// Hard-link the source and mark the destination read-only. An explicit
    /// policy never degrades silently: a hard-link failure is a typed error
    /// (`HBR-0014`), not a quiet copy.
    HardlinkReadOnly,
}

/// How symlinks are treated by [`copy_tree`] and the walk seam
/// (milestones/HM-05.md scope: "`SymlinkPolicy` {Reject, FollowWithin(root),
/// Record}").
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SymlinkPolicy {
    /// Any symlink is a typed error (`HBR-0013`); nothing is followed.
    Reject,
    /// Symlinks whose target resolves inside `root` are followed; anything
    /// resolving outside is a typed error (`HBR-0013`). Symlink cycles are
    /// detected and reported.
    FollowWithin(PathBuf),
    /// Symlinks are recorded as symlinks — recreated at the destination or
    /// yielded as tokens — and never followed. The default never follows a
    /// link: the pin says symlinks are never silently followed out of the
    /// worktree root (HM-05 A4).
    #[default]
    Record,
}

/// Copies files, preferring the in-process reflink. The capability probe and
/// the clone closure are injectable so both outcomes are testable with fakes
/// (the HM-02 A3 pattern carried over).
pub struct FileCopy {
    policy: MaterializePolicy,
    volumes: VolumeCache,
    clone: CloneFn,
}

impl FileCopy {
    /// The real backend: an in-process clonefile/FICLONE attempt
    /// (`reflink-copy`) and a per-device capability cache probing under
    /// unpredictable scratch names.
    #[must_use]
    pub fn new() -> Self {
        FileCopy {
            policy: MaterializePolicy::default(),
            volumes: VolumeCache::new(),
            clone: Arc::new(|src: &Path, dst: &Path| reflink_copy::reflink(src, dst)),
        }
    }

    /// The real backend with an explicit materialize policy.
    #[must_use]
    pub fn with_policy(policy: MaterializePolicy) -> Self {
        FileCopy {
            policy,
            volumes: VolumeCache::new(),
            clone: Arc::new(|src: &Path, dst: &Path| reflink_copy::reflink(src, dst)),
        }
    }

    /// A custom backend with an injected capability probe and clone closure
    /// (tests, or callers that wrap the kernel interface themselves).
    #[must_use]
    pub fn custom(probe: ProbeFn, clone: CloneFn) -> Self {
        FileCopy {
            policy: MaterializePolicy::default(),
            volumes: VolumeCache::custom(probe),
            clone,
        }
    }

    /// The active materialize policy.
    #[must_use]
    pub const fn policy(&self) -> MaterializePolicy {
        self.policy
    }

    /// Switches the materialize policy.
    pub fn set_policy(&mut self, policy: MaterializePolicy) {
        self.policy = policy;
    }

    /// The per-device capability cache backing reflink decisions.
    #[must_use]
    pub const fn volumes(&self) -> &VolumeCache {
        &self.volumes
    }

    /// Copies `src` to `dst` under the active policy.
    ///
    /// - `Reflink`: one capability lookup for the destination volume, one
    ///   in-process clone attempt; any clone failure (including a
    ///   cross-device `EXDEV`) falls back to `std::fs::copy` without error
    ///   (HM-05 A2).
    /// - `Copy`: plain bytes, no clone attempt.
    /// - `HardlinkReadOnly`: link + read-only mode; failures are typed
    ///   errors (`HBR-0014`).
    ///
    /// # Errors
    ///
    /// [`crate::error::FsError::Copy`] (`HBR-0008`) when the materialization
    /// itself fails; [`crate::error::FsError::Hardlink`] (`HBR-0014`) when
    /// the explicit hard-link policy fails.
    pub fn copy_file(&self, src: &Path, dst: &Path) -> FsResult<CopyMechanism> {
        match self.policy {
            MaterializePolicy::Copy => Self::fallback(src, dst).map(|()| CopyMechanism::Fallback),
            MaterializePolicy::HardlinkReadOnly => Self::hardlink_read_only(src, dst),
            MaterializePolicy::Reflink => {
                let dev = dev_of_directory(dst)?;
                let caps = self.volumes.caps_for(dev)?;
                if caps.reflink && (self.clone)(src, dst).is_ok() {
                    return Ok(CopyMechanism::Reflink);
                }
                Self::fallback(src, dst).map(|()| CopyMechanism::Fallback)
            }
        }
    }

    /// The plain-copy fallback; the error carries the `Copy` diagnostic.
    fn fallback(src: &Path, dst: &Path) -> FsResult<()> {
        std::fs::copy(src, dst)
            .map(|_| ())
            .map_err(|source| FsError::Copy {
                src: src.to_path_buf(),
                dst: dst.to_path_buf(),
                source,
            })
    }

    /// Hard-link + read-only mode; never silently downgraded to a copy.
    fn hardlink_read_only(src: &Path, dst: &Path) -> FsResult<CopyMechanism> {
        std::fs::hard_link(src, dst).map_err(|source| FsError::Hardlink {
            src: src.to_path_buf(),
            dst: dst.to_path_buf(),
            source,
        })?;
        std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o444)).map_err(
            |source| FsError::Hardlink {
                src: src.to_path_buf(),
                dst: dst.to_path_buf(),
                source,
            },
        )?;
        Ok(CopyMechanism::Hardlink)
    }
}

impl Default for FileCopy {
    fn default() -> Self {
        FileCopy::new()
    }
}

/// What one [`copy_tree`] materialized (introspection for callers, tests and
/// benches).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeStats {
    /// Regular files materialized.
    pub files: u64,
    /// Directories created.
    pub dirs: u64,
    /// Symlinks recorded (never followed) under [`SymlinkPolicy::Record`].
    pub symlinks: u64,
}

/// Copies the tree rooted at `src_root` into `dst_root` deterministically:
/// entries are visited in sorted order, directory and file modes are
/// normalized (directories `0o755`, files `0o644` plus the executable bit
/// when the source had one), and symlinks follow `symlinks`.
///
/// The parent of `dst_root` must exist; `dst_root` itself is created. A
/// destination inside the source tree is refused (the mirror-loop guard).
///
/// # Errors
///
/// [`FsError::TreeCopy`] (`HBR-0015`) when a directory cannot be created or
/// normalized or when the destination sits inside the source,
/// [`FsError::Copy`]/[`FsError::Hardlink`] when a file fails to materialize,
/// [`FsError::SymlinkPolicy`] (`HBR-0013`) when a link is refused,
/// [`FsError::Stat`] when metadata is unreadable.
pub fn copy_tree(
    src_root: &Path,
    dst_root: &Path,
    policy: MaterializePolicy,
    symlinks: &SymlinkPolicy,
    copy: &FileCopy,
) -> FsResult<TreeStats> {
    // Guard the mirror-loop hazard: a destination inside the source tree
    // would be walked by its own copy, recursing forever.
    let src_canonical = std::fs::canonicalize(src_root).map_err(|source| FsError::TreeCopy {
        root: src_root.to_path_buf(),
        source,
    })?;
    let dst_canonical = if dst_root.exists() {
        std::fs::canonicalize(dst_root).map_err(|source| FsError::TreeCopy {
            root: dst_root.to_path_buf(),
            source,
        })?
    } else {
        let parent = dst_root.parent().unwrap_or(dst_root);
        std::fs::canonicalize(parent)
            .map(|canonical| canonical.join(dst_root.file_name().unwrap_or_default()))
            .map_err(|source| FsError::TreeCopy {
                root: dst_root.to_path_buf(),
                source,
            })?
    };
    if dst_canonical.starts_with(&src_canonical) {
        return Err(FsError::TreeCopy {
            root: dst_root.to_path_buf(),
            source: std::io::Error::other(
                "destination directory is inside the source tree; materialize to a sibling path",
            ),
        });
    }
    std::fs::create_dir_all(dst_root).map_err(|source| FsError::TreeCopy {
        root: dst_root.to_path_buf(),
        source,
    })?;
    normalize_dir_mode(dst_root)?;
    let mut stats = TreeStats::default();
    let mut visited = HashSet::new();
    copy_tree_inner(
        src_root,
        dst_root,
        policy,
        symlinks,
        copy,
        &mut stats,
        &mut visited,
    )?;
    Ok(stats)
}

/// One recursive step of the deterministic tree copy.
fn copy_tree_inner(
    src: &Path,
    dst: &Path,
    policy: MaterializePolicy,
    symlinks: &SymlinkPolicy,
    copy: &FileCopy,
    stats: &mut TreeStats,
    visited: &mut HashSet<PathBuf>,
) -> FsResult<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(src)
        .map_err(|source| crate::error::io_walk(src, source))?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in entries {
        let target = dst.join(entry.file_name().expect("entry has a file name"));
        let file_type = entry
            .symlink_metadata()
            .map_err(|source| io_stat(&entry, source))?;
        if file_type.is_symlink() {
            materialize_symlink(&entry, &target, symlinks, policy, copy, stats, visited)?;
        } else if file_type.is_dir() {
            std::fs::create_dir_all(&target).map_err(|source| FsError::TreeCopy {
                root: target.clone(),
                source,
            })?;
            normalize_dir_mode(&target)?;
            stats.dirs += 1;
            copy_tree_inner(&entry, &target, policy, symlinks, copy, stats, visited)?;
        } else {
            copy.copy_file(&entry, &target)?;
            normalize_file_mode(&entry, &target)?;
            stats.files += 1;
        }
    }
    Ok(())
}

/// Applies [`SymlinkPolicy`] to one symlink entry.
fn materialize_symlink(
    link: &Path,
    dst: &Path,
    symlinks: &SymlinkPolicy,
    policy: MaterializePolicy,
    copy: &FileCopy,
    stats: &mut TreeStats,
    visited: &mut HashSet<PathBuf>,
) -> FsResult<()> {
    match symlinks {
        SymlinkPolicy::Reject => Err(FsError::SymlinkPolicy {
            link: link.to_path_buf(),
            detail: "the reject policy refuses every symlink".to_owned(),
        }),
        SymlinkPolicy::Record => {
            let target = std::fs::read_link(link).map_err(|source| io_stat(link, source))?;
            recreate_symlink(&target, dst)?;
            stats.symlinks += 1;
            Ok(())
        }
        SymlinkPolicy::FollowWithin(root) => {
            let resolved = std::fs::canonicalize(link).map_err(|source| io_stat(link, source))?;
            let root_canonical =
                std::fs::canonicalize(root).map_err(|source| io_stat(root, source))?;
            if !resolved.starts_with(&root_canonical) {
                return Err(FsError::SymlinkPolicy {
                    link: link.to_path_buf(),
                    detail: format!("resolves outside the root: {}", resolved.display()),
                });
            }
            let meta = std::fs::metadata(&resolved).map_err(|source| io_stat(&resolved, source))?;
            if meta.is_dir() {
                if !visited.insert(resolved.clone()) {
                    return Err(FsError::SymlinkPolicy {
                        link: link.to_path_buf(),
                        detail: format!("symlink cycle through {}", resolved.display()),
                    });
                }
                std::fs::create_dir_all(dst).map_err(|source| FsError::TreeCopy {
                    root: dst.to_path_buf(),
                    source,
                })?;
                normalize_dir_mode(dst)?;
                stats.dirs += 1;
                copy_tree_inner(&resolved, dst, policy, symlinks, copy, stats, visited)?;
            } else {
                copy.copy_file(&resolved, dst)?;
                normalize_file_mode(&resolved, dst)?;
                stats.files += 1;
            }
            Ok(())
        }
    }
}

/// Recreates a symlink verbatim (record, never follow).
fn recreate_symlink(target: &Path, dst: &Path) -> FsResult<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, dst).map_err(|source| FsError::TreeCopy {
        root: dst.to_path_buf(),
        source,
    })
}

/// Directories normalize to `0o755` so copies do not inherit umask variance.
fn normalize_dir_mode(path: &Path) -> FsResult<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|source| {
        FsError::TreeCopy {
            root: path.to_path_buf(),
            source,
        }
    })
}

/// Files normalize to `0o644`, or `0o755` when the source was executable.
fn normalize_file_mode(src: &Path, dst: &Path) -> FsResult<()> {
    let mode = std::fs::metadata(src)
        .map_err(|source| io_stat(src, source))?
        .permissions()
        .mode();
    let normalized = if mode & 0o111 == 0 { 0o644 } else { 0o755 };
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(normalized)).map_err(|source| {
        FsError::TreeCopy {
            root: dst.to_path_buf(),
            source,
        }
    })
}

/// The device id of the directory that will receive a copy (the volume the
/// reflink attempt targets).
fn dev_of_directory(path: &Path) -> FsResult<u64> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let meta = std::fs::metadata(dir).map_err(|source| io_stat(dir, source))?;
    Ok(meta.dev())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volume::VolumeCaps;
    use std::sync::Mutex;

    #[test]
    fn mechanism_labels_are_distinct() {
        assert_ne!(CopyMechanism::Reflink, CopyMechanism::Fallback);
        assert_ne!(CopyMechanism::Hardlink, CopyMechanism::Fallback);
        let copy: CopyMechanism = CopyMechanism::Fallback;
        assert!(matches!(copy, CopyMechanism::Fallback));
    }

    #[test]
    fn copy_policy_never_attempts_the_clone() {
        let attempts: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
        let recorder = Arc::clone(&attempts);
        let mut file_copy = FileCopy::custom(
            Arc::new(|_dev, _dir| VolumeCaps {
                reflink: true,
                case_sensitive: true,
            }),
            Arc::new(move |_src, _dst| {
                *recorder.lock().expect("lock") += 1;
                Ok(())
            }),
        );
        file_copy.set_policy(MaterializePolicy::Copy);
        let dir = std::env::temp_dir().join(format!("hbr-fs-copytest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let src = dir.join("in.bin");
        let dst = dir.join("out.bin");
        std::fs::write(&src, b"x").expect("src");
        let mechanism = file_copy.copy_file(&src, &dst).expect("copy");
        assert_eq!(mechanism, CopyMechanism::Fallback);
        assert_eq!(*attempts.lock().expect("lock"), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlink_policy_default_is_record() {
        assert_eq!(SymlinkPolicy::default(), SymlinkPolicy::Record);
    }
}
