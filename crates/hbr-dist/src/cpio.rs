//! The deterministic cpio payload (HM-86 slice b): the `newc`-format
//! cpio archive the flat .pkg's `Payload` member carries, gzip-wrapped
//! with a stored (uncompressed) deflate stream so identical trees yield
//! identical bytes — sorted entries, fixed timestamps, sequential
//! inodes, fixed ownership.
//!
//! Plan pin, quoted verbatim from `milestones/HM-86.md`:
//!
//! > **A2** "A flat .pkg built in Rust is accepted by pkgutil
//! > --check-signature and installer (T3)."
//!
//! The T3 acceptance rides the macOS lane; the T2 pins (the pin suite)
//! prove the bytes deterministic and the parse-back exact, which is
//! everything the T3 tools read. Tradeoff (PR body): the stored deflate
//! keeps the archive valid gzip without a compression dependency — the
//! same fixed-settings choice the zip engine made.

use crate::error::{DistError, DistResult};
use crate::zip::crc32;

/// The fixed ownership and timestamps every payload entry carries (the
/// C.3 rule: no wall clock, no metadata-derived identity inside a
/// deterministic artifact; the installer's ownership comes from the
/// spec, not the build host).
const FIX_UID: u32 = 0;
const FIX_GID: u32 = 0;
const FIX_MTIME: u32 = 0;

/// One payload entry: the archive-relative name (`./`-prefixed, the
/// convention Apple's own payloads use), the full Unix mode, the file
/// bytes (empty for a directory, the link target for a symlink).
pub(crate) struct CpioEntry {
    pub(crate) name: String,
    pub(crate) mode: u32,
    pub(crate) data: Vec<u8>,
}

/// Renders the gzip-wrapped newc cpio of `entries` (the caller walks
/// the tree sorted and includes the `.` root — the order the writer
/// emits is the order the bytes carry). The stream: the 110-byte ASCII
/// `newc` header per entry (`070701`, thirteen 8-digit lowercase hex
/// fields), the name (`namesize` includes the NUL), the data, every
/// field aligned to 4; the `TRAILER!!!` entry; the whole stream padded
/// to a 512-byte block like `cpio -o` writes it.
pub(crate) fn render_cpio_gzip(entries: &[CpioEntry]) -> Vec<u8> {
    let mut cpio = Vec::new();
    let mut ino = 0u32;
    for entry in entries {
        ino += 1;
        // A directory's link count is 2 + its immediate subdirectory
        // count (the POSIX value); files and links carry 1.
        let nlink = if entry.mode & 0o170_000 == 0o040_000 {
            let subdirs = entries
                .iter()
                .filter(|other| {
                    other.name.len() > entry.name.len()
                        && other.name.starts_with(&entry.name)
                        && other.name.as_bytes()[entry.name.len()] == b'/'
                        && !other.name[entry.name.len() + 1..].contains('/')
                })
                .count();
            u32::try_from(2 + subdirs).unwrap_or(u32::MAX)
        } else {
            1
        };
        let name = entry.name.as_bytes();
        let header = format!(
            "070701{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}",
            ino,
            entry.mode,
            FIX_UID,
            FIX_GID,
            nlink,
            FIX_MTIME,
            entry.data.len(),
            0, // devmajor
            0, // devminor
            0, // rdevmajor
            0, // rdevminor
            name.len() + 1,
            0, // check
        );
        cpio.extend_from_slice(header.as_bytes());
        cpio.extend_from_slice(name);
        cpio.push(0);
        while cpio.len() % 4 != 0 {
            cpio.push(0);
        }
        cpio.extend_from_slice(&entry.data);
        while cpio.len() % 4 != 0 {
            cpio.push(0);
        }
    }
    // The trailer entry: eleven zero fields, then the `TRAILER!!!`
    // name's own length (11) and check, then the NUL-terminated name —
    // the shape real `cpio -o` writes.
    cpio.extend_from_slice(b"070701");
    for _ in 0..11 {
        cpio.extend_from_slice(b"00000000");
    }
    cpio.extend_from_slice(b"0000000b"); // namesize
    cpio.extend_from_slice(b"00000000"); // check
    cpio.extend_from_slice(b"TRAILER!!!\0");
    while cpio.len() % 4 != 0 {
        cpio.push(0);
    }
    // The classic `cpio -o` block padding: the stream ends on a
    // 512-byte boundary.
    while cpio.len() % 512 != 0 {
        cpio.push(0);
    }
    gzip_stored(&cpio)
}

/// Wraps `bytes` in a gzip container whose deflate stream is stored
/// blocks only (byte-identical, dependency-free): the 10-byte header
/// (mtime 0, XFL 0, OS 255 "unknown"), the stored blocks (≤65535 bytes
/// each), the CRC-32 and the size.
pub(crate) fn gzip_stored(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 64);
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    let mut chunks = bytes.chunks(65_535).peekable();
    if bytes.is_empty() {
        // One final empty stored block (the empty stream still needs
        // its BFINAL block).
        out.extend_from_slice(&[0x01, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        let len = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32(bytes).to_le_bytes());
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_le_bytes());
    out
}

/// Inflates a gzip container the writer produces (stored deflate
/// blocks only — the reader refuses anything else typed): the header
/// is checked (magic, deflate, no flags), the blocks walked, the CRC
/// and the size verified.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the container does not
/// parse or fails its checksums.
pub(crate) fn gzip_stored_inflate(bytes: &[u8]) -> DistResult<Vec<u8>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    if bytes.len() < 18 {
        return Err(bad("the gzip container is too short".to_owned()));
    }
    if bytes[0..3] != [0x1f, 0x8b, 0x08] {
        return Err(bad("the gzip magic does not match".to_owned()));
    }
    if bytes[3] != 0 {
        return Err(bad(
            "the gzip header carries flags the stored reader does not read".to_owned(),
        ));
    }
    let mut out = Vec::new();
    let mut at = 10usize;
    loop {
        let Some(header) = bytes.get(at..at + 5) else {
            return Err(bad("the deflate stream ends mid-block".to_owned()));
        };
        let bfinal = header[0] & 0x01 != 0;
        if header[0] & 0x06 != 0 {
            return Err(bad("the deflate block is not stored".to_owned()));
        }
        let len = u16::from_le_bytes([header[1], header[2]]) as usize;
        let nlen = u16::from_le_bytes([header[3], header[4]]);
        if u16::from_le_bytes([header[1], header[2]]) != !nlen {
            return Err(bad(
                "the stored block length disagrees with its complement".to_owned()
            ));
        }
        let Some(chunk) = bytes.get(at + 5..at + 5 + len) else {
            return Err(bad("the stored block payload ends early".to_owned()));
        };
        out.extend_from_slice(chunk);
        at += 5 + len;
        if bfinal {
            break;
        }
    }
    let Some(trailer) = bytes.get(at..at + 8) else {
        return Err(bad("the gzip trailer is missing".to_owned()));
    };
    let crc = u32::from_le_bytes(trailer[0..4].try_into().expect("crc slice"));
    let size = u32::from_le_bytes(trailer[4..8].try_into().expect("size slice"));
    if crc32(&out) != crc {
        return Err(bad("the gzip payload fails its CRC".to_owned()));
    }
    if out.len() as u64 != u64::from(size) {
        return Err(bad(
            "the gzip payload size disagrees with the trailer".to_owned()
        ));
    }
    Ok(out)
}

/// Parses a `newc` cpio stream back: every non-trailer entry's name
/// (without the NUL) and bytes. The `070701`/`070702` magics are the
/// newc ones; entries whose name is `TRAILER!!!` end the walk.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the stream does not
/// parse.
///
/// # Panics
///
/// None: every field read is bounds-checked with `get`, so the
/// fixed-width slices are infallible by construction.
pub(crate) fn parse_cpio(bytes: &[u8]) -> DistResult<Vec<(String, u32, Vec<u8>)>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let field = |at: usize| -> DistResult<u32> {
        let text = bytes
            .get(at..at + 8)
            .ok_or_else(|| bad("the cpio header ends mid-field".to_owned()))?;
        let text = std::str::from_utf8(text)
            .map_err(|_| bad("the cpio header field is not hex ASCII".to_owned()))?;
        u32::from_str_radix(text, 16)
            .map_err(|_| bad("the cpio header field is not hex".to_owned()))
    };
    let mut found = Vec::new();
    let mut at = 0usize;
    loop {
        let Some(magic) = bytes.get(at..at + 6) else {
            return Err(bad("the cpio stream ends without a trailer".to_owned()));
        };
        if magic != b"070701" && magic != b"070702" {
            return Err(bad("the cpio entry magic does not match".to_owned()));
        }
        let mode = field(at + 14)?;
        let filesize = field(at + 54)? as usize;
        let namesize = field(at + 94)? as usize;
        let name_at = at + 110;
        let name = bytes
            .get(name_at..name_at + namesize.saturating_sub(1))
            .ok_or_else(|| bad("the cpio entry name ends early".to_owned()))?;
        let name = String::from_utf8(name.to_vec())
            .map_err(|_| bad("the cpio entry name is not UTF-8".to_owned()))?;
        // Header + name, then the data, both aligned to 4.
        let data_at = (name_at + namesize + 3) & !3;
        let next = (data_at + filesize + 3) & !3;
        if name == "TRAILER!!!" {
            break;
        }
        let data = bytes
            .get(data_at..data_at + filesize)
            .ok_or_else(|| bad("the cpio entry data ends early".to_owned()))?
            .to_vec();
        found.push((name, mode, data));
        at = next;
    }
    Ok(found)
}
