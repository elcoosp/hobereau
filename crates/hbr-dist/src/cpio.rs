//! The deterministic cpio payload (HM-86 slice b): the old-style ASCII
//! (`odc`, `070707`) cpio archive Apple's flat-package payloads carry —
//! the format `pkgutil --payload-files` and `installer` read — gzip-wrapped
//! with a stored (uncompressed) deflate stream so identical trees yield
//! identical bytes: sorted entries, fixed timestamps, sequential inodes,
//! fixed ownership.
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

/// The fixed ownership, device and timestamp every payload entry carries
/// (the C.3 rule: no wall clock, no metadata-derived identity inside a
/// deterministic artifact; the installer's ownership comes from the
/// spec, not the build host).
const FIX_UID: u32 = 0;
const FIX_GID: u32 = 0;
const FIX_MTIME: u32 = 0;
const FIX_DEV: u32 = 0;
const FIX_RDEV: u32 = 0;

/// One payload entry: the archive-relative name (`./`-prefixed, the
/// convention Apple's own payloads use), the full Unix mode, the file
/// bytes (empty for a directory, the link target for a symlink).
pub(crate) struct CpioEntry {
    pub(crate) name: String,
    pub(crate) mode: u32,
    pub(crate) data: Vec<u8>,
}

/// Renders one `odc` header: the 6-byte `070707` magic, then the
/// fixed-width octal fields — `dev`, `ino`, `mode`, `uid`, `gid`,
/// `nlink`, `rdev` (6 digits each), `mtime` (11), `namesize` (6) and
/// `filesize` (11). Total 76 bytes, the shape Apple's payloads carry.
fn odc_header(ino: u32, mode: u32, nlink: u32, namesize: usize, filesize: usize) -> String {
    format!(
        "070707{FIX_DEV:06o}{ino:06o}{mode:06o}{FIX_UID:06o}{FIX_GID:06o}{nlink:06o}\
         {FIX_RDEV:06o}{FIX_MTIME:011o}{namesize:06o}{filesize:011o}"
    )
}

/// Renders the gzip-wrapped `odc` cpio of `entries` (the caller walks
/// the tree sorted and includes the `.` root — the order the writer
/// emits is the order the bytes carry). Each entry: the 76-byte ASCII
/// header, the NUL-terminated name, the data — no padding (the `odc`
/// format is character-oriented); the `TRAILER!!!` entry; the whole
/// stream padded to a 512-byte block like `cpio -o` writes it.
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
        let header = odc_header(ino, entry.mode, nlink, name.len() + 1, entry.data.len());
        cpio.extend_from_slice(header.as_bytes());
        cpio.extend_from_slice(name);
        cpio.push(0);
        cpio.extend_from_slice(&entry.data);
    }
    // The trailer entry: the zero-mode header whose name is
    // `TRAILER!!!` (namesize 11 including the NUL).
    let trailer = odc_header(0, 0, 0, "TRAILER!!!".len() + 1, 0);
    cpio.extend_from_slice(trailer.as_bytes());
    cpio.extend_from_slice(b"TRAILER!!!\0");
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

/// Parses an `odc` (`070707`) cpio stream back: every non-trailer
/// entry's name (without the NUL), mode and bytes. Entries whose name is
/// `TRAILER!!!` end the walk.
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
    let field = |at: usize, width: usize| -> DistResult<u32> {
        let text = bytes
            .get(at..at + width)
            .ok_or_else(|| bad("the cpio header ends mid-field".to_owned()))?;
        let text = std::str::from_utf8(text)
            .map_err(|_| bad("the cpio header field is not octal ASCII".to_owned()))?;
        u32::from_str_radix(text, 8)
            .map_err(|_| bad("the cpio header field is not octal".to_owned()))
    };
    let mut found = Vec::new();
    let mut at = 0usize;
    loop {
        let Some(magic) = bytes.get(at..at + 6) else {
            return Err(bad("the cpio stream ends without a trailer".to_owned()));
        };
        if magic != b"070707" {
            return Err(bad("the cpio entry magic does not match".to_owned()));
        }
        // The odc header: dev, ino, mode, uid, gid, nlink, rdev, mtime,
        // namesize, filesize — 6-byte fields at 6..48, 11-byte mtime at
        // 48..59, 6-byte namesize at 59..65, 11-byte filesize at 65..76.
        let mode = field(at + 18, 6)?;
        let namesize = field(at + 59, 6)? as usize;
        let filesize = field(at + 65, 11)? as usize;
        let name_at = at + 76;
        let name = bytes
            .get(name_at..name_at + namesize.saturating_sub(1))
            .ok_or_else(|| bad("the cpio entry name ends early".to_owned()))?;
        let name = String::from_utf8(name.to_vec())
            .map_err(|_| bad("the cpio entry name is not UTF-8".to_owned()))?;
        let data_at = name_at + namesize;
        let next = data_at + filesize;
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

#[cfg(test)]
mod tests {
    use super::{CpioEntry, gzip_stored_inflate, parse_cpio, render_cpio_gzip};
    use crate::error::DistError;

    fn fixture_entries() -> [CpioEntry; 4] {
        [
            CpioEntry {
                name: ".".to_owned(),
                mode: 0o40_755,
                data: Vec::new(),
            },
            CpioEntry {
                name: "./bin".to_owned(),
                mode: 0o40_750,
                data: Vec::new(),
            },
            CpioEntry {
                name: "./bin/run".to_owned(),
                mode: 0o100_755,
                data: b"#!/bin/sh\n".to_vec(),
            },
            CpioEntry {
                name: "./link".to_owned(),
                mode: 0o120_777,
                data: b"bin/run".to_vec(),
            },
        ]
    }

    #[test]
    fn odc_round_trip_preserves_names_modes_and_bytes() {
        let entries = fixture_entries();
        let gz = render_cpio_gzip(&entries);
        assert_eq!(gz[..3], [0x1f, 0x8b, 0x08], "the gzip magic");
        let raw = gzip_stored_inflate(&gz).expect("the gzip inflates");
        assert_eq!(&raw[..6], b"070707", "the payload is the odc cpio shape");
        let parsed = parse_cpio(&raw).expect("the cpio parses");
        assert_eq!(parsed.len(), entries.len(), "every entry round-trips");
        for (parsed, expected) in parsed.iter().zip(&entries) {
            assert_eq!(parsed.0, expected.name, "the name");
            assert_eq!(parsed.1, expected.mode, "the mode");
            assert_eq!(parsed.2, expected.data, "the data");
        }
    }

    #[test]
    fn parse_cpio_refuses_a_non_odc_magic() {
        let refused = parse_cpio(b"07070100000000").expect_err("the newc magic is refused");
        assert!(
            matches!(refused, DistError::PkgContainerUnreadable { .. }),
            "the refusal is the typed container diagnostic: {refused}"
        );
    }
}
