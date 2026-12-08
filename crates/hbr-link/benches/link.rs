//! HM-10 link benchmarks (criterion, `sample_size(10)` per §10): the
//! ld64-shaped argv build, the flag-table validation and — HM-26 — the
//! A.6 `link`-domain key build over the 64-input workload.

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

criterion_group!(
    benches,
    bench_ld64_argv_build,
    bench_flag_validation,
    bench_link_key_build
);
criterion_main!(benches);
