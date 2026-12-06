//! HM-07 `OpenStep` parser and importer benchmarks (criterion,
//! `sample_size(10)` per §10).

use std::fmt::Write as _;

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_pbxproj::{PlistValue, import_targets, parse_document};

/// Builds a deterministic `pbxproj` document with `targets` native targets,
/// each carrying a sources phase with `files_per_target` build files and a
/// two-config settings list — the realistic importer workload.
fn fixture_doc(targets: usize, files_per_target: usize) -> String {
    let mut out = String::from("// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n\tobjects = {\n");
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
                "\t\tF{target:020}{file:02} = {{ isa = PBXFileReference; path = \"src/t{target}/f{file}.swift\"; }};"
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

fn bench_parse_document(c: &mut Criterion) {
    let doc = fixture_doc(8, 6);
    let mut group = c.benchmark_group("pbxproj_parse");
    group.sample_size(10);
    group.bench_function("parse_document_8_targets", |b| {
        b.iter(|| {
            let _ast: PlistValue = parse_document(black_box(&doc)).expect("parses");
        });
    });
    group.finish();
}

fn bench_import_targets(c: &mut Criterion) {
    let doc = fixture_doc(8, 6);
    let mut group = c.benchmark_group("pbxproj_import");
    group.sample_size(10);
    group.bench_function("import_targets_8_targets", |b| {
        b.iter(|| {
            let _targets = import_targets(black_box(&doc)).expect("lowers");
        });
    });
    group.finish();
}

criterion_group!(benches, bench_parse_document, bench_import_targets);
criterion_main!(benches);
