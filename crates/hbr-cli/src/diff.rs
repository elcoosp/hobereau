//! The `hobereau diff` command (HM-31; ROADMAP A.11 scope "diff A B"):
//! the artifact differ for bundles and Mach-O files. Mach-O is parsed at
//! three levels — the `mach_header_64` fields, the raw load-command table
//! (named per command, segments and sections walked inside
//! `LC_SEGMENT_64`) and the symbol table through the `object` crate
//! (the approved read-only Mach-O reader, A.5's approved list) — so a
//! difference is reported **by name**: the differing load command
//! (`LC_SEGMENT_64`), section (`__TEXT,__text`) or symbol. Bundle
//! directories compare as sorted file trees with per-file content
//! digests. A differing pair exits 1 (diff(1) semantics mapped like
//! verify's verdict, A.11), while the one final JSON object still prints.

use std::collections::BTreeSet;
use std::path::Path;

use object::LittleEndian;
use object::Object;
use object::ObjectSymbol;
use object::read::macho::MachOFile64;

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// The 64-bit little-endian Mach-O magic (`MH_MAGIC_64`).
const MAGIC64: u32 = 0xFEED_FACF;
/// `cmd` for `LC_SEGMENT_64` — the command the section walk lives in.
const LC_SEGMENT_64: u32 = 0x19;
/// The fixed `mach_header_64` field list the header comparison walks (in
/// wire order; the magic itself is the parse precondition).
const HEADER_FIELDS: [&str; 6] = [
    "cputype",
    "cpusubtype",
    "filetype",
    "ncmds",
    "sizeofcmds",
    "flags",
];

/// One raw load command: its `cmd`, `cmdsize` and byte offset in the file.
struct LoadCommand {
    cmd: u32,
    cmdsize: u32,
    offset: usize,
}

/// The stable name of a load command (`LC_SEGMENT_64`, `LC_SYMTAB`, ...);
/// unknown commands render their opcode so a diff still names something.
#[must_use]
pub fn load_command_name(cmd: u32) -> String {
    match cmd {
        0x1 => "LC_SEGMENT".to_owned(),
        0x2 => "LC_SYMTAB".to_owned(),
        0x5 => "LC_UNIXTHREAD".to_owned(),
        0xB => "LC_DYSYMTAB".to_owned(),
        0xC => "LC_LOAD_DYLIB".to_owned(),
        0xD => "LC_ID_DYLIB".to_owned(),
        0xE => "LC_LOAD_DYLINKER".to_owned(),
        0x19 => "LC_SEGMENT_64".to_owned(),
        0x1B => "LC_UUID".to_owned(),
        0x1D => "LC_CODE_SIGNATURE".to_owned(),
        0x24 => "LC_VERSION_MIN_MACOSX".to_owned(),
        0x26 => "LC_FUNCTION_STARTS".to_owned(),
        0x29 => "LC_DATA_IN_CODE".to_owned(),
        0x2A => "LC_SOURCE_VERSION".to_owned(),
        0x32 => "LC_BUILD_VERSION".to_owned(),
        0x22 => "LC_DYLD_INFO".to_owned(),
        0x8000_0022 => "LC_DYLD_INFO_ONLY".to_owned(),
        0x8000_001C => "LC_RPATH".to_owned(),
        0x8000_0028 => "LC_MAIN".to_owned(),
        0x8000_002D => "LC_LINKER_OPTION".to_owned(),
        other => format!("LC_UNKNOWN({other:#x})"),
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().expect("4 bytes")))
}

/// `u32` to `usize` without a cast lint (std carries no `From<u32>` for
/// `usize`); a `u32` always fits a `usize` on every supported target.
fn to_usize(value: u32) -> usize {
    usize::try_from(value).expect("a u32 always fits a usize")
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(slice.try_into().expect("8 bytes")))
}

/// Reads a 16-byte fixed name field, trimmed at the first NUL.
fn read_name(bytes: &[u8], offset: usize) -> Option<String> {
    let slice = bytes.get(offset..offset.checked_add(16)?)?;
    let end = slice.iter().position(|byte| *byte == 0).unwrap_or(16);
    Some(String::from_utf8_lossy(&slice[..end]).into_owned())
}

/// The parsed `mach_header_64` plus the load-command table.
struct MachO<'a> {
    raw: &'a [u8],
    fields: [u32; 6],
    commands: Vec<LoadCommand>,
}

impl<'a> MachO<'a> {
    /// Parses the header and walks the load-command table.
    ///
    /// # Errors
    ///
    /// [`CliError::DiffUnreadable`] when the bytes are shorter than a
    /// header, do not carry the 64-bit little-endian magic, or the
    /// load-command table is truncated or malformed.
    fn parse(bytes: &'a [u8], label: &str) -> CliResult<Self> {
        let short = |detail: String| CliError::DiffUnreadable {
            detail: format!("{label}: {detail}"),
        };
        if bytes.len() < 32 {
            return Err(short("shorter than a mach_header_64".to_owned()));
        }
        if read_u32(bytes, 0) != Some(MAGIC64) {
            return Err(short("not a 64-bit little-endian Mach-O".to_owned()));
        }
        let cputype = read_u32(bytes, 4).unwrap_or_default();
        let cpusubtype = read_u32(bytes, 8).unwrap_or_default();
        let filetype = read_u32(bytes, 12).unwrap_or_default();
        let ncmds = read_u32(bytes, 16).unwrap_or_default();
        let sizeofcmds = read_u32(bytes, 20).unwrap_or_default();
        let flags = read_u32(bytes, 24).unwrap_or_default();
        let end = 32usize.saturating_add(to_usize(sizeofcmds));
        if end > bytes.len() {
            return Err(short("the load-command table exceeds the file".to_owned()));
        }
        let mut commands = Vec::new();
        let mut cursor = 32usize;
        for _ in 0..ncmds {
            let Some(cmd) = read_u32(bytes, cursor) else {
                return Err(short("truncated load command".to_owned()));
            };
            let Some(cmdsize) = read_u32(bytes, cursor + 4) else {
                return Err(short("truncated load command size".to_owned()));
            };
            if cmdsize < 8 || to_usize(cmdsize) > end - cursor {
                return Err(short(format!(
                    "load command {cmd:#x} declares an impossible size {cmdsize}"
                )));
            }
            commands.push(LoadCommand {
                cmd,
                cmdsize,
                offset: cursor,
            });
            cursor += to_usize(cmdsize);
        }
        Ok(MachO {
            raw: bytes,
            fields: [cputype, cpusubtype, filetype, ncmds, sizeofcmds, flags],
            commands,
        })
    }

    /// The segment name of a `LC_SEGMENT_64` command.
    fn segment_name(&self, command: &LoadCommand) -> Option<String> {
        read_name(self.raw, command.offset + 8)
    }

    /// The `(section name, segment name, size, offset)` tuples of a
    /// `LC_SEGMENT_64` command's sections.
    fn sections(&self, command: &LoadCommand) -> Vec<(String, String, u64, u32)> {
        let Some(nsects) = read_u32(self.raw, command.offset + 64) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut cursor = command.offset + 72;
        for _ in 0..nsects {
            let (Some(sectname), Some(segname), Some(size), Some(offset)) = (
                read_name(self.raw, cursor),
                read_name(self.raw, cursor + 16),
                read_u64(self.raw, cursor + 40),
                read_u32(self.raw, cursor + 48),
            ) else {
                break;
            };
            out.push((sectname, segname, size, offset));
            cursor += 80;
        }
        out
    }
}

/// The symbol names of one Mach-O, through the `object` crate's reader
/// (the A.5 approved read-only path; the raw walk above stays byte-level
/// for the load commands the high-level reader does not expose).
///
/// # Errors
///
/// [`CliError::DiffUnreadable`] when `object` cannot parse the file.
fn symbol_names(bytes: &[u8], label: &str) -> CliResult<BTreeSet<String>> {
    let file =
        MachOFile64::<LittleEndian>::parse(bytes).map_err(|error| CliError::DiffUnreadable {
            detail: format!("{label}: object cannot parse the Mach-O: {error}"),
        })?;
    let mut names = BTreeSet::new();
    for symbol in file.symbols() {
        if let Ok(name) = symbol.name() {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

/// Compares the two `LC_SEGMENT_64` commands: the segment name and
/// fields, then the sections by index (names, fields and payloads, the
/// A3 "section by name" report).
fn compare_segments(
    a: &MachO<'_>,
    command_a: &LoadCommand,
    label_a: &str,
    b: &MachO<'_>,
    command_b: &LoadCommand,
    label_b: &str,
    differences: &mut Vec<serde_json::Value>,
) {
    let name_a = a.segment_name(command_a).unwrap_or_default();
    let name_b = b.segment_name(command_b).unwrap_or_default();
    if name_a != name_b {
        differences.push(serde_json::json!({
            "kind": "segment",
            "location": name_a,
            "detail": format!("segment is named {name_a} in {label_a} and {name_b} in {label_b}"),
        }));
        return;
    }
    // The segment fields after the name: vmaddr, vmsize, fileoff,
    // filesize, maxprot, initprot, flags — one entry per differing field.
    let fields: [(&str, usize, usize); 7] = [
        ("vmaddr", 24, 8),
        ("vmsize", 32, 8),
        ("fileoff", 40, 8),
        ("filesize", 48, 8),
        ("maxprot", 56, 4),
        ("initprot", 60, 4),
        ("flags", 68, 4),
    ];
    for (field, at, width) in fields {
        let (value_a, value_b) = if width == 8 {
            (
                read_u64(a.raw, command_a.offset + at).unwrap_or_default(),
                read_u64(b.raw, command_b.offset + at).unwrap_or_default(),
            )
        } else {
            (
                u64::from(read_u32(a.raw, command_a.offset + at).unwrap_or_default()),
                u64::from(read_u32(b.raw, command_b.offset + at).unwrap_or_default()),
            )
        };
        if value_a != value_b {
            differences.push(serde_json::json!({
                "kind": "segment",
                "location": name_a,
                "detail": format!("segment field {field} differs: {value_a} vs {value_b}"),
            }));
        }
    }
    // The sections, pairwise by index: name mismatches, field mismatches
    // (addr, size, offset) and the payload bytes themselves.
    let sections_a = a.sections(command_a);
    let sections_b = b.sections(command_b);
    let paired = sections_a.len().min(sections_b.len());
    for index in 0..paired {
        let (sect_a, seg_a, size_a, offset_a) = &sections_a[index];
        let (sect_b, seg_b, size_b, offset_b) = &sections_b[index];
        let location = format!("{seg_a},{sect_a}");
        if sect_a != sect_b || seg_a != seg_b {
            differences.push(serde_json::json!({
                "kind": "section",
                "location": location,
                "detail": format!(
                    "section {index} is {seg_a},{sect_a} in {label_a} and {seg_b},{sect_b} in {label_b}"
                ),
            }));
            continue;
        }
        if size_a != size_b {
            differences.push(serde_json::json!({
                "kind": "section",
                "location": location,
                "detail": format!("section size differs: {size_a} vs {size_b}"),
            }));
        }
        if offset_a != offset_b {
            differences.push(serde_json::json!({
                "kind": "section",
                "location": location,
                "detail": format!("section offset differs: {offset_a} vs {offset_b}"),
            }));
        }
        let payload_a = a.raw.get(
            to_usize(*offset_a)
                ..to_usize(*offset_a)
                    .saturating_add(to_usize(u32::try_from(*size_a).unwrap_or(u32::MAX))),
        );
        let payload_b = b.raw.get(
            to_usize(*offset_b)
                ..to_usize(*offset_b)
                    .saturating_add(to_usize(u32::try_from(*size_b).unwrap_or(u32::MAX))),
        );
        if payload_a != payload_b {
            differences.push(serde_json::json!({
                "kind": "section",
                "location": location,
                "detail": "section payload differs",
            }));
        }
    }
    for (sections, label) in [(&sections_a, label_a), (&sections_b, label_b)] {
        for (sectname, segname, _, _) in sections.iter().skip(paired) {
            differences.push(serde_json::json!({
                "kind": "section",
                "location": format!("{segname},{sectname}"),
                "detail": format!("section exists only in {label}"),
            }));
        }
    }
}

/// The load-command-table walk: paired commands by index (equal `cmd`
/// compares deeper — segments inside `LC_SEGMENT_64`, sizes elsewhere),
/// a `cmd` mismatch or a one-sided command is the A3 "load command by
/// name" report.
fn compare_commands(
    a: &MachO<'_>,
    label_a: &str,
    b: &MachO<'_>,
    label_b: &str,
    differences: &mut Vec<serde_json::Value>,
) {
    let paired = a.commands.len().min(b.commands.len());
    for index in 0..paired {
        let command_a = &a.commands[index];
        let command_b = &b.commands[index];
        if command_a.cmd != command_b.cmd {
            differences.push(serde_json::json!({
                "kind": "load_command",
                "location": load_command_name(command_a.cmd),
                "detail": format!(
                    "load command {index} is {} in {label_a} and {} in {label_b}",
                    load_command_name(command_a.cmd),
                    load_command_name(command_b.cmd)
                ),
            }));
            continue;
        }
        if command_a.cmd == LC_SEGMENT_64 {
            compare_segments(a, command_a, label_a, b, command_b, label_b, differences);
        } else if command_a.cmdsize != command_b.cmdsize {
            differences.push(serde_json::json!({
                "kind": "load_command",
                "location": load_command_name(command_a.cmd),
                "detail": format!(
                    "load command {index} ({}) size differs: {} vs {}",
                    load_command_name(command_a.cmd),
                    command_a.cmdsize,
                    command_b.cmdsize
                ),
            }));
        }
    }
    for (macho, label) in [(a, label_a), (b, label_b)] {
        for (index, command) in macho.commands.iter().enumerate().skip(paired) {
            differences.push(serde_json::json!({
                "kind": "load_command",
                "location": load_command_name(command.cmd),
                "detail": format!(
                    "load command {index} ({}) exists only in {}",
                    load_command_name(command.cmd),
                    label
                ),
            }));
        }
    }
}

/// The Mach-O file comparison: header fields, the load-command walk and
/// the symbol sets (via `object`). The differences list is deterministic:
/// header entries, then per-command entries, then symbols sorted by name.
///
/// # Errors
///
/// [`CliError::DiffUnreadable`] when either side is not a parseable
/// Mach-O.
pub fn macho_differences(
    bytes_a: &[u8],
    label_a: &str,
    bytes_b: &[u8],
    label_b: &str,
) -> CliResult<Vec<serde_json::Value>> {
    let macho_a = MachO::parse(bytes_a, label_a)?;
    let macho_b = MachO::parse(bytes_b, label_b)?;
    let mut differences = Vec::new();
    for (index, field) in HEADER_FIELDS.iter().enumerate() {
        if macho_a.fields[index] != macho_b.fields[index] {
            differences.push(serde_json::json!({
                "kind": "header",
                "location": field,
                "detail": format!(
                    "{field} differs: {} vs {}",
                    macho_a.fields[index], macho_b.fields[index]
                ),
            }));
        }
    }
    compare_commands(&macho_a, label_a, &macho_b, label_b, &mut differences);
    let symbols_a = symbol_names(bytes_a, label_a)?;
    let symbols_b = symbol_names(bytes_b, label_b)?;
    for (only, label) in [
        (&symbols_a - &symbols_b, label_a),
        (&symbols_b - &symbols_a, label_b),
    ] {
        for name in only {
            differences.push(serde_json::json!({
                "kind": "symbol",
                "location": name,
                "detail": format!("symbol exists only in {label}"),
            }));
        }
    }
    Ok(differences)
}

/// The bundle (directory tree) comparison: the sorted file listings of
/// both roots — `only_in_a`, `only_in_b` and per-file content digest
/// differences, each reported at its tree-relative path.
///
/// # Errors
///
/// [`CliError::DiffUnreadable`] when a walk or a file read fails.
pub fn bundle_differences(
    dir_a: &Path,
    label_a: &str,
    dir_b: &Path,
    label_b: &str,
) -> CliResult<Vec<serde_json::Value>> {
    let listing = |dir: &Path, label: &str| -> CliResult<BTreeSet<String>> {
        let mut files = BTreeSet::new();
        for token in hbr_fs::walk_sorted(dir).map_err(|error| CliError::DiffUnreadable {
            detail: format!("{label}: cannot walk {}: {error}", dir.display()),
        })? {
            if dir.join(token.as_path()).is_file() {
                files.insert(token.as_str().to_owned());
            }
        }
        Ok(files)
    };
    let files_a = listing(dir_a, label_a)?;
    let files_b = listing(dir_b, label_b)?;
    let mut differences = Vec::new();
    for name in &files_a - &files_b {
        differences.push(serde_json::json!({
            "kind": "only_in_a",
            "location": name,
            "detail": format!("file exists only in {label_a}"),
        }));
    }
    for name in &files_b - &files_a {
        differences.push(serde_json::json!({
            "kind": "only_in_b",
            "location": name,
            "detail": format!("file exists only in {label_b}"),
        }));
    }
    for name in &files_a & &files_b {
        let bytes_a =
            std::fs::read(dir_a.join(&name)).map_err(|error| CliError::DiffUnreadable {
                detail: format!("{label_a}: cannot read {name}: {error}"),
            })?;
        let bytes_b =
            std::fs::read(dir_b.join(&name)).map_err(|error| CliError::DiffUnreadable {
                detail: format!("{label_b}: cannot read {name}: {error}"),
            })?;
        if blake3::hash(&bytes_a) != blake3::hash(&bytes_b) {
            differences.push(serde_json::json!({
                "kind": "differ",
                "location": name,
                "detail": "content digest differs",
            }));
        }
    }
    Ok(differences)
}

/// `hobereau diff <A> <B>` (HM-31 A3): compares two repo-relative
/// artifacts — two Mach-O files (headers, load commands, sections,
/// symbols) or two directories (bundle trees). The JSON summary is
/// `{command, a, b, identical, differences}`; the CLI maps
/// `identical: false` to exit 1 (diff(1) semantics, the A.11 failure
/// code) while the one final JSON object still prints.
///
/// # Errors
///
/// [`CliError::DiffUnreadable`] (`HBR-0908`) for missing paths, mixed
/// file/directory pairs and unparseable Mach-O.
pub fn diff(pipeline: &Pipeline, a: &str, b: &str) -> CliResult<serde_json::Value> {
    let path_a = pipeline.root.join(a);
    let path_b = pipeline.root.join(b);
    if !path_a.exists() || !path_b.exists() {
        return Err(CliError::DiffUnreadable {
            detail: format!("{a} or {b} does not exist under the worktree root"),
        });
    }
    let differences = match (path_a.is_dir(), path_b.is_dir()) {
        (true, true) => bundle_differences(&path_a, a, &path_b, b)?,
        (false, false) => {
            let bytes_a = std::fs::read(&path_a).map_err(|error| CliError::DiffUnreadable {
                detail: format!("{a}: {error}"),
            })?;
            let bytes_b = std::fs::read(&path_b).map_err(|error| CliError::DiffUnreadable {
                detail: format!("{b}: {error}"),
            })?;
            macho_differences(&bytes_a, a, &bytes_b, b)?
        }
        (dir_a, dir_b) => {
            return Err(CliError::DiffUnreadable {
                detail: format!(
                    "{a} and {b} mix a {} with a {}",
                    if dir_a { "directory" } else { "file" },
                    if dir_b { "directory" } else { "file" },
                ),
            });
        }
    };
    let identical = differences.is_empty();
    Ok(serde_json::json!({
        "command": "diff",
        "a": a,
        "b": b,
        "identical": identical,
        "differences": differences,
    }))
}
