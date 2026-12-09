//! HM-35 benchmarks (criterion, `sample_size(10)` per §A.12). The
//! milestone's performance budget: "Parse a 5 MB pbxproj: record baseline
//! (intent well under 100 ms)". The generated document is the realistic
//! importer workload (native targets, sources phases, build files,
//! configuration lists); the benches cover the lossless parse (the new
//! primary path), the AST view derivation, the lossless re-render, the
//! v1-compatibility AST entry point, and the full model lowering.
//!
//! HM-36 adds the object-graph lowering to the same budget: the v2
//! `import_project` walk (graph index, group-ancestry and sourceTree
//! resolution, configuration merge, dependency lowering) over the same
//! 5 MB band, plus the synchronized-folder enumeration over a real
//! directory (A2's disk-backed seam).

use std::fmt::Write as _;

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};

use hbr_pbxproj::{
    ParseLimits, SyncExceptions, enumerate, import_project_str, import_targets, parse,
    parse_document,
};

/// Builds a deterministic `pbxproj` document with `targets` native targets,
/// each carrying a sources phase with `files_per_target` build files and a
/// two-config settings list — the realistic importer workload. Comments
/// and mixed quoting are included so the CST shapes stay representative.
fn fixture_doc(targets: usize, files_per_target: usize) -> String {
    let mut out = String::from(
        "// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n\tobjectVersion = \"56\";\n\tobjects = {\n",
    );
    for target in 0..targets {
        let _ = writeln!(out, "\t\tT{target:022} = {{");
        let _ = writeln!(out, "\t\t\tisa = PBXNativeTarget;");
        let _ = writeln!(out, "\t\t\tname = \"Target{target}\";");
        let _ = writeln!(
            out,
            "\t\t\tproductType = \"com.apple.product-type.library.static\";"
        );
        let _ = writeln!(out, "\t\t\tbuildConfigurationList = CL{target:022};");
        let _ = writeln!(out, "\t\t\tbuildPhases = ( S{target:022}, );");
        let _ = writeln!(out, "\t\t}};");
        let _ = writeln!(
            out,
            "\t\tS{target:022} = {{ isa = PBXSourcesBuildPhase; files = ( {} ); }};",
            (0..files_per_target)
                .map(|file| format!("B{target:020}{file:02}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for file in 0..files_per_target {
            let _ = writeln!(
                out,
                "\t\tB{target:020}{file:02} = {{ isa = PBXBuildFile; fileRef = F{target:020}{file:02}; }};"
            );
            let _ = writeln!(
                out,
                "\t\t/* path comment */ F{target:020}{file:02} = {{ isa = PBXFileReference; path = \"src/t{target}/f{file}.swift\"; }};"
            );
        }
        let _ = writeln!(
            out,
            "\t\tCL{target:022} = {{ isa = XCConfigurationList; buildConfigurations = ( C{target:022}, ); }};"
        );
        let _ = writeln!(
            out,
            "\t\tC{target:022} = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = \"13.0\"; }}; }};"
        );
    }
    out.push_str("\t};\n}\n");
    out
}

/// The ~5 MB benchmark document (the HM-35 budget's size): 2150 targets ×
/// 8 files per target lands in the 4.5-5.5 MB band; the bench asserts the
/// band so a generator change cannot silently shrink the workload.
fn five_mb_doc() -> String {
    let doc = fixture_doc(2150, 8);
    assert!(
        (4_500_000..=5_500_000).contains(&doc.len()),
        "the benchmark document must be ~5 MB, got {} bytes",
        doc.len()
    );
    doc
}

fn bench_parse_cst(c: &mut Criterion) {
    let doc = five_mb_doc();
    let mut group = c.benchmark_group("pbxproj_parse");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("parse_cst_5mb", |b| {
        b.iter(|| {
            let cst =
                parse(black_box(&doc), "bench.pbxproj", &ParseLimits::default()).expect("parses");
            black_box(&cst);
        });
    });
    group.finish();
}

fn bench_to_ast(c: &mut Criterion) {
    let doc = five_mb_doc();
    let cst = parse(&doc, "bench.pbxproj", &ParseLimits::default()).expect("parses");
    let mut group = c.benchmark_group("pbxproj_parse");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("to_ast_5mb", |b| {
        b.iter(|| {
            black_box(cst.to_ast());
        });
    });
    group.finish();
}

fn bench_print_cst(c: &mut Criterion) {
    let doc = five_mb_doc();
    let cst = parse(&doc, "bench.pbxproj", &ParseLimits::default()).expect("parses");
    let mut group = c.benchmark_group("pbxproj_parse");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("print_cst_5mb", |b| {
        b.iter(|| {
            black_box(cst.print());
        });
    });
    group.finish();
}

fn bench_parse_document_compat(c: &mut Criterion) {
    let doc = five_mb_doc();
    let mut group = c.benchmark_group("pbxproj_parse");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("parse_document_ast_5mb", |b| {
        b.iter(|| {
            let _ast = parse_document(black_box(&doc)).expect("parses");
        });
    });
    group.finish();
}

fn bench_import_targets(c: &mut Criterion) {
    let doc = five_mb_doc();
    let mut group = c.benchmark_group("pbxproj_import");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("import_targets_5mb", |b| {
        b.iter(|| {
            let _targets = import_targets(black_box(&doc)).expect("lowers");
        });
    });
    group.finish();
}

/// Builds a deterministic `pbxproj` PROJECT document (HM-36 workload): a
/// `PBXProject` with a main group, per-target configuration lists, sources
/// phases and 24-hex object ids — the shape the v2 object-graph lowering
/// consumes. Same sizes as the HM-35 fixture (2150 targets x 8 files) so
/// the lowering bench rides the same ~5 MB band.
fn fixture_project_doc(targets: usize, files_per_target: usize) -> String {
    // 24-hex ids: a two-hex-digit kind prefix plus 22 zero-padded hex
    // digits ("1A" + 22 = 24; every object kind gets its own prefix).
    let id = |kind: &str, t: usize, f: usize| format!("{kind}{t:020X}{f:02X}");
    let mut out = String::from(
        "// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n\tobjectVersion = \"77\";\n\tclasses = ();\n\tobjects = {\n",
    );
    let _ = writeln!(
        out,
        "\t\t{} = {{ isa = PBXProject; name = \"Bench\"; mainGroup = {}; buildConfigurationList = {}; }};",
        id("1A", 0, 0),
        id("1B", 0, 0),
        id("1C", 0, 0)
    );
    let _ = writeln!(
        out,
        "\t\t{} = {{ isa = XCConfigurationList; buildConfigurations = ( {} ); }};",
        id("1C", 0, 0),
        id("1D", 0, 0)
    );
    let _ = writeln!(
        out,
        "\t\t{} = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = \"13.0\"; }}; }};",
        id("1D", 0, 0)
    );
    let _ = writeln!(
        out,
        "\t\t{} = {{ isa = PBXGroup; children = (); sourceTree = \"<group>\"; }};",
        id("1B", 0, 0)
    );
    for target in 0..targets {
        let _ = writeln!(
            out,
            "\t\t{} = {{ isa = PBXNativeTarget; name = \"Target{target}\"; productType = \"com.apple.product-type.library.static\"; buildConfigurationList = {}; buildPhases = ( {} ); }};",
            id("2A", target, 0),
            id("2C", target, 0),
            id("2B", target, 0)
        );
        let _ = writeln!(
            out,
            "\t\t{} = {{ isa = PBXSourcesBuildPhase; files = ( {} ); }};",
            id("2B", target, 0),
            (0..files_per_target)
                .map(|file| id("3A", target, file))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for file in 0..files_per_target {
            let _ = writeln!(
                out,
                "\t\t{} = {{ isa = PBXBuildFile; fileRef = {}; }};",
                id("3A", target, file),
                id("3B", target, file)
            );
            let _ = writeln!(
                out,
                "\t\t/* path comment */ {} = {{ isa = PBXFileReference; path = \"src/t{target}/f{file}.swift\"; }};",
                id("3B", target, file)
            );
        }
        let _ = writeln!(
            out,
            "\t\t{} = {{ isa = XCConfigurationList; buildConfigurations = ( {} ); }};",
            id("2C", target, 0),
            id("2D", target, 0)
        );
        let _ = writeln!(
            out,
            "\t\t{} = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = \"13.0\"; }}; }};",
            id("2D", target, 0)
        );
    }
    out.push_str("\t};\n}\n");
    out
}

fn bench_import_project(c: &mut Criterion) {
    let doc = fixture_project_doc(2150, 8);
    assert!(
        (4_500_000..=5_500_000).contains(&doc.len()),
        "the benchmark project document must be ~5 MB, got {} bytes",
        doc.len()
    );
    let mut group = c.benchmark_group("pbxproj_import");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(doc.len() as u64));
    group.bench_function("import_project_graph_5mb", |b| {
        b.iter(|| {
            let _project = import_project_str(black_box(&doc)).expect("lowers");
        });
    });
    group.finish();
}

/// The synchronized-folder enumeration budget (A2): a real directory with
/// 2000 files across 40 subdirectories, one exception carve-out — the
/// disk-backed seam the import rides.
fn bench_sync_enumerate(c: &mut Criterion) {
    let root = std::env::temp_dir().join(format!("hbr-pbxproj-bench-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in 0..40 {
        let dir = root.join(format!("dir{dir:02}"));
        std::fs::create_dir_all(&dir).expect("bench tree");
        for file in 0..50 {
            std::fs::write(dir.join(format!("f{file:02}.swift")), "//").expect("bench file");
        }
    }
    std::fs::write(root.join("Info.plist"), "{}").expect("bench exception file");
    let exceptions = SyncExceptions {
        files: std::collections::BTreeSet::from(["Info.plist".to_owned()]),
        folders: std::collections::BTreeSet::new(),
    };
    let mut group = c.benchmark_group("pbxproj_sync");
    group.sample_size(10);
    group.bench_function("enumerate_2000_files", |b| {
        b.iter(|| {
            let files = enumerate(black_box(&root), "", black_box(&exceptions)).expect("walks");
            black_box(files.len());
        });
    });
    group.finish();
    let _ = std::fs::remove_dir_all(&root);
}

criterion_group!(
    benches,
    bench_parse_cst,
    bench_to_ast,
    bench_print_cst,
    bench_parse_document_compat,
    bench_import_targets,
    bench_import_project,
    bench_sync_enumerate
);
criterion_main!(benches);
