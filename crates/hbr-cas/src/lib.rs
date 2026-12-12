//! Content-addressed storage for hobereau (docs/ARCHITECTURE.md A.6):
//! domain-separated [`ActionKey`]s over the tagged binary TLV preimage
//! ([`KeyPreimage`], ADR-0002), the blob [`CasStore`] with verify,
//! quarantine, stats and mark-sweep GC, and the [`ActionCache`] mapping
//! keys to replayable [`OutputManifest`]s.
//!
//! Keys are BLAKE3 digests of a tagged binary TLV preimage (schema version
//! [`SCHEMA_VERSION`]) with typed argv tokens ([`ArgToken`]: `Lit | Path |
//! Cas | OutputSlot`) over a closed field set — domain, schema version,
//! toolchain/SDK fingerprints, argv, sorted `(PathToken, Digest)` inputs,
//! key-affecting settings ([`KeyPreimage`]). Absolute paths, mtimes,
//! non-whitelisted env, hostname, username, wall-clock and hash-map
//! iteration order never enter a key: none of them is representable in the
//! preimage. Raw argv reaches the typed world only through the
//! [`KeyRewriter`]. JSON exists only as the human-facing `explain`
//! rendering; [`KeyPreimage::explain_diff`] names the first differing
//! preimage field. Blobs live at `<cache>/cas/v1/<hash[0..2]>/<hash>` next
//! to an observational `<hash>.meta` sidecar; materialization prefers a
//! reflink and falls back to a plain copy. An action's outputs are
//! described by a versioned [`OutputManifest`] that replays to a tree
//! whose digest equals the original (HM-10 A5). The [`PackStore`] (HM-63)
//! is an append-only pack file written through a temp stage + atomic
//! rename, so a crash during append leaves the old or the new pack, never
//! a torn object (HM-63 A1); zstd compression, compaction, migration and
//! `FastCDC` chunking are later slices.

#![deny(missing_docs)]

mod cache;
mod domain;
mod error;
mod key;
mod pack;
mod store;

pub use cache::{ActionCache, MANIFEST_SCHEMA_VERSION, ManifestEntry, OutputManifest};
pub use domain::Domain;
pub use error::{CasError, CasResult};
pub use hbr_fs::Digest;
pub use key::{
    ActionKey, ArgToken, DepOutput, KeyBuilder, KeyDiff, KeyExplain, KeyField, KeyPreimage,
    KeyRewriter, SCHEMA_VERSION,
};
pub use pack::PackStore;
pub use store::{CasMeta, CasStats, CasStore, Get, SweepReport, VerifyReport};
