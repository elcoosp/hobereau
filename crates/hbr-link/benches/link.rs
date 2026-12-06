//! HM-10 link benchmarks (criterion, `sample_size(10)` per §10): the
//! ld64-shaped argv build and the flag-table validation.

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_fs::PathToken;
use hbr_link::{LinkFlags, LinkInput, LinkRequest, OutputKind};

/// A link request with many inputs and flags — the realistic argv build
/// workload.
fn request(root: &Path) -> LinkRequest {
    let inputs = (0..64)
        .map(|index| LinkInput {
            token: PathToken::new(format!("build/obj/file{index}.o")).expect("valid token"),
            digest: format!("{index:064}"),
        })
        .collect();
    LinkRequest {
        output_kind: OutputKind::Execute,
        inputs,
        libraries: (0..8).map(|index| format!("-lLib{index}")).collect(),
        sdk_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        output: root.join("build/bin/app"),
        flags: LinkFlags::parse(&["-dead_strip".to_owned(), "-ObjC".to_owned()])
            .expect("known flags"),
    }
}

fn bench_ld64_argv_build(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("hbr-link-bench-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("bench root is creatable");
    let ld = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let req = request(&root);
    c.bench_function("ld64_argv_build_64_inputs", |b| {
        b.iter(|| {
            let argv = hbr_link::build_ld64_argv(black_box(&ld), black_box(&req), black_box(&root));
            assert_eq!(argv[0], ld.display().to_string());
            assert_eq!(argv[1], "-o");
        });
    });
    let _ = std::fs::remove_dir_all(&root);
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
            assert_eq!(flags.flags().len(), 16);
        });
    });
}

criterion_group!(benches, bench_ld64_argv_build, bench_flag_validation);
criterion_main!(benches);
