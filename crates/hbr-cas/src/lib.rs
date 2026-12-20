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
//! is the segment pack engine: append-only pack segments
//! (`pack-NNNNNN.pack`) of CRC-verified records (zstd-compressed above a
//! threshold) committed through the `pack.manifest` fence — a crash
//! during append leaves the old or the new pack, never a torn object
//! (HM-63 A1). The v1 loose store migrates into it digest-verified
//! ([`migrate_loose_to_packs`], A2), large blobs chunk at content-defined
//! boundaries so similar binaries share chunks ([`ChunkStore`] +
//! [`FastCDC`], A3), and GC reclaims unreferenced pack entries via
//! compaction ([`PackStore::compact`], A4).

#![deny(missing_docs)]

mod cache;
mod chunker;
mod chunks;
mod domain;
mod error;
mod key;
mod migrate;
mod pack;
pub mod sim;
mod store;

pub use cache::{ActionCache, MANIFEST_SCHEMA_VERSION, ManifestEntry, OutputManifest};
pub use chunker::FastCDC;
pub use chunks::{CHUNK_MANIFEST_SCHEMA, ChunkManifest, ChunkRef, ChunkStore};
pub use domain::Domain;
pub use error::{CasError, CasResult};
pub use hbr_fs::Digest;
pub use key::{
    ActionKey, ArgToken, DepOutput, KeyBuilder, KeyDiff, KeyExplain, KeyField, KeyPreimage,
    KeyRewriter, SCHEMA_VERSION,
};
pub use migrate::{MigrateReport, migrate_loose_to_packs};
pub use pack::{CompactionReport, PackStore};
pub use store::{CasMeta, CasStats, CasStore, Get, SweepReport, VerifyReport};
