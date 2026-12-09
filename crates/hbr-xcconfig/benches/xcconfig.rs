//! HM-34 benchmarks (criterion, `sample_size(10)` per §10): the xcconfig
//! parse and the lowering onto a settings stack. No performance budget is
//! named by the milestone; the bench records the cost of the hot
//! import-side operation (parse + lower of a project-level file with an
//! include chain).

use std::fmt::Write;
use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_model::{Platform, SettingsContext, SettingsStack};
use hbr_xcconfig::{LoadOptions, load_file, lower_into, parse_str};

/// A representative project-level file: 60 assignments, some conditional,
/// an include chain of two files (the `CocoaPods` shape the lowering is
/// built for).
fn root_content() -> String {
    let mut content = String::from("#include \"pod-a\"\n#include \"pod-b\"\n");
    for index in 0..60_u32 {
        if index % 6 == 0 {
            let _ = writeln!(content, "FLAG_{index}[arch=arm64] = $(inherited) -a{index}");
        } else {
            let _ = writeln!(content, "FLAG_{index} = $(inherited) -v{index}");
        }
    }
    content
}

fn pod_content(tag: &str) -> String {
    let mut content = String::new();
    for index in 0..20_u32 {
        let _ = writeln!(content, "FLAG_{index} = -{tag}{index}");
    }
    content
}

/// Writes the bench fixture into a process-unique temporary directory and
/// returns its root path.
fn fixture() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-xcconfig-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("bench fixture dir creates");
    std::fs::write(dir.join("root.xcconfig"), root_content()).expect("root writes");
    std::fs::write(dir.join("pod-a.xcconfig"), pod_content("a")).expect("pod-a writes");
    std::fs::write(dir.join("pod-b.xcconfig"), pod_content("b")).expect("pod-b writes");
    dir.join("root.xcconfig")
}

fn bench_parse_str(criterion: &mut Criterion) {
    let content = root_content();
    criterion.bench_function("xcconfig_parse_root_60_assignments", |baster| {
        baster.iter(|| parse_str(black_box(&content), black_box("root.xcconfig")));
    });
}

fn bench_load_and_lower(criterion: &mut Criterion) {
    let root = fixture();
    criterion.bench_function("xcconfig_load_chain_and_lower_101_layers", |baster| {
        baster.iter(|| {
            let document = load_file(black_box(&root), black_box(&LoadOptions::default()))
                .expect("the bench fixture loads");
            let mut stack = SettingsStack::new();
            lower_into(black_box(&document), &mut stack, "project-xcconfig");
            stack
        });
    });
}

fn bench_resolve_through_lowered_layers(criterion: &mut Criterion) {
    let root = fixture();
    let document = load_file(&root, &LoadOptions::default()).expect("the bench fixture loads");
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "project-xcconfig");
    let context = SettingsContext::new("App", "App", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64");
    criterion.bench_function("xcconfig_resolve_flag_59_over_101_layers", |baster| {
        baster.iter(|| {
            stack
                .resolve_for(black_box("FLAG_59"), black_box(&context))
                .expect("expands")
        });
    });
    let _ = Path::new(&root).parent().map(std::fs::remove_dir_all);
}

criterion_group!(
    benches,
    bench_parse_str,
    bench_load_and_lower,
    bench_resolve_through_lowered_layers
);
criterion_main!(benches);
