//! The fat (universal-binary) container writer and reader with the lipo
//! semantics (HM-28 scope: "Fat container writer/reader (`FAT_MAGIC`,
//! `FAT_MAGIC_64`), per-cputype alignment, deterministic slice order, lipo
//! -create/-thin/-info semantics").
//!
//! In-house by design: the approved dependency list has no universal-binary
//! writer, and the format is small and pinned by Apple's documentation —
//! a big-endian `FAT_MAGIC` (`0xCAFEBABE`) or `FAT_MAGIC_64`
//! (`0xCAFEBABF`) header carrying the slice count, then one `fat_arch`
//! (20 bytes) or `fat_arch_64` (32 bytes) entry per slice: cputype,
//! cpusubtype, offset, size, alignment exponent (plus a reserved field in
//! the 64-bit form, tolerated as zero-tolerant data by the reader).
//!
//! Determinism: slices are sorted ascending by `(cputype, cpusubtype)`,
//! and each slice's offset is rounded up to `2 ^ align_exp(cputype)` —
//! the cputype's page size (arm64 slices live on 16 KiB boundaries,
//! `x86_64`/`i386`/`armv7` on 4 KiB ones; HM-28 A4: "Slice alignment
//! follows the cputype"). The same slice set always renders byte-identical
//! bytes.
//!
//! Every broken shape is a typed refusal (`HBR-0717` for container
//! structure, `HBR-0718` for an unsupported cputype) naming the byte
//! position — the strict-reader culture the `-dependency_info` decoder
//! set in HM-27.

use crate::error::{LinkError, LinkResult};

/// `FAT_MAGIC`, big-endian on the wire (32-bit `fat_arch` entries).
const FAT_MAGIC: u32 = 0xCAFE_BABE;
/// `FAT_MAGIC_64`, big-endian on the wire (64-bit `fat_arch_64` entries).
const FAT_MAGIC_64: u32 = 0xCAFE_BABF;
/// `MH_MAGIC_64`, little-endian on the wire (64-bit Mach-O).
const MH_MAGIC_64: u32 = 0xFEED_FACF;
/// `MH_MAGIC`, little-endian on the wire (32-bit Mach-O).
const MH_MAGIC: u32 = 0xCEFA_EDFE;
/// `CPU_TYPE_ARM64`.
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
/// `CPU_TYPE_X86_64`.
const CPU_TYPE_X86_64: u32 = 0x0100_0007;
/// `CPU_TYPE_X86`.
const CPU_TYPE_X86: u32 = 0x0000_0007;
/// `CPU_TYPE_ARM`.
const CPU_TYPE_ARM: u32 = 0x0000_000C;

/// The supported cputype table (HM-28): the raw Apple constants the
/// writers and readers accept, each carrying its page-size alignment
/// exponent and the `lipo -info` name. Unknown raw values are refused
/// with `HBR-0718` — never silently skipped (P2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CpuType {
    /// `arm64` (Apple silicon; 16 KiB pages).
    Arm64,
    /// `x86_64` (Intel; 4 KiB pages).
    X86_64,
    /// `i386` (4 KiB pages).
    X86,
    /// `armv7` (4 KiB pages).
    Armv7,
}

impl CpuType {
    /// Maps a raw `cputype` header value onto the table; `None` for the
    /// values outside it (refused with `HBR-0718`).
    #[must_use]
    pub fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            CPU_TYPE_ARM64 => Some(CpuType::Arm64),
            CPU_TYPE_X86_64 => Some(CpuType::X86_64),
            CPU_TYPE_X86 => Some(CpuType::X86),
            CPU_TYPE_ARM => Some(CpuType::Armv7),
            _ => None,
        }
    }

    /// The raw `cputype` header value.
    #[must_use]
    pub const fn raw(self) -> u32 {
        match self {
            CpuType::Arm64 => CPU_TYPE_ARM64,
            CpuType::X86_64 => CPU_TYPE_X86_64,
            CpuType::X86 => CPU_TYPE_X86,
            CpuType::Armv7 => CPU_TYPE_ARM,
        }
    }

    /// The page-size alignment exponent of this cputype (`2 ^ align`):
    /// arm64 slices live on 16 KiB boundaries, the rest on 4 KiB ones
    /// (HM-28 A4: "Slice alignment follows the cputype").
    #[must_use]
    pub const fn align_exp(self) -> u32 {
        match self {
            CpuType::Arm64 => 14,
            CpuType::X86_64 | CpuType::X86 | CpuType::Armv7 => 12,
        }
    }

    /// The `lipo -info` architecture name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            CpuType::Arm64 => "arm64",
            CpuType::X86_64 => "x86_64",
            CpuType::X86 => "i386",
            CpuType::Armv7 => "armv7",
        }
    }
}

impl std::fmt::Display for CpuType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// One thin Mach-O slice entering a fat container: the bytes plus the
/// (cputype, cpusubtype) identity read off the Mach-O header — slices
/// cannot lie about their architecture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FatSlice {
    /// The slice's cputype (derived from the Mach-O header).
    pub cputype: CpuType,
    /// The slice's cpusubtype (derived from the Mach-O header).
    pub cpusubtype: u32,
    /// The thin Mach-O bytes.
    pub bytes: Vec<u8>,
}

impl FatSlice {
    /// Derives the slice from real Mach-O bytes: reads the magic, cputype
    /// and cpusubtype off the header (the documented `mach_header`
    /// layout: magic at byte 0, cputype at byte 4, cpusubtype at byte 8).
    ///
    /// # Errors
    ///
    /// [`LinkError::FatContainerInvalid`] (`HBR-0717`) when the bytes do
    /// not open with a supported little-endian Mach-O magic,
    /// [`LinkError::CpuTypeUnsupported`] (`HBR-0718`) when the header
    /// cputype is outside the supported table.
    pub fn from_object(bytes: Vec<u8>) -> LinkResult<Self> {
        let header = read_macho_header(&bytes)?;
        let cputype =
            CpuType::from_raw(header.cputype).ok_or_else(|| LinkError::CpuTypeUnsupported {
                detail: format!(
                    "the slice header carries cputype {:#x} (byte 4)",
                    header.cputype
                ),
            })?;
        Ok(FatSlice {
            cputype,
            cpusubtype: header.cpusubtype,
            bytes,
        })
    }
}

/// The Mach-O header fields a slice derivation reads.
struct MachoHeader {
    cputype: u32,
    cpusubtype: u32,
}

/// Reads the cputype and cpusubtype off a little-endian Mach-O header
/// (`MH_MAGIC_64` or `MH_MAGIC` at byte 0; cputype at byte 4).
fn read_macho_header(bytes: &[u8]) -> LinkResult<MachoHeader> {
    if bytes.len() < 12 {
        return Err(LinkError::FatContainerInvalid {
            detail: format!(
                "the slice is shorter than a Mach-O header (byte 0, {} bytes)",
                bytes.len()
            ),
        });
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != MH_MAGIC_64 && magic != MH_MAGIC {
        return Err(LinkError::FatContainerInvalid {
            detail: format!("the slice does not open with a Mach-O magic (byte 0): {magic:#x}"),
        });
    }
    Ok(MachoHeader {
        cputype: u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        cpusubtype: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
    })
}

/// One slice read back from a fat container: the header identity, the
/// layout fields and the slice bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FatEntry {
    /// The slice's cputype.
    pub cputype: CpuType,
    /// The slice's cpusubtype.
    pub cpusubtype: u32,
    /// The byte offset of the slice inside the container.
    pub offset: u64,
    /// The slice's byte size.
    pub size: u64,
    /// The recorded alignment exponent.
    pub align: u32,
    /// The slice bytes.
    pub bytes: Vec<u8>,
}

fn be_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn be_u64(bytes: &[u8], at: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[at..at + 8]);
    u64::from_be_bytes(raw)
}

fn align_up_u64(offset: u64, alignment: u64) -> u64 {
    offset.div_ceil(alignment) * alignment
}

/// Builds the deterministic fat container from the slices (the
/// `lipo -create` semantics): slices sorted ascending by
/// `(cputype, cpusubtype)`, each offset aligned to the cputype's page
/// size, `FAT_MAGIC` headers and entries when everything fits 32 bits and
/// `FAT_MAGIC_64` when a slice's offset or size does not.
///
/// # Errors
///
/// [`LinkError::FatContainerInvalid`] (`HBR-0717`) for an empty slice
/// set, a duplicate (cputype, cpusubtype) pair or a slice whose Mach-O
/// header contradicts its declared cputype.
///
/// # Panics
///
/// Never for the slice counts and byte sizes the request shapes produce:
/// the `usize` conversions are guarded with `expect` on values that cannot
/// exceed the platform range (member counts and slice sizes well below
/// `u32::MAX`).
pub fn lipo_create(slices: &[FatSlice]) -> LinkResult<Vec<u8>> {
    if slices.is_empty() {
        return Err(LinkError::FatContainerInvalid {
            detail: "a fat container carries at least one slice".to_owned(),
        });
    }
    // Slices cannot lie: every slice's Mach-O header must still agree
    // with its declared identity.
    for slice in slices {
        let header = read_macho_header(&slice.bytes)?;
        if header.cputype != slice.cputype.raw() {
            return Err(LinkError::FatContainerInvalid {
                detail: format!(
                    "the slice declares {} but its Mach-O header carries cputype {:#x} (byte 4)",
                    slice.cputype, header.cputype
                ),
            });
        }
    }
    // Deterministic slice order: ascending (cputype, cpusubtype).
    let mut sorted: Vec<&FatSlice> = slices.iter().collect();
    sorted.sort_by_key(|slice| (slice.cputype.raw(), slice.cpusubtype));
    let mut seen = std::collections::BTreeSet::new();
    for slice in &sorted {
        if !seen.insert((slice.cputype.raw(), slice.cpusubtype)) {
            return Err(LinkError::FatContainerInvalid {
                detail: format!(
                    "the slice set carries a duplicate (cputype, cpusubtype) pair: ({}, {:#x})",
                    slice.cputype, slice.cpusubtype
                ),
            });
        }
    }

    // The layout: header (8 bytes) + one entry per slice, then the slices
    // on their per-cputype boundaries.
    let count = sorted.len();
    let compute_layout = |entry_size: u64| -> Vec<(u64, u64)> {
        let mut cursor = 8 + u64::try_from(count).expect("fits") * entry_size;
        sorted
            .iter()
            .map(|slice| {
                let alignment = 1u64 << slice.cputype.align_exp();
                let offset = align_up_u64(cursor, alignment);
                cursor = offset + slice.bytes.len() as u64;
                (offset, slice.bytes.len() as u64)
            })
            .collect()
    };
    // 32-bit entries unless a slice's offset or size exceeds the 32-bit
    // entry fields — then the 64-bit container form rides instead.
    let layout32 = compute_layout(20);
    let needs64 = layout32
        .iter()
        .any(|(offset, size)| *offset > u64::from(u32::MAX) || *size > u64::from(u32::MAX));
    let layout = if needs64 {
        compute_layout(32)
    } else {
        layout32
    };

    let total = layout.last().map_or(0, |(offset, size)| offset + size);
    let mut out = vec![0u8; usize::try_from(total).expect("fits")];
    let magic = if needs64 { FAT_MAGIC_64 } else { FAT_MAGIC };
    out[0..4].copy_from_slice(&magic.to_be_bytes());
    out[4..8].copy_from_slice(&u32::try_from(count).expect("fits").to_be_bytes());
    for (index, slice) in sorted.iter().enumerate() {
        let (offset, size) = layout[index];
        let entry = 8 + index * if needs64 { 32 } else { 20 };
        out[entry..entry + 4].copy_from_slice(&slice.cputype.raw().to_be_bytes());
        out[entry + 4..entry + 8].copy_from_slice(&slice.cpusubtype.to_be_bytes());
        if needs64 {
            out[entry + 8..entry + 16].copy_from_slice(&offset.to_be_bytes());
            out[entry + 16..entry + 24].copy_from_slice(&size.to_be_bytes());
            out[entry + 24..entry + 28].copy_from_slice(&slice.cputype.align_exp().to_be_bytes());
            // fat_arch_64's reserved field stays zero.
        } else {
            out[entry + 8..entry + 12]
                .copy_from_slice(&u32::try_from(offset).expect("fits").to_be_bytes());
            out[entry + 12..entry + 16]
                .copy_from_slice(&u32::try_from(size).expect("fits").to_be_bytes());
            out[entry + 16..entry + 20].copy_from_slice(&slice.cputype.align_exp().to_be_bytes());
        }
        let start = usize::try_from(offset).expect("fits");
        out[start..start + slice.bytes.len()].copy_from_slice(&slice.bytes);
    }
    Ok(out)
}

/// Reads a fat container back (the strict reader): validates the magic,
/// the slice count, every entry and every slice's bounds, naming the byte
/// position of every broken shape (`HBR-0717`), and refuses unknown
/// cputypes (`HBR-0718`). Entries ride in file order.
///
/// # Errors
///
/// The maximum slice count one fat container may declare (HM-118 A2): a
/// larger count refuses with the typed
/// [`LinkError::FatContainerInvalid`] before any allocation.
const MAX_FAT_SLICES: u32 = 4096;

/// Parses the slice table of one fat container (HM-28). Bounds every
/// field: the slice count, every entry and every slice's bounds, naming
/// the byte position of every broken shape (`HBR-0717`), and refuses
/// unknown cputypes (`HBR-0718`). Entries ride in file order.
///
/// # Errors
///
/// [`LinkError::FatContainerInvalid`] (`HBR-0717`) or
/// [`LinkError::CpuTypeUnsupported`] (`HBR-0718`).
pub fn read_fat(bytes: &[u8]) -> LinkResult<Vec<FatEntry>> {
    if bytes.len() < 8 {
        return Err(LinkError::FatContainerInvalid {
            detail: format!(
                "the container is shorter than a fat header (byte 0, {} bytes)",
                bytes.len()
            ),
        });
    }
    let magic = be_u32(bytes, 0);
    let needs64 = match magic {
        FAT_MAGIC => false,
        FAT_MAGIC_64 => true,
        other => {
            return Err(LinkError::FatContainerInvalid {
                detail: format!("the container does not open with FAT_MAGIC (byte 0): {other:#x}"),
            });
        }
    };
    let count = be_u32(bytes, 4);
    if count == 0 {
        return Err(LinkError::FatContainerInvalid {
            detail: "the container carries no slices (byte 4)".to_owned(),
        });
    }
    // HM-118 A2: the slice count is attacker-controlled wire data; it is
    // capped before any table walk or allocation (a larger count refuses
    // typed, never an oversized allocation).
    if count > MAX_FAT_SLICES {
        return Err(LinkError::FatContainerInvalid {
            detail: format!(
                "the container declares {count} slices over the {MAX_FAT_SLICES}-slice parse limit (byte 4)"
            ),
        });
    }
    let entry_size: usize = if needs64 { 32 } else { 20 };
    let mut entries = Vec::with_capacity(count as usize);
    for index in 0..count {
        let at = 8 + index as usize * entry_size;
        if at + entry_size > bytes.len() {
            return Err(LinkError::FatContainerInvalid {
                detail: format!(
                    "the slice table is truncated (entry {index} at byte {at}, {} bytes)",
                    bytes.len()
                ),
            });
        }
        let cputype_raw = be_u32(bytes, at);
        let cpusubtype = be_u32(bytes, at + 4);
        let (offset, size, align) = if needs64 {
            (
                be_u64(bytes, at + 8),
                be_u64(bytes, at + 16),
                be_u32(bytes, at + 24),
            )
        } else {
            (
                u64::from(be_u32(bytes, at + 8)),
                u64::from(be_u32(bytes, at + 12)),
                be_u32(bytes, at + 16),
            )
        };
        let cputype =
            CpuType::from_raw(cputype_raw).ok_or_else(|| LinkError::CpuTypeUnsupported {
                detail: format!(
                    "the container entry {index} carries cputype {cputype_raw:#x} (byte {at})"
                ),
            })?;
        let start = usize::try_from(offset).map_err(|_| LinkError::FatContainerInvalid {
            detail: format!(
                "the container entry {index} offset overflows (byte {})",
                at + 8
            ),
        })?;
        let end = start
            .checked_add(
                usize::try_from(size).map_err(|_| LinkError::FatContainerInvalid {
                    detail: format!(
                        "the container entry {index} size overflows (byte {})",
                        at + 8
                    ),
                })?,
            )
            .ok_or_else(|| LinkError::FatContainerInvalid {
                detail: format!(
                    "the container entry {index} spans past the byte range (byte {})",
                    at + 8
                ),
            })?;
        if end > bytes.len() {
            return Err(LinkError::FatContainerInvalid {
                detail: format!(
                    "the container entry {index} spans past the container end (byte {})",
                    at + 8
                ),
            });
        }
        entries.push(FatEntry {
            cputype,
            cpusubtype,
            offset,
            size,
            align,
            bytes: bytes[start..end].to_vec(),
        });
    }
    Ok(entries)
}

/// The `lipo -thin` semantics: extracts the slice for `cputype` as its
/// thin Mach-O bytes.
///
/// # Errors
///
/// [`LinkError::FatContainerInvalid`] (`HBR-0717`) when the container
/// does not carry that architecture (the detail names it) or does not
/// parse.
pub fn lipo_thin(container: &[u8], cputype: CpuType) -> LinkResult<Vec<u8>> {
    let entries = read_fat(container)?;
    let entry = entries.iter().find(|entry| entry.cputype == cputype);
    match entry {
        Some(entry) => Ok(entry.bytes.clone()),
        None => Err(LinkError::FatContainerInvalid {
            detail: format!(
                "the container carries no {} slice (its slices are: {})",
                cputype,
                entries
                    .iter()
                    .map(|entry| entry.cputype.name())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        }),
    }
}

/// The `lipo -info` semantics: the architectures in the container, in
/// file order (the deterministic ascending-cputype order the writer
/// produces), space-separated.
///
/// # Errors
///
/// The [`read_fat`] refusals.
pub fn lipo_info(container: &[u8]) -> LinkResult<String> {
    let entries = read_fat(container)?;
    Ok(entries
        .iter()
        .map(|entry| entry.cputype.name())
        .collect::<Vec<_>>()
        .join(" "))
}

/// Renders the `lipo -info` line around the architecture list: the shape
/// `lipo -info <path>` prints (`Architectures in the fat file: <path>
/// are: <archs>`), with the path repo-relative so the rendering stays
/// root-independent (HM-26 A3's contract).
#[must_use]
pub fn render_lipo_info_line(path: &str, archs: &str) -> String {
    format!("Architectures in the fat file: {path} are: {archs}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cputype_table_covers_the_documented_constants() {
        // The raw constants are the Apple-documented values.
        assert_eq!(CpuType::Arm64.raw(), 0x0100_000C);
        assert_eq!(CpuType::X86_64.raw(), 0x0100_0007);
        assert_eq!(CpuType::X86.raw(), 0x7);
        assert_eq!(CpuType::Armv7.raw(), 0xC);
        assert!(CpuType::from_raw(0).is_none());
    }

    #[test]
    fn alignment_exponents_follow_the_page_sizes() {
        assert_eq!(CpuType::Arm64.align_exp(), 14);
        assert_eq!(CpuType::X86_64.align_exp(), 12);
        assert_eq!(CpuType::X86.align_exp(), 12);
        assert_eq!(CpuType::Armv7.align_exp(), 12);
    }
}
