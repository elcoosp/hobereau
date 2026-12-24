//! HM-09 compile benchmarks (criterion, `sample_size(10)` per §10): the
//! `.d` normalization loop, the scan-graph parse and waves, and the
//! clang-unit key build (digest + preimage hashing).

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_compile::{
    ClangUnit, SwiftUnit, clang_action, clang_compile_argv, normalize_depfile,
    parse_scan_dependencies, swiftc_action,
};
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
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: Some("bench-sdk".to_owned()),
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
    };
    let unit = ClangUnit {
        module_name: "app".to_owned(),
        source: "Sources/App/main.c".to_owned(),
        headers: (0..8).map(|i| format!("Sources/App/h{i}.h")).collect(),
        settings: std::collections::BTreeMap::new(),
        pch: None,
        out_object: "build/app/main.o".to_owned(),
        dep_file: "build/app/main.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        modules: Vec::new(),

        swift_header: None,
        overlay: None,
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

/// The HM-24 argv synthesis over a settings-rich plan (pure flag mapping,
/// no I/O).
fn bench_clang_argv_synthesis(c: &mut Criterion) {
    let settings = std::collections::BTreeMap::from([
        (
            "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
            "A=1 B=2 C=3".to_owned(),
        ),
        (
            "HEADER_SEARCH_PATHS".to_owned(),
            "include/a include/b include/c".to_owned(),
        ),
        (
            "OTHER_CFLAGS".to_owned(),
            "-fno-exceptions -fno-rtti".to_owned(),
        ),
        ("C_LANGUAGE_STANDARD".to_owned(), "gnu17".to_owned()),
        ("CLANG_ENABLE_MODULES".to_owned(), "YES".to_owned()),
        ("GCC_OPTIMIZATION_LEVEL".to_owned(), "2".to_owned()),
        (
            "GCC_GENERATE_DEBUGGING_SYMBOLS".to_owned(),
            "YES".to_owned(),
        ),
    ]);
    c.bench_function("clang_compile_argv_synthesis", |b| {
        b.iter(|| {
            let argv = clang_compile_argv(
                black_box(Path::new("/bench-root")),
                Some(black_box(Path::new("/bench-sdk"))),
                hbr_compile::ClangCompilePlan {
                    language: "c",
                    source: "Sources/App/main.c",
                    output: "build/app/main.o",
                    dep_file: "build/app/main.d",
                    triple: &format!("arm64-apple-macos{}", "13.0"),
                    arch: "arm64",
                    min_os: "13.0",
                    settings: black_box(&settings),
                    pch: None,
                    module_files: &[],

                    framework_dirs: &[],
                    overlay: None,
                    swift_header: None,
                    link_backend: hbr_compile::LinkBackend::Ld64,
                },
            )
            .expect("argv synthesizes");
            assert!(argv.len() > 20);
        });
    });
}

/// The HM-25 swift module action over an eight-source module (digest +
/// preimage hashing across every source), no I/O beyond the source writes
/// the harness performs once.
fn bench_swift_key_build(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("hbr-compile-bench-swift-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Sources/App")).expect("bench root is creatable");
    let sources: Vec<String> = (0..8)
        .map(|index| format!("Sources/App/File{index}.swift"))
        .collect();
    for (index, source) in sources.iter().enumerate() {
        std::fs::write(root.join(source), format!("let value{index} = {index}\n"))
            .expect("bench source is writable");
    }
    let config = hbr_compile::CompileConfig {
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: Some("bench-sdk".to_owned()),
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
    };
    let unit = SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "App".to_owned(),
        sources: sources.clone(),
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: std::collections::BTreeMap::from([
            ("SWIFT_VERSION".to_owned(), "6.0".to_owned()),
            ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
        ]),
        parse_as_library: true,
        num_threads: None,
        module_inputs: Vec::new(),

        bridging_header: None,
        overlay: None,
        macro_plugins: Vec::new(),
        swift_module_deps: Vec::new(),
    };
    c.bench_function("swiftc_action_key_build", |b| {
        b.iter(|| {
            let action =
                swiftc_action(black_box(&config), black_box(&unit)).expect("bench unit builds");
            assert!(action.key().to_string().starts_with("hbr:v1:swiftc:"));
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

/// The HM-42 bench: the REAL scan schema (kind-id pairs over the plan's
/// five module kinds) with 25 modules chained in a linear dependency graph
/// — the parse + waves band the module table rides at plan time.
fn bench_real_schema_scan_parse_and_waves(c: &mut Criterion) {
    let mut json = String::from("{\"mainModuleName\": \"bench\", \"modules\": [");
    for index in 0..25u32 {
        let dep = if index > 0 {
            format!(r#"{{ "swift": "mod{}" }}"#, index - 1)
        } else {
            String::new()
        };
        let _ = write!(
            json,
            r#"{{ "swift": "mod{index}" }},
{{ "modulePath": "build/mod{index}/mod{index}.swiftmodule", "sourceFiles": ["Sources/mod{index}/a.swift", "Sources/mod{index}/b.swift"], "directDependencies": [{dep}], "details": {{ "swift": {{}} }} }}"#
        );
        if index < 24 {
            json.push(',');
        }
    }
    json.push_str("]}");
    c.bench_function("parse_scan_dependencies_real_schema_25_modules", |b| {
        b.iter(|| {
            let graph = parse_scan_dependencies(black_box(&json)).expect("bench scan JSON parses");
            let waves = graph.waves().expect("bench graph waves");
            assert_eq!(waves.len(), 25);
        });
    });
}

criterion_group!(
    benches,
    bench_depfile,
    bench_scan_parse_and_waves,
    bench_real_schema_scan_parse_and_waves,
    bench_clang_key_build,
    bench_clang_argv_synthesis,
    bench_swift_key_build
);
criterion_main!(benches);
