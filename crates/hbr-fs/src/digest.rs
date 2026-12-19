//! The [`Digest`] content-identity newtype and the [`HashPolicy`] that
//! governs file hashing (docs/ARCHITECTURE.md A.6: "`Digest` is a 32-byte
//! BLAKE3 newtype"; HM-04 scope: 256 KiB buffered reads, rayon for large
//! files above a threshold, no mmap by default).

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{FsError, FsResult, io_hash, io_stat};

/// A 32-byte BLAKE3 content digest. `Digest` is the only content identity
/// that crosses crate boundaries: it renders as 64 lowercase hex characters,
/// orders lexicographically, and serializes as its hex string so keys and
/// goldens stay text-stable.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest([u8; 32]);

impl Digest {
    /// The BLAKE3 digest of raw bytes.
    #[must_use]
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Digest(blake3::hash(bytes).into())
    }

    /// The BLAKE3 digest of a file's content, hashed under the default
    /// [`HashPolicy`].
    ///
    /// # Errors
    ///
    /// [`FsError::Stat`] (`HBR-0004`) when metadata is unavailable;
    /// [`FsError::Hash`] (`HBR-0005`) when the file cannot be read.
    pub fn of_file(path: &Path) -> FsResult<Self> {
        Self::of_file_with(path, &HashPolicy::default())
    }

    /// The BLAKE3 digest of a file's content under an explicit policy.
    ///
    /// # Errors
    ///
    /// [`FsError::Stat`] (`HBR-0004`) when metadata is unavailable;
    /// [`FsError::Hash`] (`HBR-0005`) when the file cannot be read.
    pub fn of_file_with(path: &Path, policy: &HashPolicy) -> FsResult<Self> {
        hash_file(path, policy)
    }

    /// The domain-separated keyed digest of raw bytes (BLAKE3 keyed
    /// derivation): two contexts never produce the same digest for the same
    /// input, and neither matches the undomained [`Digest::of_bytes`].
    #[must_use]
    pub fn domain(context: &str, bytes: &[u8]) -> Self {
        Digest(blake3::derive_key(context, bytes))
    }

    /// Starts a streaming digest (feed chunks, then [`StreamingDigest::finalize`]).
    #[must_use]
    pub fn streaming() -> StreamingDigest {
        StreamingDigest::new()
    }

    /// The raw 32 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Wraps raw digest bytes (the persistence decoder's constructor).
    #[must_use]
    pub const fn from_raw(bytes: [u8; 32]) -> Self {
        Digest(bytes)
    }

    /// The 64 lowercase hex characters.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex_lower(&self.0)
    }
}

/// Turns 32 bytes into 64 lowercase hex characters.
fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize]);
        out.push(HEX[(byte & 0x0F) as usize]);
    }
    out
}

const HEX: [char; 16] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
];

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest({})", self.to_hex())
    }
}

impl FromStr for Digest {
    type Err = FsError;

    /// Parses 64 lowercase hex characters.
    ///
    /// # Errors
    ///
    /// [`FsError::InvalidDigest`] (`HBR-0009`) for anything else.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bytes = decode_hex(text).ok_or_else(|| FsError::InvalidDigest {
            input: text.to_owned(),
        })?;
        Ok(Digest(bytes))
    }
}

fn decode_hex(text: &str) -> Option<[u8; 32]> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, pair) in chars.chunks(2).enumerate() {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        out[index] = (high << 4) | low;
    }
    Some(out)
}

fn hex_value(c: char) -> Option<u8> {
    match c {
        '0'..='9' => Some(c as u8 - b'0'),
        'a'..='f' => Some(c as u8 - b'a' + 10),
        _ => None,
    }
}

impl Serialize for Digest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Digest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Digest::from_str(&text).map_err(serde::de::Error::custom)
    }
}

/// A streaming digest builder: feed it chunks, finalize into a [`Digest`].
#[derive(Debug)]
pub struct StreamingDigest {
    hasher: blake3::Hasher,
}

impl StreamingDigest {
    /// Starts a fresh BLAKE3 stream.
    #[must_use]
    pub fn new() -> Self {
        StreamingDigest {
            hasher: blake3::Hasher::new(),
        }
    }

    /// Feeds one more chunk.
    pub fn update(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
    }

    /// Seals the stream into a [`Digest`].
    #[must_use]
    pub fn finalize(self) -> Digest {
        Digest(self.hasher.finalize().into())
    }
}

impl Default for StreamingDigest {
    fn default() -> Self {
        Self::new()
    }
}

/// Governs file hashing: buffered read size, the large-file threshold above
/// which hashing switches to rayon-fed chunks, and the stat cache's racy
/// window (HM-04 scope; no mmap by default — SIGBUS on concurrent
/// truncation).
#[derive(Clone, Copy, Debug)]
pub struct HashPolicy {
    /// Buffered read chunk size for ordinary files (256 KiB).
    pub buffer_bytes: usize,
    /// Files at or above this size hash through rayon-fed large chunks (8 MiB).
    pub large_file_threshold: u64,
    /// Chunk size for large-file hashing (16 MiB).
    pub large_chunk_bytes: usize,
    /// Entries recorded within this duration of a file's mtime are re-hashed
    /// until settled (1 s: the conservative cross-filesystem granularity).
    pub racy_window: Duration,
}

impl Default for HashPolicy {
    fn default() -> Self {
        HashPolicy {
            buffer_bytes: 256 * 1024,
            large_file_threshold: 8 * 1024 * 1024,
            large_chunk_bytes: 16 * 1024 * 1024,
            racy_window: Duration::from_secs(1),
        }
    }
}

impl HashPolicy {
    /// Moves the racy window (`Duration::ZERO` closes it: every recorded
    /// entry is immediately settled — the deterministic hot-path setting for
    /// tests and benches).
    #[must_use]
    pub const fn with_racy_window(mut self, window: Duration) -> Self {
        self.racy_window = window;
        self
    }

    /// Moves the large-file threshold (bytes).
    #[must_use]
    pub const fn with_large_file_threshold(mut self, threshold: u64) -> Self {
        self.large_file_threshold = threshold;
        self
    }

    /// Moves the large-file chunk size (bytes).
    #[must_use]
    pub const fn with_large_chunk_bytes(mut self, chunk: usize) -> Self {
        self.large_chunk_bytes = chunk;
        self
    }
}

/// Hashes one file under `policy`: metadata first (the stat cache needs the
/// same tuple), buffered reads, rayon-fed large chunks for big files.
///
/// # Errors
///
/// [`FsError::Stat`] (`HBR-0004`) when metadata is unavailable;
/// [`FsError::Hash`] (`HBR-0005`) when the file cannot be read.
pub(crate) fn hash_file(path: &Path, policy: &HashPolicy) -> FsResult<Digest> {
    let meta = std::fs::metadata(path).map_err(|e| io_stat(path, e))?;
    let mut file = File::open(path).map_err(|e| io_hash(path, e))?;
    let mut hasher = blake3::Hasher::new();

    if meta.len() >= policy.large_file_threshold {
        let mut chunk = vec![0u8; policy.large_chunk_bytes];
        loop {
            let read = file.read(&mut chunk).map_err(|e| io_hash(path, e))?;
            if read == 0 {
                break;
            }
            hasher.update_rayon(&chunk[..read]);
        }
    } else {
        let mut buf = vec![0u8; policy.buffer_bytes];
        loop {
            let read = file.read(&mut buf).map_err(|e| io_hash(path, e))?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
    }
    Ok(Digest(hasher.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector_matches_blake3() {
        // BLAKE3 of the empty input.
        assert_eq!(
            Digest::of_bytes(b"").to_hex(),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
    }
}
