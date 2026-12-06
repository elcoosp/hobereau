//! HM-07 model benchmarks (criterion, `sample_size(10)` per §10): the
//! settings-stack expansion and the §7 manifest parse.

use std::collections::BTreeMap;

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_model::{Manifest, SettingsStack};

/// The §7 schema example used as the manifest-parse workload.
const MANIFEST: &str = r#"
[project]
name = "HelloApp"
platforms = ["macos"]
min_os = "13.0"

[toolchain]
developer_dir = "/Applications/Xcode.app/Contents/Developer"

[link]
backend = "auto"
peregrine = ""

[cache]
dir = "~/.cache/hobereau"
verify = false

[build]
jobs = 0
"#;

/// Builds the four-layer stack (project → target → config → CLI overrides).
fn stack() -> SettingsStack {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("PRODUCT_NAME".to_owned(), "HelloApp".to_owned()),
            ("BUNDLE_ID".to_owned(), "dev.example.hello".to_owned()),
            ("MARKETING_VERSION".to_owned(), "1.2.3".to_owned()),
        ]),
    );
    stack.push_layer(
        "target",
        BTreeMap::from([("PRODUCT_NAME".to_owned(), "HelloApp-target".to_owned())]),
    );
    stack.push_layer(
        "config",
        BTreeMap::from([
            ("PRODUCT_NAME".to_owned(), "HelloApp-config".to_owned()),
            ("SWIFT_VERSION".to_owned(), "5.9".to_owned()),
        ]),
    );
    stack.push_layer(
        "cli",
        BTreeMap::from([("DEPLOYMENT_POSTPROCESSING".to_owned(), "YES".to_owned())]),
    );
    stack
}

fn bench_expand(c: &mut Criterion) {
    let stack = stack();
    let template = "-$(PRODUCT_NAME)-$(BUNDLE_ID:identifier)-$(SWIFT_VERSION)-$(MARKETING_VERSION)";
    let mut group = c.benchmark_group("model_settings");
    group.sample_size(10);
    group.bench_function("expand_4_refs_4_layers", |b| {
        b.iter(|| stack.expand(black_box(template)).expect("expands"));
    });
    group.finish();
}

fn bench_manifest_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("model_manifest");
    group.sample_size(10);
    group.bench_function("parse_section_7_example", |b| {
        b.iter(|| Manifest::from_toml_str(black_box(MANIFEST)).expect("parses"));
    });
    group.finish();
}

criterion_group!(benches, bench_expand, bench_manifest_parse);
criterion_main!(benches);
