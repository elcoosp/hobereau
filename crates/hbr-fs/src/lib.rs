//! Hermetic filesystem primitives for hobereau: repo-relative and CAS
//! [`PathToken`]s, the content [`Digest`] newtype, the stat-guided
//! [`StatCache`], durability-leveled atomic writes, in-process reflink
//! copies with per-volume capabilities, and streaming sorted walks
//! (docs/ARCHITECTURE.md A.6, "Digests and paths"; milestones/HM-05.md).
//!
//! Everything here is content-identity plumbing: tokens make non-hermetic
//! paths unrepresentable, the stat cache decides when a re-hash is needed
//! (racy-safe, concurrent, persistent), the copy/materialize layer never
//! spawns a process (HM-05 A1: the reflink path performs zero process
//! spawns), and the walk keeps directory iteration sorted while refusing
//! symlink escapes. Errors map into the `HBR-00xx` diagnostic block via
//! [`error::FsError::diagnostic`].

#![deny(missing_docs)]

mod atomic;
mod copy;
mod digest;
pub mod error;
mod stat_cache;
pub mod token;
mod volume;
mod walk;

pub use atomic::{Durability, SyncSeam, real_sync, write_atomic, write_atomic_with};
pub use copy::{CopyMechanism, FileCopy, MaterializePolicy, SymlinkPolicy, TreeStats, copy_tree};
pub use digest::{Digest, HashPolicy, StreamingDigest};
pub use error::{FsError, FsResult};
pub use stat_cache::{CacheLoad, StatCache};
pub use token::{CaseFoldSet, PathToken};
pub use volume::{CloneFn, ProbeFn, VolumeCache, VolumeCaps};
pub use walk::{WalkIter, WalkOptions, walk_iter, walk_sorted, walk_sorted_with};
