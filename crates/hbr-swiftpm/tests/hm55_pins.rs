//! HM-55 corpus-exposed `SwiftPM` lowering fixes: `SwiftPM` compiles every
//! Objective-C source with ARC (its clang invocation always carries
//! `-fobjc-arc`), so the lowered target settings carry the
//! `CLANG_ENABLE_OBJC_ARC` default the compile flags catalog maps.

use std::path::PathBuf;

use hbr_swiftpm::{lower_package_at, parse_manifest};

fn scratch(label: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("hbr-swiftpm-hm55-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root");
    root
}

#[test]
fn swiftpm_lowers_the_objc_arc_default_into_the_target_settings() {
    let root = scratch("arc");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib")).expect("target dir");
    std::fs::write(pkg.join("Sources/Lib/lib.swift"), "struct L {}\n").expect("source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let settings = &lowered.targets[0].settings;
    assert_eq!(
        settings.get("CLANG_ENABLE_OBJC_ARC").map(String::as_str),
        Some("YES"),
        "SwiftPM compiles Objective-C with ARC by default"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The dump fallback redirects `TMPDIR` under `<root>/.hobereau/tmp`
/// (the §A.6 scrubbed env): on a fresh checkout root (a verify mirror
/// excludes `.hobereau`) that directory does not exist yet and
/// `swift package dump-package` refuses with "doesn't exist in file
/// system". The dump seam creates its scratch directory before driving
/// the tool.
#[test]
fn dump_package_creates_the_missing_scratch_tmp_dir() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    use hbr_swiftpm::load_package;
    use std::collections::BTreeMap;

    const IMPERATIVE: &str =
        "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";
    const DUMP_JSON: &str = r#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;
    let root = scratch("dump-tmp");
    assert!(!root.join(".hobereau/tmp").exists());
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, DUMP_JSON.as_bytes().to_vec(), Vec::new()),
    )]);
    let manifest = load_package(&driver, &root, &BTreeMap::new(), IMPERATIVE)
        .expect("the dump fallback runs");
    assert_eq!(manifest.name, "Imperative");
    assert!(
        root.join(".hobereau/tmp").is_dir(),
        "the dump seam creates the TMPDIR it redirects the tool into"
    );
    let _ = std::fs::remove_dir_all(&root);
}
