//! HM-28 fixture layer (milestones/HM-28.md): deterministic Mach-O object
//! builders with a real symbol table (the ranlib `__.SYMDEF` table is
//! built via the object crate from these symbols), the deterministic
//! member sets the pin tests build archives and fat containers from, and
//! the small rendering helpers the goldens pin.
//!
//! Kept separate from `tests/common/mod.rs` (which stays fully used by the
//! three existing test binaries): only `tests/hm28_pins.rs` includes this
//! module, and every item here is used by it. Every builder is a pure
//! function of fixed inputs — two runs are byte-identical (HM-08 A1).

use hbr_link::ArchiveMember;

/// `MH_MAGIC_64` little-endian.
const MAGIC64: u32 = 0xFEED_FACF;
/// `cputype` for `arm64` (§1: the phase-1 target).
pub const CPU_TYPE_ARM64: u32 = 0x0100_000C;
/// `cputype` for `x86_64`.
pub const CPU_TYPE_X86_64: u32 = 0x0100_0007;
/// `filetype` for an object file (`MH_OBJECT`).
const FILETYPE_OBJECT: u32 = 1;
/// `cmd` for `LC_SEGMENT_64`.
const LC_SEGMENT_64: u32 = 0x19;
/// `cmd` for `LC_SYMTAB`.
const LC_SYMTAB: u32 = 0x2;
/// `maxprot`/`initprot` for a read-execute `__TEXT` segment (`r-x`).
const PROT_R_X: u32 = 5;
/// `n_type` for an external defined symbol (`N_EXT | N_SECT`).
const N_TYPE_EXT_SECT: u8 = 0x0F;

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

fn align_up(offset: usize, alignment: usize) -> usize {
    offset.div_ceil(alignment) * alignment
}

/// Builds a deterministic 64-bit little-endian Mach-O object for `cputype`
/// whose `__TEXT,__text` section carries `text` and whose real
/// `LC_SYMTAB` declares the external symbols `symbols` (the bytes the
/// object crate's symbol reader extracts for the ranlib table).
///
/// Layout: header (32) + `LC_SEGMENT_64` (152, one section) +
/// `LC_SYMTAB` (24) + text payload (8-aligned) + `nlist_64` entries +
/// string table (`\0` + each symbol NUL-terminated).
pub fn macho_object_with_symbols(
    cputype: u32,
    cpusubtype: u32,
    text: &[u8],
    symbols: &[&str],
) -> Vec<u8> {
    const HEADER_SIZE: usize = 32;
    // LC_SEGMENT_64 (72 bytes) plus one section_64 (80 bytes).
    const SEGMENT_SIZE: usize = 72 + 80;
    // symtab_command: cmd, cmdsize, symoff, nsyms, stroff, strsize.
    const SYMTAB_SIZE: usize = 24;
    const NLIST_64: usize = 16;

    let payload_offset = HEADER_SIZE + SEGMENT_SIZE + SYMTAB_SIZE;
    let symoff = align_up(payload_offset + text.len(), 8);
    let nsyms = symbols.len();
    let stroff = symoff + nsyms * NLIST_64;
    // String table: the leading NUL byte plus one NUL-terminated entry per
    // symbol; n_strx is the 1-based offset of each name.
    let strsize = 1 + symbols.iter().map(|s| s.len() + 1).sum::<usize>();

    let mut out = Vec::with_capacity(stroff + strsize);
    // mach_header_64
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, cputype);
    push_u32(&mut out, cpusubtype);
    push_u32(&mut out, FILETYPE_OBJECT);
    push_u32(&mut out, 2); // ncmds
    push_u32(
        &mut out,
        u32::try_from(SEGMENT_SIZE + SYMTAB_SIZE).expect("fits"),
    );
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    // LC_SEGMENT_64 __TEXT
    push_u32(&mut out, LC_SEGMENT_64);
    push_u32(&mut out, u32::try_from(SEGMENT_SIZE).expect("fits"));
    push_fixed_name(&mut out, "__TEXT");
    push_u64(&mut out, 0); // vmaddr
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u64(&mut out, 0); // fileoff
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u32(&mut out, PROT_R_X);
    push_u32(&mut out, PROT_R_X);
    push_u32(&mut out, 1); // nsects
    push_u32(&mut out, 0); // flags
    // section_64 __TEXT,__text
    push_fixed_name(&mut out, "__text");
    push_fixed_name(&mut out, "__TEXT");
    push_u64(&mut out, 0); // addr
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u32(&mut out, u32::try_from(payload_offset).expect("fits"));
    push_u32(&mut out, 4); // align: 2^4 = 16
    push_u32(&mut out, 0); // reloff
    push_u32(&mut out, 0); // nreloc
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved1
    push_u32(&mut out, 0); // reserved2
    push_u32(&mut out, 0); // reserved3
    // LC_SYMTAB
    push_u32(&mut out, LC_SYMTAB);
    push_u32(&mut out, u32::try_from(SYMTAB_SIZE).expect("fits"));
    push_u32(&mut out, u32::try_from(symoff).expect("fits"));
    push_u32(&mut out, u32::try_from(nsyms).expect("fits"));
    push_u32(&mut out, u32::try_from(stroff).expect("fits"));
    push_u32(&mut out, u32::try_from(strsize).expect("fits"));

    out.resize(payload_offset, 0);
    out.extend_from_slice(text);
    out.resize(symoff, 0);
    // nlist_64 per symbol: n_strx into the string table, external+sect.
    let mut strx = 1u32;
    for symbol in symbols {
        push_u32(&mut out, strx);
        out.push(N_TYPE_EXT_SECT);
        out.push(1); // n_sect
        out.extend_from_slice(&0u16.to_le_bytes()); // n_desc
        push_u64(&mut out, 0); // n_value
        strx += u32::try_from(symbol.len() + 1).expect("fits");
    }
    // String table: leading NUL, then each name NUL-terminated.
    out.push(0);
    for symbol in symbols {
        out.extend_from_slice(symbol.as_bytes());
        out.push(0);
    }
    debug_assert_eq!(out.len(), stroff + strsize);
    out
}

/// The arm64 fixture member set: three symbol-carrying objects (the names
/// the ranlib table extracts), one with a long name exercising the BSD
/// `#1/NN` extended-name encoding. Pure function of fixed inputs.
pub fn member_set() -> Vec<ArchiveMember> {
    vec![
        ArchiveMember {
            name: "alpha.o".to_owned(),
            bytes: macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"alpha text payload",
                &["_alpha_start", "_alpha_check"],
            ),
        },
        ArchiveMember {
            name: "beta-longer-than-fifteen-chars.o".to_owned(),
            bytes: macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"beta text payload",
                &["_beta_start"],
            ),
        },
        ArchiveMember {
            name: "gamma.o".to_owned(),
            bytes: macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"gamma text payload",
                &["_gamma_start", "_gamma_end"],
            ),
        },
    ]
}

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-hm28-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The (date, uid, gid, mode) fields the object crate parses off the
/// header of the member called `name` inside `archive_bytes` (the A1
/// zero-timestamps-and-ids evidence).
pub fn member_header_fields(archive_bytes: &[u8], name: &str) -> (u64, u64, u64, u64) {
    let parsed = object::read::archive::ArchiveFile::parse(archive_bytes)
        .expect("the archive parses with the object crate");
    for member in parsed.members() {
        let member = member.expect("the member parses");
        if member.name() == name.as_bytes() {
            return (
                member.date().expect("a date rides the header"),
                member.uid().expect("a uid rides the header"),
                member.gid().expect("a gid rides the header"),
                member.mode().expect("a mode rides the header"),
            );
        }
    }
    panic!("member {name} is not in the archive");
}

/// The `ar t`-shaped member listing (one member name per line, file
/// order) the A2 golden pins.
pub fn render_member_listing(members: &[ArchiveMember]) -> String {
    let mut out = String::new();
    for member in members {
        out.push_str(&member.name);
        out.push('\n');
    }
    out
}

/// Runs a real host tool (the T3 half) through the §5.4 spawn seam —
/// every process spawn rides [`hbr_exec::RealDriver`] (HM-07 A1, enforced
/// by `crates/hbr-exec/tests/repo_spawn_seam.rs`) with the §6-scrubbed
/// environment, and returns its stdout.
#[cfg(feature = "corpus")]
pub fn run_real_tool(tool: &str, args: &[&str]) -> String {
    use std::collections::BTreeMap;

    use hbr_exec::{EnvPolicy, RealDriver, ToolDriver, ToolRequest};

    let raw: BTreeMap<String, String> = std::env::vars().collect();
    let policy = EnvPolicy::from_env(&raw, &std::env::temp_dir().join("hbr-link-hm28-t3-tmp"));
    let request = ToolRequest {
        argv: std::iter::once(tool.to_owned())
            .chain(args.iter().map(ToString::to_string))
            .collect(),
        env: policy.scrub(),
        cwd: std::env::temp_dir(),
        tag: "hm28-t3".to_owned(),
        timeout: Some(std::time::Duration::from_secs(60)),
        ..ToolRequest::default()
    };
    let response = RealDriver::new()
        .run(&request)
        .unwrap_or_else(|error| panic!("{tool} runs on the T3 host: {}", error.message()));
    assert!(
        response.exit == 0,
        "{tool} exited {}: {}",
        response.exit,
        String::from_utf8_lossy(&response.stderr)
    );
    String::from_utf8_lossy(&response.stdout).into_owned()
}
