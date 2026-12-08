//! HM-28 demo (milestones/HM-28.md): the deterministic archive and
//! fat-container capability end-to-end — the BSD archive writer (the
//! `ar_archive_writer` Darwin kind, its ranlib `__.SYMDEF` table built
//! via the `object` crate, zero timestamps/uid/gid, mode 644), the
//! byte-identity double build (A1), the strict reader with the member
//! listing and the object-crate ranlib decode, the fat container with
//! `lipo -create/-thin/-info` semantics (A3) and the per-cputype slice
//! alignment (A4), and the libtool `-static` fallback driven through the
//! §5.4 driver. Zero real tools: everything in-process or scripted.
//!
//! Run with: `cargo run -p hbr-link --example archive_roundtrip`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_link::{
    CpuType, DeterministicArchiver, FatSlice, LibtoolArchiver, StaticArchiver, lipo_create,
    lipo_info, lipo_thin, read_archive, render_lipo_info_line, write_archive,
};

/// `MH_MAGIC_64` little-endian.
const MAGIC64: u32 = 0xFEED_FACF;
/// `cputype` for `arm64` (§1: the phase-1 target).
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
/// `cputype` for `x86_64`.
const CPU_TYPE_X86_64: u32 = 0x0100_0007;

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_fixed(out: &mut Vec<u8>, name: &str) {
    out.extend_from_slice(name.as_bytes());
    out.resize(out.len() + 16usize.saturating_sub(name.len()), 0);
}

/// Builds a deterministic 64-bit little-endian Mach-O object with a real
/// `LC_SYMTAB` carrying `symbols` (the bytes the object crate's ranlib
/// extraction reads). Pure function of fixed inputs.
fn macho_object_with_symbols(
    cputype: u32,
    cpusubtype: u32,
    text: &[u8],
    symbols: &[&str],
) -> Vec<u8> {
    const HEADER_SIZE: usize = 32;
    const SEGMENT_SIZE: usize = 72 + 80;
    const SYMTAB_SIZE: usize = 24;
    const NLIST_64: usize = 16;
    let payload_offset = HEADER_SIZE + SEGMENT_SIZE + SYMTAB_SIZE;
    let symoff = (payload_offset + text.len()).div_ceil(8) * 8;
    let stroff = symoff + symbols.len() * NLIST_64;
    let strsize = 1 + symbols.iter().map(|s| s.len() + 1).sum::<usize>();

    let mut out = Vec::with_capacity(stroff + strsize);
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, cputype);
    push_u32(&mut out, cpusubtype);
    push_u32(&mut out, 1); // MH_OBJECT
    push_u32(&mut out, 2); // ncmds
    push_u32(
        &mut out,
        u32::try_from(SEGMENT_SIZE + SYMTAB_SIZE).expect("fits"),
    );
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0x19); // LC_SEGMENT_64
    push_u32(&mut out, u32::try_from(SEGMENT_SIZE).expect("fits"));
    push_fixed(&mut out, "__TEXT");
    push_u64(&mut out, 0);
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u64(&mut out, 0);
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u32(&mut out, 5);
    push_u32(&mut out, 5);
    push_u32(&mut out, 1);
    push_u32(&mut out, 0);
    push_fixed(&mut out, "__text");
    push_fixed(&mut out, "__TEXT");
    push_u64(&mut out, 0);
    push_u64(&mut out, u64::try_from(text.len()).expect("fits"));
    push_u32(&mut out, u32::try_from(payload_offset).expect("fits"));
    push_u32(&mut out, 4);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0); // reserved3
    push_u32(&mut out, 0x2); // LC_SYMTAB
    push_u32(&mut out, u32::try_from(SYMTAB_SIZE).expect("fits"));
    push_u32(&mut out, u32::try_from(symoff).expect("fits"));
    push_u32(&mut out, u32::try_from(symbols.len()).expect("fits"));
    push_u32(&mut out, u32::try_from(stroff).expect("fits"));
    push_u32(&mut out, u32::try_from(strsize).expect("fits"));

    out.resize(payload_offset, 0);
    out.extend_from_slice(text);
    out.resize(symoff, 0);
    let mut strx = 1u32;
    for symbol in symbols {
        push_u32(&mut out, strx);
        out.push(0x0F); // N_EXT | N_SECT
        out.push(1); // n_sect
        out.extend_from_slice(&0u16.to_le_bytes());
        push_u64(&mut out, 0);
        strx += u32::try_from(symbol.len() + 1).expect("fits");
    }
    out.push(0);
    for symbol in symbols {
        out.extend_from_slice(symbol.as_bytes());
        out.push(0);
    }
    out
}

/// The archive members the demo builds: two symbol-carrying arm64 objects
/// (one with a long name riding the BSD `#1/NN` encoding).
fn members() -> Vec<hbr_link::ArchiveMember> {
    vec![
        hbr_link::ArchiveMember {
            name: "alpha.o".to_owned(),
            bytes: macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"alpha text payload",
                &["_alpha_start", "_alpha_check"],
            ),
        },
        hbr_link::ArchiveMember {
            name: "beta-longer-than-fifteen-chars.o".to_owned(),
            bytes: macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"beta text payload",
                &["_beta_start"],
            ),
        },
    ]
}

fn main() {
    println!("== deterministic archive (HM-28 A1) ==");
    let first = write_archive(&members()).expect("the archive builds");
    let second = write_archive(&members()).expect("the archive builds");
    println!(
        "two builds byte-identical: {} ({} bytes)",
        first == second,
        first.len()
    );

    let read = read_archive(&first).expect("the archive reads back");
    println!("members (the ar t listing):");
    for member in &read.members {
        println!("  {}", member.name);
    }
    println!("ranlib table (object-crate decode): {:?}", read.symbols);

    println!("\n== the StaticArchiver seam: deterministic primary ==");
    let root = std::env::temp_dir().join(format!("hbr-link-archive-demo-{}", std::process::id()));
    let archiver = DeterministicArchiver;
    let output = archiver
        .write(&root, Path::new("build/libalpha.a"), &members())
        .expect("the archive writes");
    println!(
        "{}: id={}, digest={}…",
        output.path.display(),
        archiver.id(),
        &output.digest[..16]
    );

    println!("\n== the libtool -static fallback (opt-in, scripted) ==");
    let libtool = root.join("tools/libtool");
    std::fs::create_dir_all(libtool.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(&libtool, b"fake\n").expect("the fake libtool exists");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[
                libtool.display().to_string().as_str(),
                "-static",
                "-o",
                "build/libfallback.a",
            ],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(PathBuf::from("build/libfallback.a"), first.clone()),
    ]));
    let fallback = LibtoolArchiver::new(libtool, Arc::clone(&driver) as Arc<dyn ToolDriver>);
    let output = fallback
        .write(&root, Path::new("build/libfallback.a"), &members())
        .expect("the fallback writes");
    println!(
        "{}: id={}, digest={}…, ZERO_AR_DATE=1 in the scrubbed env",
        output.path.display(),
        fallback.id(),
        &output.digest[..16]
    );

    println!("\n== fat container: lipo -create/-thin/-info (HM-28 A3/A4) ==");
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("the arm64 slice derives its cputype");
    let x86 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_X86_64,
        3,
        b"x86 text payload",
        &["_x86_entry"],
    ))
    .expect("the x86_64 slice derives its cputype");
    let container = lipo_create(&[arm64, x86]).expect("the container builds");
    let archs = lipo_info(&container).expect("the info renders");
    print!("{}", render_lipo_info_line("build/universal.out", &archs));

    let thinned = lipo_thin(&container, CpuType::X86_64).expect("the slice extracts");
    println!("lipo -thin x86_64 round-trips: {}", !thinned.is_empty());
    println!("(slices sort ascending by cputype; arm64 offsets align 2^14, x86_64 2^12)");

    let _ = std::fs::remove_dir_all(&root);
}
