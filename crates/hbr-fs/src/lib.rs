//! Stable HBR-xxxx diagnostic codes, typed diagnostics and human+JSON
//! rendering for hobereau (docs/ARCHITECTURE.md §8).

#![deny(missing_docs)]

mod atomic;
mod copy;
pub mod error;
mod stat_cache;
pub mod token;
mod walk;

pub use atomic::write_atomic;
pub use copy::{CopyMechanism, FileCopy};
pub use error::{FsError, FsResult};
pub use stat_cache::StatCache;
pub use token::PathToken;
pub use walk::walk_sorted;
