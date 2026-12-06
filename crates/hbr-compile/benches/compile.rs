//! HM-09 compile benchmarks (criterion, `sample_size(10)` per §10): the
//! `.d` normalization loop, the scan-graph parse and waves, and the
//! clang-unit key build (digest + preimage hashing).

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_compile::{ClangUnit, clang_action, normalize_depfile, parse_scan_dependencies};
use hbr_fixtures::FakeDriver;
use hbr_graph::Action as _;

fn bench_depfile(c: &mut Criterion) {
    // A realistic clang dep file: one TU with 200 dependencies across
    // several directories, wrapped over continuation lines.
    let mut text = String::from("build/app/main.o: \\\n");
    for index in 0..200 {
        let dir = format!("Sources/Group{}", index % 10);
        let _ = writeln!(text, "  {dir}/File{index}.h \\");
    }
    text.push_str("  Sources/App/main.c\n");
    let root = Path::new("/bench-root");
    c.bench_function("normalize_depfile_200_deps", |b| {
        b.iter(|| {
            let tokens = normalize_depfile(black_box(&text), black_box(root))
                .expect("bench dep file normalizes");
            assert_eq!(tokens.len(), 201);
        });
    });
}

fn bench_scan_parse_and_waves(c: &mut Criterion) {
    let mut json = String::from(r#"{"modules": ["#);
    for index in 0..10u32 {
        let dep = if index > 0 {
            format!(r#""mod{}""#, index - 1)
        } else {
            String::new()
        };
        let _ = write!(
            json,
            r#"{{"name": "mod{index}", "sourceFiles": ["Sources/mod{index}/a.swift", "Sources/mod{index}/b.swift"], "dependsOn": [{dep}]}}"#
        );
        if index < 9 {
            json.push(',');
        }
    }
    json.push_str("]}");
    c.bench_function("parse_scan_dependencies_10_modules", |b| {
        b.iter(|| {
            let graph = parse_scan_dependencies(black_box(&json)).expect("bench scan JSON parses");
            let waves = graph.waves().expect("bench graph waves");
            assert_eq!(waves.len(), 10);
        });
    });
}

fn bench_clang_key_build(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("hbr-compile-bench-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Sources/App")).expect("bench root is creatable");
    std::fs::write(
        root.join("Sources/App/main.c"),
        b"int main(void) { return 0; }\n",
    )
    .expect("bench source is writable");
    let config = hbr_compile::CompileConfig {
        root: root.clone(),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: Some("bench-sdk".to_owned()),
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
    };
    let unit = ClangUnit {
        module_name: "app".to_owned(),
        source: "Sources/App/main.c".to_owned(),
        headers: (0..8).map(|i| format!("Sources/App/h{i}.h")).collect(),
        out_object: "build/app/main.o".to_owned(),
        dep_file: "build/app/main.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
    };
    for index in 0..8 {
        std::fs::write(
            root.join(format!("Sources/App/h{index}.h")),
            format!("// header {index}\n"),
        )
        .expect("bench header is writable");
    }
    c.bench_function("clang_action_key_build", |b| {
        b.iter(|| {
            let action =
                clang_action(black_box(&config), black_box(&unit)).expect("bench unit builds");
            assert!(action.key().to_string().starts_with("hbr:v1:clang:"));
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

criterion_group!(
    benches,
    bench_depfile,
    bench_scan_parse_and_waves,
    bench_clang_key_build
);
criterion_main!(benches);
