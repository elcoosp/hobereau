//! Content-addressed storage for hobereau (docs/ARCHITECTURE.md §5.2):
//! domain-separated [`ActionKey`]s, the blob [`CasStore`], reflink-preferred
//! clone-out and mark-sweep GC.
//!
//! Keys are BLAKE3 digests of a canonical JSON preimage with a closed field
//! set (domain, toolchain/SDK fingerprints, normalized argv, sorted
//! `(PathToken, digest)` inputs, key-affecting settings — [`KeyInput`]).
//! Absolute paths, mtimes, non-whitelisted env, hostname, username,
//! wall-clock and hash-map iteration order never enter a key. Blobs live at
//! `<cache>/cas/v1/<hash[0..2]>/<hash>` next to an observational
//! `<hash>.meta` sidecar; materialization prefers a reflink and falls back
//! to a plain copy.

#![deny(missing_docs)]

mod domain;
mod error;
mod key;
mod store;

pub use domain::Domain;
pub use error::{CasError, CasResult};
pub use key::{ActionKey, KeyInput};
pub use store::{CasMeta, CasStore, Get, SweepReport};
