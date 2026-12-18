//! The HM-110 runnable demo: one in-memory model + a scratch fixture
//! tree generate a real `.xcodeproj` (deterministic ids, synchronized
//! folders, the `hobereau` external build target, one shared scheme),
//! the generated document lowers back through the real import stack to
//! a model equal to the canonical form (A1), and the lossless CST
//! editor flips one build setting without moving another byte (A3).
//!
//! Run: `cargo run -p hbr-xcodegen --example generate_xcodeproj`.

use std::collections::BTreeMap;
use std::fs;

use hbr_model::{Product, Project, Target};
use hbr_pbxproj::ParseLimits;

use hbr_xcodegen::{GenerateOptions, canonicalize, generate_project, set_target_build_setting};

fn main() {
    // The scratch fixture tree the synchronized folders enumerate (the
    // demo never touches the repository it runs in).
    let root = std::env::temp_dir().join(format!("hbr-xcodegen-demo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("the scratch root creates");
    for rel in [
        "Sources/App/main.swift",
        "Sources/App/util.swift",
        "Sources/App/deep/helper.swift",
        "Sources/App/Info.plist",
        "Sources/App/Resources/asset.png",
    ] {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("the fixture dir creates"))
            .expect("the fixture tree creates");
        fs::write(path, "demo\n").expect("the fixture file writes");
    }

    // The source model (repo-relative paths, the SwiftPM-ish shape).
    let target = Target::new(
        "App",
        Product::Application,
        vec![
            String::from("Sources/App/main.swift"),
            String::from("Sources/App/util.swift"),
            String::from("Sources/App/deep/helper.swift"),
        ],
    )
    .with_settings(BTreeMap::from([(
        String::from("PRODUCT_BUNDLE_IDENTIFIER"),
        String::from("com.example.demo"),
    )]));
    let project = Project::new("Demo")
        .with_target(target)
        .with_settings(BTreeMap::from([(
            String::from("SWIFT_VERSION"),
            String::from("6.0"),
        )]));

    // Generate and print the report.
    let generated = generate_project(&project, &root, &GenerateOptions::default())
        .expect("the demo model is generateable");
    let report = serde_json::to_string_pretty(&generated.report).expect("the report serializes");
    println!("{report}");

    // A1: the generated document lowers through the real import stack
    // back to a model equal to the canonical form.
    if std::env::var("HBR_DUMP_PBXPROJ").is_ok() {
        print!("{}", generated.pbxproj);
    }
    let canonical = canonicalize(&project, &root).expect("the model canonicalizes");
    let imported = generated.round_trip(&root).expect("the document lowers");
    assert_eq!(imported, canonical.to_project(), "the round-trip is exact");
    println!(
        "round-trip ok: {} target(s), objectVersion 77, pbxproj {} bytes",
        imported.targets.len(),
        generated.pbxproj.len()
    );

    // A3: the lossless edit — one setting flips, every other byte stays.
    let cst = hbr_pbxproj::parse(
        &generated.pbxproj,
        "project.pbxproj",
        &ParseLimits::default(),
    )
    .expect("the generated document parses");
    let (edited, edit_report) = set_target_build_setting(
        &cst,
        "App",
        "PRODUCT_BUNDLE_IDENTIFIER",
        "com.example.edited",
    )
    .expect("the edit anchors");
    println!(
        "edit ok: {} splice(s) on {}, document {} -> {} bytes",
        edit_report.splices.len(),
        edit_report.anchor,
        generated.pbxproj.len(),
        edited.print().len()
    );

    // Write the project (the demo cleans up after itself).
    let written = generated.write(&root).expect("the project writes");
    for path in &written {
        println!("wrote {}", path.display());
    }
    let _ = fs::remove_dir_all(&root);
}
