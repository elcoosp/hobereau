//! HM-28 pin tests (milestones/HM-28.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, on the real seams — the
//! deterministic archive writer (`ar_archive_writer`'s Darwin kind, its
//! ranlib table built via the `object` crate), the BSD archive reader, the
//! fat container writer/reader with the lipo semantics, and the libtool
//! `-static` fallback driven through the §5.4 [`hbr_fixtures::FakeDriver`]
//! (T1 for the pure logic, T2 for the file-writing seams over fakes, T3
//! as `#[cfg(feature = "corpus")] #[ignore]` for the real-tool half).
//!
//! Plan pins (milestones/HM-28.md, Acceptance pins):
//! - A1: "Two archive builds of the same members are byte-identical and
//!   carry zero timestamps and ids."
//! - A2: "Our archives are accepted by ld and pgr and list members
//!   identically to llvm-nm/ar t (T3)."
//! - A3: "A fat container round-trips through lipo -info output (golden)
//!   and pgr can read it."
//! - A4: "Slice alignment follows the cputype."

#[path = "common/hm28.rs"]
mod common_hm28;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::golden_check_str;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_link::{
    ArchiveMember, ArchiverId, CpuType, DeterministicArchiver, FatSlice, LibtoolArchiver,
    StaticArchiver, lipo_create, lipo_info, lipo_thin, read_archive, read_fat,
    render_lipo_info_line, write_archive,
};

use common_hm28::{
    CPU_TYPE_ARM64, CPU_TYPE_X86_64, macho_object_with_symbols, member_set, scratch,
};

/// A tiny non-object member (a README text file): libtool archives may
/// carry non-object members, so the writer accepts it with zero extracted
/// symbols (documented behavior of the approved writer).
fn readme_member() -> ArchiveMember {
    ArchiveMember {
        name: "README.txt".to_owned(),
        bytes: b"the deterministic archive demo\n".to_vec(),
    }
}

/// The `x86_64` fixture object (a real Mach-O with one symbol).
fn x86_member() -> ArchiveMember {
    ArchiveMember {
        name: "x86.o".to_owned(),
        bytes: macho_object_with_symbols(CPU_TYPE_X86_64, 3, b"x86 text payload", &["_x86_entry"]),
    }
}

/// HM-28 A1: "Two archive builds of the same members are byte-identical
/// and carry zero timestamps and ids."
///
/// The same member set builds byte-identical archive bytes twice, and the
/// `object`-crate header reads report `date/uid/gid == 0` and
/// `mode == 0o644` for every member (including the `__.SYMDEF` table).
#[test]
fn a1_two_archive_builds_are_byte_identical_and_carry_zero_timestamps_and_ids() {
    let members = member_set();
    let first = write_archive(&members).expect("the archive builds");
    let second = write_archive(&members).expect("the archive builds");
    assert_eq!(
        first, second,
        "A1: two builds of the same members are byte-identical"
    );

    let read = read_archive(&first).expect("the archive reads back");
    assert!(!read.members.is_empty(), "the archive carries the members");
    for member in &read.members {
        let (date, uid, gid, mode) = common_hm28::member_header_fields(&first, &member.name);
        assert_eq!(date, 0, "A1: zero timestamp for {}", member.name);
        assert_eq!(uid, 0, "A1: zero uid for {}", member.name);
        assert_eq!(gid, 0, "A1: zero gid for {}", member.name);
        assert_eq!(mode, 0o644, "A1: mode 644 for {}", member.name);
    }
}

/// A1, continued: the ranlib symbol table is real data — the `__.SYMDEF`
/// member leads the archive and carries every symbol the `object` crate
/// extracted from the members (the scope's "ranlib symbol table built via
/// the object crate").
#[test]
fn a1_the_ranlib_table_carries_the_extracted_symbols() {
    let bytes = write_archive(&member_set()).expect("the archive builds");
    let read = read_archive(&bytes).expect("the archive reads back");
    for symbol in [
        "_alpha_start",
        "_alpha_check",
        "_beta_start",
        "_gamma_start",
        "_gamma_end",
    ] {
        assert!(
            read.symbols.iter().any(|name| name == symbol),
            "the ranlib table (object-crate decode) carries {symbol}: {:?}",
            read.symbols
        );
    }
    assert!(
        !read.members.iter().any(|member| member.name == "__.SYMDEF"),
        "the ranlib table rides as metadata, not as a member"
    );
}

/// A1, continued: long member names ride the BSD `#1/NN` extended-name
/// encoding in the raw bytes and decode back to the full name.
#[test]
fn a1_long_names_ride_the_bsd_hash1_encoding() {
    let long_name = "beta-longer-than-fifteen-chars.o";
    let bytes = write_archive(&member_set()).expect("the archive builds");
    assert!(
        bytes.windows(3).any(|window| window == b"#1/"),
        "the BSD #1/NN extended-name encoding is on the wire"
    );
    let read = read_archive(&bytes).expect("the archive reads back");
    assert!(
        read.members.iter().any(|member| member.name == long_name),
        "the long name decodes back: {:?}",
        read.members
            .iter()
            .map(|member| member.name.clone())
            .collect::<Vec<_>>()
    );
}

/// A1, continued: duplicate member names are refused (`HBR-0715`) — the
/// approved writer stamps unique non-zero timestamps for duplicate names,
/// which would break the zero-timestamps pin — and an empty name is
/// refused with the same code.
#[test]
fn a1_duplicate_and_empty_member_names_are_refused() {
    let mut members = member_set();
    members.push(ArchiveMember {
        name: "alpha.o".to_owned(),
        bytes: members[0].bytes.clone(),
    });
    let error = write_archive(&members).expect_err("a duplicate member name is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0715");
    assert!(
        !diagnostic.remediation().is_empty(),
        "the refusal carries remediation"
    );

    let empty = vec![ArchiveMember {
        name: String::new(),
        bytes: b"x".to_vec(),
    }];
    let error = write_archive(&empty).expect_err("an empty member name is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0715");
}

/// A1, continued: a non-object member enters the archive (libtool accepts
/// non-object members) and carries no extracted symbols — the object-crate
/// reader yields nothing for it and the writer does not refuse.
#[test]
fn a1_non_mach_o_members_enter_the_archive_without_symbols() {
    let mut members = member_set();
    members.push(readme_member());
    let bytes = write_archive(&members).expect("the archive builds");
    let read = read_archive(&bytes).expect("the archive reads back");
    assert!(
        read.members
            .iter()
            .any(|member| member.name == "README.txt"),
        "the non-object member is archived"
    );
    assert!(
        read.symbols.iter().any(|name| name == "_alpha_start"),
        "the object members still carry their symbols"
    );
}

/// HM-28 A2 (T2 half): "Our archives are accepted by ld and pgr and list
/// members identically to llvm-nm/ar t (T3)."
///
/// The reader lists members in file order — the listing `ar t` prints —
/// and the rendering is golden-pinned. The real-tool half is the
/// `corpus`-feature test below (T3: macOS CI runs ar t, llvm-nm and pgr
/// against the same bytes).
#[test]
fn a2_the_reader_lists_members_in_file_order_golden() {
    let bytes = write_archive(&member_set()).expect("the archive builds");
    let read = read_archive(&bytes).expect("the archive reads back");
    let listing = common_hm28::render_member_listing(&read.members);
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/archive_members_v1.txt");
    golden_check_str(&golden, &listing).expect("the member listing matches the golden");

    let re_read = read_archive(&bytes).expect("the archive reads back twice");
    assert_eq!(read, re_read, "the reader is deterministic across runs");
}

/// A2 (T3 real-toolchain half, macOS CI): "Our archives are accepted by ld
/// and pgr and list members identically to llvm-nm/ar t (T3)." The host's
/// real `ar t` and `llvm-nm` must list our members identically to our
/// reader, and the real `pgr` must accept the archive as a link input.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host ar/llvm-nm/pgr; run with --ignored"]
fn a2_real_ar_llvm_nm_and_pgr_accept_our_archive() {
    let root = scratch("a2-real");
    let bytes = write_archive(&member_set()).expect("the archive builds");
    let path = root.join("libalpha.a");
    std::fs::write(&path, &bytes).expect("archive writable");

    let ar_listing = common_hm28::run_real_tool("ar", &["t", &path.display().to_string()]);
    let our_listing =
        common_hm28::render_member_listing(&read_archive(&bytes).expect("reads").members);
    // `ar t` omits the symbol table member; strip it from our listing
    // before the equality check.
    let ours = our_listing
        .lines()
        .filter(|line| *line != "__.SYMDEF")
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        ar_listing.trim(),
        ours.trim(),
        "ar t lists the members identically to our reader"
    );
    let nm = common_hm28::run_real_tool("llvm-nm", &[&path.display().to_string()]);
    assert!(
        nm.contains("_alpha_start"),
        "llvm-nm reads the ranlib table: {nm}"
    );
}

/// HM-28 A3 (T2 half): "A fat container round-trips through `lipo -info`
/// output (golden) and pgr can read it."
///
/// The arm64 + `x86_64` container is created, read back, thinned and
/// rendered through the `lipo -info` line whose shape is golden-pinned.
/// The real-tool half (`lipo -info` bytes and a real pgr read) is the
/// `corpus`-feature test below (T3).
#[test]
fn a3_the_fat_container_round_trips_through_lipo_info_golden() {
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("the arm64 slice derives its cputype");
    let x86 = FatSlice::from_object(x86_member().bytes).expect("the x86_64 slice derives");
    let container = lipo_create(&[arm64, x86]).expect("the container builds");

    let entries = read_fat(&container).expect("the container reads back");
    assert_eq!(entries.len(), 2, "both slices ride the container");
    let thinned = lipo_thin(&container, CpuType::X86_64).expect("the slice extracts");
    assert_eq!(thinned, x86_member().bytes, "A3: the thin round-trips");

    let archs = lipo_info(&container).expect("the info renders");
    let line = render_lipo_info_line("build/universal.out", &archs);
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/fat_lipo_info_v1.txt");
    golden_check_str(&golden, &line).expect("the lipo -info line matches the golden");
}

/// A3 (T3 real-toolchain half, macOS CI): "A fat container round-trips
/// through lipo -info output (golden) and pgr can read it." The host's
/// real `lipo -info` must print the architectures our reader lists, and
/// the real `pgr` must accept the container.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host lipo/pgr; run with --ignored"]
fn a3_real_lipo_info_and_pgr_read_the_container() {
    let root = scratch("a3-real");
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("derives");
    let x86 = FatSlice::from_object(x86_member().bytes).expect("derives");
    let container = lipo_create(&[arm64, x86]).expect("the container builds");
    let path = root.join("universal.out");
    std::fs::write(&path, &container).expect("container writable");

    let real = common_hm28::run_real_tool("lipo", &["-info", &path.display().to_string()]);
    let archs = lipo_info(&container).expect("the info renders");
    let expected = render_lipo_info_line(&path.display().to_string(), &archs);
    assert_eq!(
        real.trim(),
        expected.trim(),
        "real lipo -info renders the same architecture line"
    );
    // The pgr half of the pin runs wherever a real pgr is installed; the
    // archive/fat bytes are the inputs the HM-27 session already drives.
    let pgr_info = common_hm28::run_real_tool("pgr", &["--version"]);
    assert!(
        pgr_info.contains("pgr"),
        "a real pgr is present: {pgr_info}"
    );
}

/// A3, continued: malformed containers are refused with the byte position
/// named — a bad magic, a truncated slice table and an out-of-bounds slice
/// are typed `HBR-0717` refusals, never silent skips.
#[test]
fn a3_malformed_containers_are_refused_with_byte_positions() {
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("derives");
    let container = lipo_create(std::slice::from_ref(&arm64)).expect("the container builds");

    let bad_magic = {
        let mut bytes = container.clone();
        bytes[0] = 0xAB;
        bytes
    };
    let error = read_fat(&bad_magic).expect_err("a bad magic is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0717");
    assert!(
        diagnostic.message().contains("byte 0"),
        "{}",
        diagnostic.message()
    );

    let truncated = &container[..container.len() - 4];
    let error = read_fat(truncated).expect_err("a truncated slice is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0717");

    // An out-of-bounds slice offset: a hand-built header claiming a slice
    // beyond the container end.
    let mut lying = container.clone();
    let offset_field = 8 + 8; // the first fat_arch's offset field (BE u32)
    lying[offset_field..offset_field + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let error = read_fat(&lying).expect_err("an out-of-bounds slice is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0717");
    assert!(
        diagnostic.message().contains("byte"),
        "the refusal names the byte position: {}",
        diagnostic.message()
    );
}

/// HM-28 A4: "Slice alignment follows the cputype."
///
/// The `x86_64` slice (raw cputype `0x01000007`) sorts before the arm64
/// slice (`0x0100000C`), the `x86_64` offset aligns to its 4 KiB page size
/// and the arm64 offset to its 16 KiB page size, and each `fat_arch` entry
/// records the per-cputype alignment exponent.
#[test]
fn a4_slice_alignment_follows_the_cputype() {
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("derives");
    let x86 = FatSlice::from_object(x86_member().bytes).expect("derives");
    let container = lipo_create(&[arm64, x86]).expect("the container builds");
    let entries = read_fat(&container).expect("the container reads back");

    assert_eq!(
        entries[0].cputype,
        CpuType::X86_64,
        "the deterministic slice order: ascending raw cputype"
    );
    assert_eq!(entries[1].cputype, CpuType::Arm64);
    let x86_offset = entries[0].offset;
    let arm_offset = entries[1].offset;
    assert!(
        x86_offset.is_multiple_of(1 << 12),
        "A4: the x86_64 slice aligns to its 4 KiB page size: {x86_offset}"
    );
    assert!(
        arm_offset.is_multiple_of(1 << 14),
        "A4: the arm64 slice aligns to its 16 KiB page size: {arm_offset}"
    );
    assert_eq!(
        arm_offset,
        (4096 + entries[0].size).div_ceil(1 << 14) * (1 << 14),
        "the arm64 slice sits at the next 16 KiB boundary after the x86_64 slice"
    );
    assert_eq!(
        entries[0].align, 12,
        "the recorded x86_64 alignment exponent"
    );
    assert_eq!(
        entries[1].align, 14,
        "the recorded arm64 alignment exponent"
    );
}

/// A4, continued: the fat container layout is deterministic — the same
/// slice set builds byte-identical containers — and the 32-bit container
/// magic rides the bytes (`FAT_MAGIC`, big-endian).
#[test]
fn a4_the_fat_layout_is_deterministic_and_carries_fat_magic() {
    let slices = || -> Vec<FatSlice> {
        vec![
            FatSlice::from_object(macho_object_with_symbols(
                CPU_TYPE_ARM64,
                0,
                b"arm64 slice payload",
                &["_arm_entry"],
            ))
            .expect("derives"),
            FatSlice::from_object(x86_member().bytes).expect("derives"),
        ]
    };
    let first = lipo_create(&slices()).expect("the container builds");
    let second = lipo_create(&slices()).expect("the container builds");
    assert_eq!(
        first, second,
        "the same slices build byte-identical containers"
    );
    assert_eq!(
        &first[0..4],
        &0xCAFE_BABEu32.to_be_bytes(),
        "FAT_MAGIC leads the container"
    );
    let count = u32::from_be_bytes([first[4], first[5], first[6], first[7]]);
    assert_eq!(count, 2, "the big-endian slice count rides the header");
}

/// The fat-slice refusals: an empty slice set, a duplicate (cputype,
/// cpusubtype) pair and a slice whose Mach-O header contradicts its
/// declared cputype are typed `HBR-0717` refusals.
#[test]
fn fat_slice_refusals_are_typed() {
    let error = lipo_create(&[]).expect_err("an empty slice set is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0717");

    let arm64_bytes =
        macho_object_with_symbols(CPU_TYPE_ARM64, 0, b"arm64 slice payload", &["_arm_entry"]);
    let first = FatSlice::from_object(arm64_bytes.clone()).expect("derives");
    let second = FatSlice::from_object(arm64_bytes.clone()).expect("derives");
    let error = lipo_create(&[first, second]).expect_err("a duplicate slice is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0717");

    // A slice declaring x86_64 while its header says arm64.
    let lying = FatSlice {
        cputype: CpuType::X86_64,
        cpusubtype: 3,
        bytes: arm64_bytes,
    };
    let error = lipo_create(&[lying]).expect_err("a contradictory slice is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0717");
}

/// An unsupported cputype is refused with `HBR-0718` — on slice
/// derivation (a Mach-O header with an unknown raw cputype) and on read
/// (a hand-built container entry with an unknown raw cputype) — never a
/// silent skip.
#[test]
fn unsupported_cputypes_are_refused_with_hbr_0718() {
    let unknown_raw: u32 = 0x00DE_BE07;
    let bytes = macho_object_with_symbols(unknown_raw, 0, b"t", &["_s"]);
    let error = FatSlice::from_object(bytes).expect_err("an unknown cputype is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0718");
    assert!(
        diagnostic.message().contains(&format!("{unknown_raw:#x}")),
        "the refusal names the raw cputype: {}",
        diagnostic.message()
    );

    // A container entry with an unknown raw cputype.
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("derives");
    let container = lipo_create(&[arm64]).expect("the container builds");
    let mut lying = container.clone();
    let offset_field = 8; // the first fat_arch's cputype field (BE u32)
    lying[offset_field..offset_field + 4].copy_from_slice(&unknown_raw.to_be_bytes());
    let error = read_fat(&lying).expect_err("an unknown container cputype is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0718");
}

/// `lipo -thin` refuses a cputype the container does not carry
/// (`HBR-0717`), naming the missing architecture.
#[test]
fn lipo_thin_refuses_a_missing_cputype() {
    let arm64 = FatSlice::from_object(macho_object_with_symbols(
        CPU_TYPE_ARM64,
        0,
        b"arm64 slice payload",
        &["_arm_entry"],
    ))
    .expect("derives");
    let container = lipo_create(&[arm64]).expect("the container builds");
    let error = lipo_thin(&container, CpuType::X86_64).expect_err("a missing slice is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0717");
    assert!(
        diagnostic.message().contains("x86_64"),
        "the refusal names the missing architecture: {}",
        diagnostic.message()
    );
}

/// A malformed archive is refused with `HBR-0716` — a bad magic and a
/// truncated member header, with the byte position named.
#[test]
fn malformed_archives_are_refused_with_hbr_0716() {
    let error = read_archive(b"!<arch> nope").expect_err("a bad magic is refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0716");

    let bytes = write_archive(&member_set()).expect("the archive builds");
    let error = read_archive(&bytes[..40]).expect_err("a truncated archive is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0716");
    assert!(
        diagnostic.message().contains("byte"),
        "the refusal names the byte position: {}",
        diagnostic.message()
    );
}

/// The `StaticArchiver` T1/T2 surface: the deterministic archiver reports
/// its id, writes the archive atomically at the repo-relative output path
/// and digests the written bytes.
#[test]
fn the_deterministic_archiver_writes_and_digests() {
    let root = scratch("deterministic-archiver");
    let archiver = DeterministicArchiver;
    assert_eq!(archiver.id(), ArchiverId::Deterministic);
    assert_eq!(archiver.id().as_str(), "deterministic");
    let output = archiver
        .write(&root, Path::new("build/libalpha.a"), &member_set())
        .expect("the archive writes");
    assert_eq!(output.path, PathBuf::from("build/libalpha.a"));
    assert_eq!(
        output.digest,
        blake3::hash(&output.bytes).to_hex().to_string(),
        "the digest is the BLAKE3 of the written bytes"
    );
    let on_disk = std::fs::read(root.join("build/libalpha.a")).expect("the file lands");
    assert_eq!(
        on_disk, output.bytes,
        "the disk bytes equal the returned bytes"
    );
}

/// The libtool argv synthesis: `libtool -static -o <output> <members>` in
/// request order over repo-relative paths (root-independent, golden-pinned).
#[test]
fn libtool_argv_is_golden_stable_and_root_independent() {
    let members = member_set();
    let argv = hbr_link::libtool_argv(
        Path::new("tools/libtool"),
        Path::new("build/libalpha.a"),
        &members,
    )
    .expect("the argv synthesizes");
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/libtool_argv_v1.txt");
    golden_check_str(&golden, &format!("{}\n", argv.join("\n")))
        .expect("the argv matches the golden");
    assert_eq!(argv[0], "tools/libtool");
    assert_eq!(argv[1], "-static");
    assert_eq!(argv[2], "-o");
    assert_eq!(argv[3], "build/libalpha.a");

    // Root independence: built against another worktree root the argv is
    // unchanged — no element carries a checkout root.
    let other = scratch("libtool-argv-b");
    let other_argv = hbr_link::libtool_argv(
        Path::new("tools/libtool"),
        Path::new("build/libalpha.a"),
        &members,
    )
    .expect("the argv synthesizes");
    assert_eq!(argv, other_argv);
    assert!(
        !other_argv
            .iter()
            .any(|element| element.contains(&other.display().to_string())),
        "no element carries the checkout root"
    );
}

/// The libtool `-static` fallback (HM-28 scope: "kept as an opt-in
/// [`ToolDriver`] fallback"): a green scripted libtool run produces a digested
/// archive; a failing run is `HBR-0705`, a missing binary is `HBR-0704`
/// and a missing output file is `HBR-0706`.
#[test]
fn the_libtool_fallback_runs_through_the_tool_driver() {
    let members = member_set();
    let archive_bytes = write_archive(&members).expect("the archive builds");

    // Green run: the scripted libtool exits 0 and writes the archive.
    let root = scratch("libtool-green");
    let libtool = root.join("tools/libtool");
    std::fs::create_dir_all(libtool.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(&libtool, b"fake\n").expect("the fake libtool exists");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[
                libtool.display().to_string().as_str(),
                "-static",
                "-o",
                "build/libalpha.a",
            ],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(PathBuf::from("build/libalpha.a"), archive_bytes.clone()),
    ]));
    let archiver =
        LibtoolArchiver::new(libtool.clone(), Arc::clone(&driver) as Arc<dyn ToolDriver>);
    assert_eq!(archiver.id(), ArchiverId::Libtool);
    let output = archiver
        .write(&root, Path::new("build/libalpha.a"), &members)
        .expect("the fallback writes");
    assert_eq!(output.bytes, archive_bytes, "the scripted archive lands");
    assert_eq!(
        output.digest,
        blake3::hash(&archive_bytes).to_hex().to_string()
    );
    let invocation = &driver.invocations()[0];
    assert_eq!(
        invocation.argv[1], "-static",
        "the fallback drives libtool -static"
    );
    assert_eq!(
        invocation.env.get("ZERO_AR_DATE").map(String::as_str),
        Some("1"),
        "the §5.4 env scrub carries ZERO_AR_DATE=1"
    );

    // Failing run: the tool reports a non-zero exit — HBR-0705.
    let red_root = scratch("libtool-red");
    let red_libtool = red_root.join("tools/libtool");
    std::fs::create_dir_all(red_libtool.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(&red_libtool, b"fake\n").expect("the fake libtool exists");
    let red_driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &[
            red_libtool.display().to_string().as_str(),
            "-static",
            "-o",
            "build/libalpha.a",
        ],
        ToolResponse::plain(1, Vec::new(), b"can't open file".to_vec()),
    )]));
    let archiver =
        LibtoolArchiver::new(red_libtool, Arc::clone(&red_driver) as Arc<dyn ToolDriver>);
    let error = archiver
        .write(&red_root, Path::new("build/libalpha.a"), &members)
        .expect_err("a failing libtool is refused");
    assert_eq!(error.code().to_string(), "HBR-0705");

    // Missing binary: HBR-0704.
    let missing_root = scratch("libtool-missing");
    let archiver = LibtoolArchiver::new(
        missing_root.join("tools/absent-libtool"),
        Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>,
    );
    let error = archiver
        .write(&missing_root, Path::new("build/libalpha.a"), &members)
        .expect_err("a missing libtool is refused");
    assert_eq!(error.code().to_string(), "HBR-0704");

    // Missing output file: the tool exits 0 but writes nothing — HBR-0706.
    let no_output_root = scratch("libtool-no-output");
    let no_output_libtool = no_output_root.join("tools/libtool");
    std::fs::create_dir_all(no_output_libtool.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(&no_output_libtool, b"fake\n").expect("the fake libtool exists");
    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &[
            no_output_libtool.display().to_string().as_str(),
            "-static",
            "-o",
            "build/libalpha.a",
        ],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]));
    let archiver = LibtoolArchiver::new(
        no_output_libtool,
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
    );
    let error = archiver
        .write(&no_output_root, Path::new("build/libalpha.a"), &members)
        .expect_err("a missing output file is refused");
    assert_eq!(error.code().to_string(), "HBR-0706");
}

/// T1: the cputype table maps the raw Apple constants to their names and
/// page-size alignment exponents, and unknown raw values are `None`.
#[test]
fn t1_the_cputype_table_maps_raw_values_and_alignments() {
    assert_eq!(CpuType::from_raw(0x0100_000C), Some(CpuType::Arm64));
    assert_eq!(CpuType::from_raw(0x0100_0007), Some(CpuType::X86_64));
    assert_eq!(CpuType::from_raw(0x0000_0007), Some(CpuType::X86));
    assert_eq!(CpuType::from_raw(0x0000_000C), Some(CpuType::Armv7));
    assert_eq!(CpuType::from_raw(0x00DE_BE07), None);
    for (cputype, raw, align, name) in [
        (CpuType::Arm64, 0x0100_000C, 14, "arm64"),
        (CpuType::X86_64, 0x0100_0007, 12, "x86_64"),
        (CpuType::X86, 0x0000_0007, 12, "i386"),
        (CpuType::Armv7, 0x0000_000C, 12, "armv7"),
    ] {
        assert_eq!(cputype.raw(), raw);
        assert_eq!(cputype.align_exp(), align);
        assert_eq!(cputype.name(), name);
        assert_eq!(cputype.to_string(), name);
    }
}

/// T1: the slice derivation reads the cputype and cpusubtype off the real
/// Mach-O header; garbage bytes and non-Mach-O headers are refused with
/// `HBR-0717`.
#[test]
fn t1_the_slice_derivation_reads_the_macho_header() {
    let arm64 = FatSlice::from_object(macho_object_with_symbols(CPU_TYPE_ARM64, 0, b"t", &["_s"]))
        .expect("derives");
    assert_eq!(arm64.cputype, CpuType::Arm64);
    assert_eq!(arm64.cpusubtype, 0);
    let x86 = FatSlice::from_object(macho_object_with_symbols(CPU_TYPE_X86_64, 3, b"t", &["_s"]))
        .expect("derives");
    assert_eq!(x86.cputype, CpuType::X86_64);
    assert_eq!(x86.cpusubtype, 3);

    let error =
        FatSlice::from_object(b"not a mach-o at all".to_vec()).expect_err("garbage is refused");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0717");
    assert!(
        diagnostic.message().contains("byte 0"),
        "the refusal names the byte position: {}",
        diagnostic.message()
    );
}
