//! Hermetic filesystem primitives for hobereau: repo-relative
//! [`PathToken`]s, the content [`Digest`] newtype, the stat-guided
//! [`StatCache`], atomic writes, reflink copy and sorted walks
//! (docs/ARCHITECTURE.md A.6, "Digests and paths").
//!
//! Everything here is content-identity plumbing: tokens make non-hermetic
//! paths unrepresentable, the stat cache decides when a re-hash is needed
//! (racy-safe, concurrent, persistent), and the copy/walk helpers keep
//! directory iteration sorted. Errors map into the `HBR-00xx` diagnostic
//! block via [`error::FsError::diagnostic`].

#![deny(missing_docs)]

mod atomic;
mod copy;
mod digest;
pub mod error;
mod stat_cache;
pub mod token;
mod walk;

pub use atomic::write_atomic;
pub use copy::{CopyMechanism, FileCopy};
pub use digest::{Digest, HashPolicy, StreamingDigest};
pub use error::{FsError, FsResult};
pub use stat_cache::{CacheLoad, StatCache};
pub use token::PathToken;
pub use walk::walk_sorted;
