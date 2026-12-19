//! The chunk store (HM-63 A3): large-blob chunking so similar binaries
//! share chunks. A blob is split at content-defined boundaries
//! ([`crate::chunker::FastCDC`]), each chunk is stored by its own digest
//! in the pack store ([`crate::pack::PackStore`]), and a per-blob chunk
//! manifest (`<cache>/chunks/v1/<2-hex>/<blob-hex>.manifest.json`) names
//! the ordered chunk digests. Reassembly concatenates the manifest's
//! chunks — the blob round-trips byte-for-byte; storing a similar blob
//! re-appends only its novel chunks (the pack's re-append is idempotent
//! on digests the pack already holds), so the stored bytes stay a
//! fraction of the blob's size.
//!
//! Chunk manifests are loose JSON files written through
//! [`hbr_fs::write_atomic`]; the chunk payloads live in the pack (the
//! same segment store plain content blobs use).

use std::path::{Path, PathBuf};

use hbr_fs::{Digest, write_atomic};
use serde::{Deserialize, Serialize};

use crate::chunker::FastCDC;
use crate::error::{CasError, CasResult, io_of_fs, io_read, io_write};
use crate::pack::PackStore;

/// The chunk manifest schema.
pub const CHUNK_MANIFEST_SCHEMA: &str = "hbr-chunk-manifest-v1";

/// One chunk of a chunked blob: its digest and its raw length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    /// The chunk's BLAKE3 digest, lowercase hex.
    pub digest: String,
    /// The chunk's length in bytes.
    pub len: u32,
}

/// The per-blob chunk manifest: the ordered chunk digests that
/// reassemble the blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkManifest {
    /// Always [`CHUNK_MANIFEST_SCHEMA`].
    pub schema: String,
    /// The blob's digest, lowercase hex.
    pub blob: String,
    /// The chunker bounds the blob was chunked with.
    pub min_chunk: u32,
    /// The target average chunk size.
    pub avg_chunk: u32,
    /// The maximum chunk size.
    pub max_chunk: u32,
    /// The ordered chunks; reassembly concatenates them in order.
    pub chunks: Vec<ChunkRef>,
}

impl ChunkManifest {
    /// Structural validation: the schema matches, the blob digest is
    /// 64 hex characters, every chunk digest is 64 hex characters and
    /// every length is nonzero.
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) with the offending
    /// detail.
    pub fn validate(&self) -> CasResult<()> {
        if self.schema != CHUNK_MANIFEST_SCHEMA {
            return Err(CasError::ManifestInvalid {
                path: PathBuf::new(),
                detail: format!("unsupported chunk manifest schema: {}", self.schema),
            });
        }
        if self.blob.len() != 64 || !self.blob.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CasError::ManifestInvalid {
                path: PathBuf::new(),
                detail: "the blob digest is not 64 hex characters".to_owned(),
            });
        }
        for chunk in &self.chunks {
            if chunk.digest.len() != 64 || !chunk.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(CasError::ManifestInvalid {
                    path: PathBuf::new(),
                    detail: "a chunk digest is not 64 hex characters".to_owned(),
                });
            }
            if chunk.len == 0 {
                return Err(CasError::ManifestInvalid {
                    path: PathBuf::new(),
                    detail: "a chunk length is zero".to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// The chunk store: chunker + chunk manifests over the pack store
/// (HM-63 A3).
#[derive(Debug)]
pub struct ChunkStore {
    /// The chunk-manifest root (`<cache>/chunks/v1`).
    root: PathBuf,
    /// The chunk payloads' pack store (`<cache>/pack/v1`).
    pack: PackStore,
    /// The chunker (bounds recorded in every manifest).
    chunker: FastCDC,
}

impl ChunkStore {
    /// Opens (and creates) the chunk store under `<cache>/chunks/v1`,
    /// sharing the cache's pack store (`<cache>/pack/v1`) for chunk
    /// payloads.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when the layout cannot be
    /// created or the pack store cannot be opened.
    pub fn open(cache_dir: &Path) -> CasResult<Self> {
        let root = cache_dir.join("chunks").join("v1");
        std::fs::create_dir_all(&root).map_err(|e| io_write(&root, e))?;
        let pack = PackStore::open(cache_dir)?;
        Ok(ChunkStore {
            root,
            pack,
            chunker: FastCDC::default(),
        })
    }

    /// Chunks `bytes`, stores every novel chunk in the pack, and writes
    /// the chunk manifest keyed by the blob's digest. Idempotent: re-put
    /// of the same bytes re-writes the same manifest and re-appends
    /// nothing (the pack skips digests it holds).
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when a chunk or the
    /// manifest cannot be stored.
    pub fn put_blob(&mut self, bytes: &[u8]) -> CasResult<Digest> {
        let blob = Digest::of_bytes(bytes);
        let chunks = self.chunker.chunk_slices(bytes);
        let mut refs = Vec::with_capacity(chunks.len());
        let mut digests: Vec<Digest> = Vec::with_capacity(chunks.len());
        for chunk in &chunks {
            digests.push(Digest::of_bytes(chunk));
        }
        let all: Vec<(&Digest, &[u8])> = digests
            .iter()
            .zip(chunks.iter())
            .map(|(d, c)| (d, *c))
            .collect();
        self.pack.append(&all)?;
        for (digest, chunk) in digests.iter().zip(chunks.iter()) {
            refs.push(ChunkRef {
                digest: digest.to_hex(),
                len: u32::try_from(chunk.len()).unwrap_or(u32::MAX),
            });
        }
        let manifest = ChunkManifest {
            schema: CHUNK_MANIFEST_SCHEMA.to_owned(),
            blob: blob.to_hex(),
            min_chunk: u32::try_from(self.chunker.min()).unwrap_or(u32::MAX),
            avg_chunk: u32::try_from(self.chunker.avg()).unwrap_or(u32::MAX),
            max_chunk: u32::try_from(self.chunker.max()).unwrap_or(u32::MAX),
            chunks: refs,
        };
        let path = self.manifest_path(&blob);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_write(parent, e))?;
        }
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| io_write(&path, std::io::Error::other(e.to_string())))?;
        write_atomic(&path, &bytes).map_err(|e| io_write(&path, io_of_fs(e)))?;
        Ok(blob)
    }

    /// Reassembles the blob named by `digest` from its chunk manifest:
    /// every manifest chunk is read back from the pack and the
    /// concatenation is returned. `None` when no manifest exists for the
    /// digest (the HM-10 A1 miss convention).
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) when the manifest
    /// exists but is invalid or a chunk's stored length disagrees with
    /// it; [`crate::CasError::Read`] (`HBR-0104`) when a chunk cannot be
    /// read.
    pub fn reassemble(&self, blob: &Digest) -> CasResult<Option<Vec<u8>>> {
        let Some(manifest) = self.manifest(blob)? else {
            return Ok(None);
        };
        let path = self.manifest_path(blob);
        let mut out = Vec::new();
        for chunk in &manifest.chunks {
            let digest =
                decode_hex_digest(&chunk.digest).ok_or_else(|| CasError::ManifestInvalid {
                    path: path.clone(),
                    detail: "a chunk digest is not 64 hex characters".to_owned(),
                })?;
            match self.pack.get(&digest)? {
                crate::store::Get::Hit(bytes) => {
                    if bytes.len() != usize::try_from(chunk.len).unwrap_or(usize::MAX) {
                        return Err(CasError::ManifestInvalid {
                            path: path.clone(),
                            detail: format!(
                                "a chunk's stored length disagrees with the manifest: stored \
                                 {}, manifest {}",
                                bytes.len(),
                                chunk.len
                            ),
                        });
                    }
                    out.extend_from_slice(&bytes);
                }
                crate::store::Get::Miss => {
                    return Err(CasError::ManifestInvalid {
                        path: path.clone(),
                        detail: "a manifest chunk is missing from the pack".to_owned(),
                    });
                }
            }
        }
        Ok(Some(out))
    }

    /// Reads the chunk manifest stored for `blob`; `None` when absent.
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) when the manifest is
    /// not valid JSON or fails validation; [`crate::CasError::Read`]
    /// (`HBR-0104`) for other IO failures.
    pub fn manifest(&self, blob: &Digest) -> CasResult<Option<ChunkManifest>> {
        let path = self.manifest_path(blob);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_read(&path, e)),
        };
        let manifest: ChunkManifest =
            serde_json::from_slice(&bytes).map_err(|e| CasError::ManifestInvalid {
                path: path.clone(),
                detail: e.to_string(),
            })?;
        manifest.validate()?;
        Ok(Some(manifest))
    }

    /// The total stored bytes: the pack's segment files plus the chunk
    /// manifests — the honest denominator for the A3 reduction measure.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Read`] (`HBR-0104`) when a segment or manifest
    /// size cannot be read.
    pub fn stored_bytes(&self) -> CasResult<u64> {
        let mut total = self.pack.on_disk_bytes()?;
        let entries = std::fs::read_dir(&self.root).map_err(|e| io_read(&self.root, e))?;
        for bucket in entries.flatten() {
            let files = std::fs::read_dir(bucket.path()).map_err(|e| io_read(&self.root, e))?;
            for file in files.flatten() {
                let meta = std::fs::metadata(file.path()).map_err(|e| io_read(&self.root, e))?;
                total += meta.len();
            }
        }
        Ok(total)
    }

    /// The pack store backing the chunk payloads (exposed for tests, the
    /// example and the bench).
    #[must_use]
    pub fn pack(&self) -> &PackStore {
        &self.pack
    }

    /// The manifest file path for `blob`
    /// (`<root>/<2-hex>/<64-hex>.manifest.json`).
    fn manifest_path(&self, blob: &Digest) -> PathBuf {
        let hex = blob.to_hex();
        self.root
            .join(&hex[0..2])
            .join(format!("{hex}.manifest.json"))
    }
}

/// Decodes 64 lowercase hex characters into a [`Digest`].
fn decode_hex_digest(hex: &str) -> Option<Digest> {
    if hex.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let high = u8::from_str_radix(&hex[(2 * i)..=(2 * i)], 16).ok()?;
        let low = u8::from_str_radix(&hex[(2 * i + 1)..=(2 * i + 1)], 16).ok()?;
        *byte = (high << 4) | low;
    }
    Some(Digest::from_raw(bytes))
}
