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
/// `filetype` for a dynamic library (`MH_DYLIB`).
const FILETYPE_DYLIB: u32 = 6;
/// `cmd` for `LC_SEGMENT_64`.
const LC_SEGMENT_64: u32 = 0x19;
/// `cmd` for `LC_ID_DYLIB`.
const LC_ID_DYLIB: u32 = 0xd;
/// `cmd` for `LC_RPATH` (includes `LC_REQ_DYLD`, the real emitted form).
const LC_RPATH: u32 = 0x1c | 0x8000_0000;
/// `maxprot`/`initprot` for a read-execute `__TEXT` segment (`r-x`).
const PROT_R_X: u32 = 5;
/// `cmd` for `LC_SYMTAB`.
const LC_SYMTAB: u32 = 0x2;
/// The symbol type for a defined external section symbol (`N_SECT | N_EXT`).
const N_SECT_EXT: u8 = 0x0E | 0x01;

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

/// Builds a deterministic 64-bit arm64 `MH_OBJECT` shaped like a REAL
/// compiler output: the [`macho_object`] body plus an `LC_SYMTAB`
/// carrying one global defined symbol `_main` (`N_SECT` | `N_EXT`, section 1,
/// value 0) over its own string table. The real linkers in the drift
/// repair (pgr at the recorded pin) refuse relocatable objects without
/// an `LC_SYMTAB` ("relocatable object has no `LC_SYMTAB`"), so the §5.5
/// probe fixture — the object a real linker must link — carries one.
/// The symbol name is fixed and the payload never embeds wall-clock,
/// hostname or path data, so two runs are byte-identical (A1).
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when the payload exceeds the 32-bit
/// file-offset space of the fixture layout.
pub fn macho_object_with_symbols(text: &[u8]) -> FixturesResult<Vec<u8>> {
    const HEADER_SIZE: u32 = 32;
    // LC_SEGMENT_64 (72 bytes) plus one section_64 (80 bytes).
    const SEGMENT_SIZE: u32 = 72 + 80;
    // LC_SYMTAB: cmd, cmdsize(24), symoff, nsyms, stroff, strsize.
    const SYMTAB_CMD_SIZE: u32 = 24;
    // One nlist_64 (16 bytes) plus the string table ("\0_main\0").
    const NLIST_SIZE: u32 = 16;
    const STRSIZE: u32 = 7;
    const SYM_OFF: u32 = HEADER_SIZE + SEGMENT_SIZE + SYMTAB_CMD_SIZE;
    const STROFF: u32 = SYM_OFF + NLIST_SIZE;
    let section_offset = STROFF + STRSIZE;
    let payload_len = u32::try_from(text.len()).map_err(|_| FixturesError::InvalidInput {
        detail: format!(
            "fixture payload of {} bytes exceeds the 32-bit offset space",
            text.len()
        ),
    })?;

    let mut out = Vec::with_capacity(section_offset as usize + text.len());
    // mach_header_64: two commands (the segment, the symtab).
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_OBJECT);
    push_u32(&mut out, 2); // ncmds
    push_u32(&mut out, SEGMENT_SIZE + SYMTAB_CMD_SIZE); // sizeofcmds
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
    // LC_SYMTAB: one global defined `_main` (the executable entry point
    // symbol the real linkers resolve) over its own string table.
    push_u32(&mut out, LC_SYMTAB);
    push_u32(&mut out, SYMTAB_CMD_SIZE); // cmdsize
    push_u32(&mut out, SYM_OFF); // symoff
    push_u32(&mut out, 1); // nsyms
    push_u32(&mut out, STROFF); // stroff
    push_u32(&mut out, STRSIZE); // strsize
    // nlist_64: n_strx("_main" at 1), n_type(N_SECT|N_EXT), n_sect(1),
    // n_desc(0), n_value(0 — the section start).
    push_u32(&mut out, 1); // n_strx
    out.push(N_SECT_EXT); // n_type
    out.push(1); // n_sect
    out.extend_from_slice(&0u16.to_le_bytes()); // n_desc
    push_u64(&mut out, 0); // n_value
    // The string table: the NUL lead byte, "_main", the NUL terminator.
    out.extend_from_slice(b"\0_main\0");
    out.extend_from_slice(text);
    Ok(out)
}

/// Builds a deterministic 64-bit arm64 `MH_DYLIB` Mach-O whose load
/// commands are the real dylib identity commands: one `LC_ID_DYLIB`
/// carrying `install_name` and one `LC_RPATH` per `rpaths` entry in
/// order — the bytes a link stage writes for the `-install_name` /
/// `-rpath` argv (HM-47: the embed `LC_RPATH` verification parses these
/// with the `object` crate's load-command reader). String payloads pad
/// to the 8-byte command alignment ld64 emits; the output embeds no
/// wall-clock, hostname or path data, so two runs are byte-identical
/// (A1).
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when an install name or rpath is
/// empty or a command block exceeds the 32-bit size space.
pub fn macho_dylib_with_rpaths(install_name: &str, rpaths: &[&str]) -> FixturesResult<Vec<u8>> {
    if install_name.is_empty() {
        return Err(FixturesError::InvalidInput {
            detail: "the dylib install name must not be empty".to_owned(),
        });
    }
    for rpath in rpaths {
        if rpath.is_empty() {
            return Err(FixturesError::InvalidInput {
                detail: "an rpath entry must not be empty".to_owned(),
            });
        }
    }
    let fit_u32 = |value: usize, what: &str| {
        u32::try_from(value).map_err(|_| FixturesError::InvalidInput {
            detail: format!("{what} of {value} exceeds the 32-bit space"),
        })
    };
    let dylib_command_size = |name: &str| align_up(24 + name.len() + 1, 8);
    let rpath_command_size = |path: &str| align_up(12 + path.len() + 1, 8);
    let rpath_sizes: Vec<usize> = rpaths.iter().map(|p| rpath_command_size(p)).collect();
    let total = dylib_command_size(install_name) + rpath_sizes.iter().sum::<usize>();
    let sizeofcmds = fit_u32(total, "the load-command block")?;
    let ncmds = fit_u32(1 + rpaths.len(), "the load-command count")?;

    let mut out = Vec::new();
    // mach_header_64
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_DYLIB);
    push_u32(&mut out, ncmds);
    push_u32(&mut out, sizeofcmds);
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    // LC_ID_DYLIB: cmd, cmdsize, name.offset(=24), timestamp(1),
    // current_version(0), compatibility_version(0), then the name.
    push_u32(&mut out, LC_ID_DYLIB);
    let name_size = dylib_command_size(install_name);
    push_u32(&mut out, fit_u32(name_size, "the dylib command size")?);
    push_u32(&mut out, 24); // dylib.name.offset: after the 24-byte dylib_command prefix
    push_u32(&mut out, 1); // timestamp: a fixed value, never a wall clock
    push_u32(&mut out, 0); // current_version
    push_u32(&mut out, 0); // compatibility_version
    // The 24-byte dylib_command prefix is already written; the command
    // block ends name_size bytes past the command start.
    let command_end = out.len() + name_size - 24;
    out.extend_from_slice(install_name.as_bytes());
    out.resize(command_end, 0);
    // LC_RPATH: cmd, cmdsize, path.offset(=12), then the path.
    for (rpath, size) in rpaths.iter().zip(rpath_sizes) {
        push_u32(&mut out, LC_RPATH);
        push_u32(&mut out, fit_u32(size, "the rpath command size")?);
        push_u32(&mut out, 12); // rpath.path.offset, inside the command
        let command_end = out.len() + size - 12;
        out.extend_from_slice(rpath.as_bytes());
        out.resize(command_end, 0);
    }
    Ok(out)
}

/// `cmd` for `LC_UUID`.
const LC_UUID: u32 = 0x1b;
/// `cmd` for `LC_LINKER_OPTION` (the object crate's
/// `object::macho::LC_LINKER_OPTION`; not `LC_REQ_DYLD`-tagged — the
/// command is plain `0x2D`, LLVM MachO.h).
const LC_LINKER_OPTION: u32 = 0x2D;

/// Builds a deterministic 64-bit arm64 `MH_OBJECT` Mach-O carrying the
/// real autolink load command: one `LC_LINKER_OPTION` whose payload is
/// the `options` strings, each NUL-terminated and concatenated (the
/// LLVM/object-crate `LinkerOptionCommand` layout clang emits for
/// `@import`-style autolinking; HM-49 A4 parses these back with the
/// `object` crate). The object keeps a real `LC_SEGMENT_64` `__TEXT`
/// segment (zero sections — the autolink walk reads load commands, not
/// sections) so the bytes parse as an ordinary Mach-O. The output embeds
/// no wall-clock, hostname or path data, so two runs are byte-identical
/// (A1).
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when an option is empty, carries a
/// NUL byte, or the command block exceeds the 32-bit size space.
pub fn macho_object_with_linker_options(options: &[&str]) -> FixturesResult<Vec<u8>> {
    // LC_SEGMENT_64 with zero sections (72 bytes): the fixture is
    // header-shape only — the autolink walk reads load commands, not
    // sections.
    const SEGMENT_SIZE: u32 = 72;
    for option in options {
        if option.is_empty() {
            return Err(FixturesError::InvalidInput {
                detail: "a linker option must not be empty".to_owned(),
            });
        }
        if option.contains('\0') {
            return Err(FixturesError::InvalidInput {
                detail: "a linker option must not carry a NUL byte".to_owned(),
            });
        }
    }
    let fit_u32 = |value: usize, what: &str| {
        u32::try_from(value).map_err(|_| FixturesError::InvalidInput {
            detail: format!("{what} of {value} exceeds the 32-bit space"),
        })
    };
    // The command: cmd(4) + cmdsize(4) + count(4) + the concatenated
    // NUL-terminated strings, padded to the 8-byte command alignment.
    let strings_len: usize = options.iter().map(|o| o.len() + 1).sum();
    let command_size = align_up(12 + strings_len, 8);
    let command_size = fit_u32(command_size, "the linker-option command size")?;
    let padded = usize::try_from(command_size).map_err(|_| FixturesError::InvalidInput {
        detail: format!("the linker-option command size of {command_size} exceeds usize"),
    })?;

    let mut out = Vec::new();
    // mach_header_64: two commands — the segment and the linker options.
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_OBJECT);
    push_u32(&mut out, 2); // ncmds
    push_u32(&mut out, SEGMENT_SIZE + command_size); // sizeofcmds
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    // LC_SEGMENT_64 __TEXT, empty (no sections, no payload).
    push_u32(&mut out, LC_SEGMENT_64);
    push_u32(&mut out, SEGMENT_SIZE);
    push_fixed_name(&mut out, "__TEXT");
    push_u64(&mut out, 0); // vmaddr
    push_u64(&mut out, 0); // vmsize
    push_u64(&mut out, 0); // fileoff
    push_u64(&mut out, 0); // filesize
    push_u32(&mut out, PROT_R_X);
    push_u32(&mut out, PROT_R_X);
    push_u32(&mut out, 0); // nsects
    push_u32(&mut out, 0); // flags
    // LC_LINKER_OPTION: cmd, cmdsize, count, the concatenated
    // NUL-terminated strings, then zero fill to the command alignment.
    push_u32(&mut out, LC_LINKER_OPTION);
    push_u32(&mut out, command_size);
    push_u32(&mut out, fit_u32(options.len(), "the option count")?);
    for option in options {
        out.extend_from_slice(option.as_bytes());
        out.push(0);
    }
    let written = 12 + strings_len;
    out.resize(out.len() + (padded - written), 0);
    Ok(out)
}

/// Builds a deterministic 64-bit arm64 `MH_DYLIB` Mach-O carrying a real
/// `LC_UUID` load command with `uuid` (HM-48: the dSYM UUID parity check
/// parses the binary's and the dSYM dwarf's UUIDs with the `object`
/// crate's load-command reader). The output embeds no wall-clock,
/// hostname or path data, so two runs are byte-identical (A1).
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] — never for these fixed inputs.
pub fn macho_dylib_with_uuid(uuid: [u8; 16]) -> FixturesResult<Vec<u8>> {
    let mut out = Vec::new();
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_DYLIB);
    push_u32(&mut out, 1); // ncmds
    push_u32(&mut out, 24); // cmdsize
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    push_u32(&mut out, LC_UUID);
    push_u32(&mut out, 24);
    out.extend_from_slice(&uuid);
    Ok(out)
}

/// Rounds `value` up to the next multiple of `alignment`.
fn align_up(value: usize, alignment: usize) -> usize {
    value.div_ceil(alignment) * alignment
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
