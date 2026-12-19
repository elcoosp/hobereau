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

/// The HM-19 composed-stack workload: the canonical five-layer stack over
/// the IR nodes, with conditionals, `$(inherited)` chains, builtin macro
/// chains and modifiers.
fn hm19_stack() -> (hbr_model::SettingsStack, hbr_model::SettingsContext) {
    use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};
    let project = Project::new("HelloApp");
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["Sources/HelloApp/Hello.swift".to_owned()],
    )
    .with_settings(BTreeMap::from([
        ("OTHER_LDFLAGS".to_owned(), "$(inherited) -lobjc".to_owned()),
        (
            "OTHER_LDFLAGS[sdk=macosx][arch=arm64]".to_owned(),
            "$(inherited) -lPeregrineSupport".to_owned(),
        ),
        (
            "PRODUCT_MODULE_NAME".to_owned(),
            "$(PRODUCT_NAME:c99extidentifier)".to_owned(),
        ),
    ]));
    let context = SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64");
    (
        target_settings_stack(&project, &target, &context, &BTreeMap::new()),
        context,
    )
}

fn bench_settings_hm19(c: &mut Criterion) {
    let (stack, context) = hm19_stack();
    let mut group = c.benchmark_group("model_settings_hm19");
    group.sample_size(10);
    group.bench_function("resolve_conditional_inherited_chain", |b| {
        b.iter(|| {
            stack
                .resolve_for(black_box("OTHER_LDFLAGS"), &context)
                .expect("resolves");
        });
    });
    group.bench_function("expand_builtin_macro_chain", |b| {
        b.iter(|| {
            stack
                .expand(black_box(
                    "$(BUILT_PRODUCTS_DIR)/$(PRODUCT_MODULE_NAME:lower)",
                ))
                .expect("expands");
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_expand,
    bench_manifest_parse,
    bench_settings_hm19
);
criterion_main!(benches);
