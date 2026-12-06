//! HM-05 fixture benchmarks (criterion, `sample_size(10)` per §10).

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_fixtures::{
    FakeDriver, OsValue, PbxprojDoc, PlistValue, ScriptStep, ToolDriver, ToolRequest, ToolResponse,
    macho_object, thin_archive,
};

fn bench_builders(c: &mut Criterion) {
    let mut group = c.benchmark_group("fixtures_builders");
    group.sample_size(10);
    let text = b"deterministic __text payload used by the bench".to_vec();
    let members = vec![
        ("App.o".to_string(), b"object one".to_vec()),
        ("foo.o".to_string(), b"object two".to_vec()),
    ];

    group.bench_function("macho_object", |b| {
        b.iter(|| macho_object(black_box(&text)).expect("builds"));
    });
    group.bench_function("thin_archive", |b| {
        b.iter(|| thin_archive(black_box(&members)).expect("builds"));
    });
    group.finish();
}

fn bench_documents(c: &mut Criterion) {
    let mut group = c.benchmark_group("fixtures_documents");
    group.sample_size(10);
    let plist = PlistValue::dict([
        (
            "CFBundleIdentifier",
            PlistValue::String("io.hobereau.hello".into()),
        ),
        ("CFBundleName", PlistValue::String("Hello".into())),
        ("LSMinimumSystemVersion", PlistValue::String("13.0".into())),
        (
            "Settings",
            PlistValue::dict([
                ("Debug", PlistValue::Boolean(true)),
                ("Level", PlistValue::Integer(2)),
            ]),
        ),
    ]);
    let pbxproj = PbxprojDoc::from_entries(vec![
        (
            "1A00000000000000000000AA",
            OsValue::dict([
                ("isa", OsValue::str("PBXBuildFile")),
                ("fileRef", OsValue::str("1A00000000000000000000BB")),
            ]),
        ),
        (
            "1A00000000000000000000BB",
            OsValue::dict([
                ("isa", OsValue::str("PBXFileReference")),
                ("path", OsValue::str("src/main.swift")),
            ]),
        ),
    ])
    .expect("fixture builds");

    group.bench_function("plist_xml", |b| {
        b.iter(|| plist.to_xml().expect("serializes"));
    });
    group.bench_function("pbxproj_text", |b| {
        b.iter(|| pbxproj.to_text().expect("serializes"));
    });
    group.finish();
}

fn bench_fake_driver(c: &mut Criterion) {
    let mut group = c.benchmark_group("fixtures_driver");
    group.sample_size(10);
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse {
                exit: 0,
                stdout: b"Compiling App\n".to_vec(),
                stderr: Vec::new(),

                ..Default::default()
            },
        )
        .creates("build/App.o", b"fake swift object bytes"),
    ]);
    let cwd = Path::new("/tmp/hbr-fixtures-bench");
    let request = ToolRequest {
        argv: ["swiftc", "-module-name", "App", "src/main.swift"]
            .iter()
            .map(ToString::to_string)
            .collect(),
        env: [("LANG".to_string(), "C".to_string())]
            .into_iter()
            .collect(),
        cwd: cwd.to_path_buf(),

        ..Default::default()
    };

    group.bench_function("matched_dispatch", |b| {
        b.iter(|| {
            let _ = ToolDriver::run(&driver, black_box(&request));
        });
    });
    group.finish();
}

criterion_group!(benches, bench_builders, bench_documents, bench_fake_driver);
criterion_main!(benches);
