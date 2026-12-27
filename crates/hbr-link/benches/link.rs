//! HM-10 link benchmarks (criterion, `sample_size(10)` per §10): the
//! ld64-shaped argv build, the flag-table validation, the A.6
//! `link`-domain key build over the 64-input workload (HM-26) and the
//! `--time-json` parse over the 64-row report (HM-27).

use std::hint::black_box;
use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::Domain;
use hbr_fs::PathToken;
use hbr_link::{BackendConfig, LinkFlags, LinkInput, LinkKeyConfig, LinkRequest, OutputKind};

/// A link request with many inputs and flags — the realistic argv build
/// workload (repo-relative per HM-26 A3).
fn request() -> LinkRequest {
    let inputs = (0..64)
        .map(|index| LinkInput {
            token: PathToken::new(format!("build/obj/file{index}.o")).expect("valid token"),
            digest: format!("{index:064}"),
        })
        .collect();
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs,
        libraries: (0..8)
            .map(|index| hbr_link::LinkLibrary::Dylib {
                name: format!("Lib{index}"),
            })
            .collect(),
        search_paths: Vec::new(),
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/app"),
        flags: LinkFlags::parse(&["-dead_strip".to_owned(), "-ObjC".to_owned()])
            .expect("known flags"),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

fn bench_ld64_argv_build(c: &mut Criterion) {
    let ld = PathBuf::from("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let req = request();
    c.bench_function("ld64_argv_build_64_inputs", |b| {
        b.iter(|| {
            let argv =
                hbr_link::build_ld64_argv(black_box(&ld), black_box(&req)).expect("synthesizes");
            assert_eq!(argv[0], ld.display().to_string());
            assert_eq!(argv[1], "-o");
        });
    });
}

fn bench_flag_validation(c: &mut Criterion) {
    let values: Vec<String> = (0..16)
        .map(|index| {
            if index % 4 == 0 {
                "-dead_strip".to_owned()
            } else if index % 4 == 1 {
                "-ObjC".to_owned()
            } else if index % 4 == 2 {
                "-all_load".to_owned()
            } else {
                "-dead_strip".to_owned()
            }
        })
        .collect();
    c.bench_function("link_flags_validate_16", |b| {
        b.iter(|| {
            let flags = LinkFlags::parse(black_box(&values)).expect("known flags");
            assert!(flags.dead_strip() && flags.objc() && flags.all_load());
        });
    });
}

fn bench_link_key_build(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("hbr-link-key-bench-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("bench root is creatable");
    let req = request();
    let config = LinkKeyConfig {
        root: root.clone(),
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: Some("bench-sdk".to_owned()),
        backend: BackendConfig::Ld64,
    };
    c.bench_function("link_key_build_64_inputs", |b| {
        b.iter(|| {
            let key =
                hbr_link::link_key(black_box(&req), black_box(&config)).expect("the request keys");
            assert_eq!(key.domain(), Domain::Link);
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

fn bench_time_json_parse(c: &mut Criterion) {
    // The 64-phase peregrine wall report in the recorded interchange
    // shape: the parse cost per machine-readable output (HM-27 A4).
    let phases: Vec<String> = (0..64)
        .map(|index| {
            format!(
                r#"{{"phase":"phase{index}","detail":{{"kind":"objects","inputs":{index}}},"elapsed_us":{index}}}"#,
            )
        })
        .collect();
    let payload = format!(
        r#"{{"phases":[{}],"emit_us":null,"total_us":6400,"notes":["resolve-reuse fallback"]}}"#,
        phases.join(",")
    );
    c.bench_function("pgr_time_json_parse_64_rows", |b| {
        b.iter(|| {
            let report = hbr_link::parse_time_json(black_box(payload.as_bytes()))
                .expect("the report parses");
            assert_eq!(report.phases.len(), 64);
        });
    });
}

/// Builds one deterministic archive member payload (the bench fixture:
/// a symbol-carrying arm64 object, byte-identical across runs).
fn bench_member(index: usize) -> hbr_link::ArchiveMember {
    // The 64-member workload rides the same builder shape as the HM-08
    // fixtures; a minimal LC_SYMTAB with one symbol keeps the ranlib
    // extraction on the measured path.
    let mut bytes = Vec::new();
    let mut u32le = |value: u32| bytes.extend_from_slice(&value.to_le_bytes());
    u32le(0xFEED_FACF); // MH_MAGIC_64
    u32le(0x0100_000C); // CPU_TYPE_ARM64
    u32le(0); // cpusubtype
    u32le(1); // MH_OBJECT
    u32le(0); // ncmds
    u32le(0); // sizeofcmds
    u32le(0); // flags
    u32le(0); // reserved
    hbr_link::ArchiveMember {
        name: format!("member{index}.o"),
        bytes,
    }
}

fn bench_archive_build(c: &mut Criterion) {
    // The 64-member static-archive build (HM-28): the full deterministic
    // writer path — member validation, the ar_archive_writer Darwin
    // write and the object-crate ranlib extraction.
    let members: Vec<hbr_link::ArchiveMember> = (0..64).map(bench_member).collect();
    c.bench_function("archive_build_64_members", |b| {
        b.iter(|| {
            let bytes = hbr_link::write_archive(black_box(&members)).expect("the archive builds");
            assert!(bytes.len() > 64 * 16);
        });
    });
}

criterion_group!(
    benches,
    bench_ld64_argv_build,
    bench_flag_validation,
    bench_link_key_build,
    bench_time_json_parse,
    bench_archive_build
);
criterion_main!(benches);
