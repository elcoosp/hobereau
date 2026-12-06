//! Deterministic tiny Mach-O fixture builders (§12 HM-08): a 64-bit arm64
//! `MH_OBJECT` with one `__TEXT,__text` section and a thin `ar` archive.
//! Output bytes never embed wall-clock, hostname or path data, so two runs
//! of any builder are byte-identical (A1).

use crate::error::{FixturesError, FixturesResult};

/// The 64-bit little-endian Mach-O magic (`MH_MAGIC_64`).
const MAGIC64: u32 = 0xFEED_FACF;
/// `cputype` for `arm64`, the phase-1 target (§1: macOS arm64 only).
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
/// `filetype` for an object file (`MH_OBJECT`).
const FILETYPE_OBJECT: u32 = 1;
/// `cmd` for `LC_SEGMENT_64`.
const LC_SEGMENT_64: u32 = 0x19;
/// `maxprot`/`initprot` for a read-execute `__TEXT` segment (`r-x`).
const PROT_R_X: u32 = 5;

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Pads a short name with NUL bytes into a fixed 16-byte field.
fn push_fixed_name(out: &mut Vec<u8>, name: &str) {
    out.extend_from_slice(name.as_bytes());
    out.resize(out.len() + 16usize.saturating_sub(name.len()), 0);
}

/// Builds a tiny deterministic 64-bit arm64 Mach-O object whose
/// `__TEXT,__text` section carries `text` as its payload. The section is
/// real-shaped (one `LC_SEGMENT_64`), so later milestones can parse it with
/// a Mach-O reader; only fixture-sized payloads fit the 32-bit offsets.
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when the payload exceeds the 32-bit
/// file-offset space of the fixture layout.
pub fn macho_object(text: &[u8]) -> FixturesResult<Vec<u8>> {
    const HEADER_SIZE: u32 = 32;
    // LC_SEGMENT_64 (72 bytes) plus one section_64 (80 bytes).
    const SEGMENT_SIZE: u32 = 72 + 80;
    let section_offset = HEADER_SIZE + SEGMENT_SIZE;
    let payload_len = u32::try_from(text.len()).map_err(|_| FixturesError::InvalidInput {
        detail: format!(
            "fixture payload of {} bytes exceeds the 32-bit offset space",
            text.len()
        ),
    })?;

    let mut out = Vec::with_capacity(section_offset as usize + text.len());
    // mach_header_64
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_OBJECT);
    push_u32(&mut out, 1); // ncmds
    push_u32(&mut out, SEGMENT_SIZE); // sizeofcmds
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    // LC_SEGMENT_64 __TEXT
    push_u32(&mut out, LC_SEGMENT_64);
    push_u32(&mut out, SEGMENT_SIZE); // cmdsize
    push_fixed_name(&mut out, "__TEXT");
    push_u64(&mut out, 0); // vmaddr
    push_u64(&mut out, u64::from(payload_len)); // vmsize
    push_u64(&mut out, 0); // fileoff
    push_u64(&mut out, u64::from(payload_len)); // filesize
    push_u32(&mut out, PROT_R_X); // maxprot
    push_u32(&mut out, PROT_R_X); // initprot
    push_u32(&mut out, 1); // nsects
    push_u32(&mut out, 0); // flags
    // section_64 __TEXT,__text
    push_fixed_name(&mut out, "__text");
    push_fixed_name(&mut out, "__TEXT");
    push_u64(&mut out, 0); // addr
    push_u64(&mut out, u64::from(payload_len)); // size
    push_u32(&mut out, section_offset); // offset
    push_u32(&mut out, 4); // align: 2^4 = 16
    push_u32(&mut out, 0); // reloff
    push_u32(&mut out, 0); // nreloc
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved1
    push_u32(&mut out, 0); // reserved2
    push_u32(&mut out, 0); // reserved3
    out.extend_from_slice(text);
    Ok(out)
}

/// Builds a deterministic thin `ar` archive from `(name, bytes)` members.
/// Member headers fix mtime to the epoch (`0`), uid/gid to `0` and mode to
/// `644`, so the output is timestamp-free and byte-identical across runs.
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when a member name is empty, longer than
/// 15 bytes, or contains a `/` (the fixtures use classic short names only;
/// no extended-name table).
pub fn thin_archive(members: &[(String, Vec<u8>)]) -> FixturesResult<Vec<u8>> {
    for (name, _) in members {
        if name.is_empty() {
            return Err(FixturesError::InvalidInput {
                detail: "archive member name must not be empty".to_owned(),
            });
        }
        if name.len() > 15 {
            return Err(FixturesError::InvalidInput {
                detail: format!("archive member name {name:?} exceeds 15 bytes"),
            });
        }
        if name.contains('/') {
            return Err(FixturesError::InvalidInput {
                detail: format!("archive member name {name:?} must not contain '/'"),
            });
        }
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"!<arch>\n");
    for (name, bytes) in members {
        let size = bytes.len().to_string();
        out.extend_from_slice(name.as_bytes());
        out.resize(out.len() + 16 - name.len(), b' ');
        out.extend_from_slice(b"0           "); // mtime: epoch, never a wall clock
        out.extend_from_slice(b"0     "); // uid (6-byte field)
        out.extend_from_slice(b"0     "); // gid (6-byte field)
        out.extend_from_slice(b"644     "); // mode
        out.extend_from_slice(size.as_bytes());
        out.resize(out.len() + 10 - size.len(), b' ');
        out.extend_from_slice(b"`\n");
        out.extend_from_slice(bytes);
        if bytes.len() % 2 == 1 {
            out.push(b'\n'); // ar pads members to even length
        }
    }
    Ok(out)
}
