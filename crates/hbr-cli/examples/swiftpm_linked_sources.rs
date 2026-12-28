//! The `SwiftPM` linked-source demo (HM-55 xctest-dynamic-overlay corpus
//! slice; uses fakes — no real toolchain needed): a target shares a
//! source file through an in-package directory link
//! (`Sources/<target>/Symbolic Links/<shared> -> ../../<shared>`, the
//! xctest-dynamic-overlay layout that shares `_Test.swift` with its
//! `IssueReporting` target), and the loader compiles the source under the
//! link into the target. A link resolving outside the package root
//! refuses fail-closed instead of silently dropping its sources.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example swiftpm_linked_sources
//! ```
//!
//! The demo places a scratch package with one linked target, loads it
//! through the real loader and prints the materialized sources; then it
//! places an escaping link and shows the refusal.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;

fn main() {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-swiftpm-linked-sources-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let env = BTreeMap::new();
    let loaded =
        hbr_cli::project::load_project(&scratch, &env, &driver).expect("the package loads");
    let target = loaded
        .targets
        .iter()
        .find(|target| target.name == "IssueReporting")
        .expect("the linked target lowers");
    for source in &target.sources {
        println!("IssueReporting source = {source}");
    }
    let linked = "Sources/IssueReporting/Symbolic Links/IssueReportingPackageSupport/_Test.swift";
    assert!(
        target.sources.iter().any(|source| source == linked),
        "the source under the directory link joins the target's sources"
    );

    let escaping = std::env::temp_dir().join(format!(
        "hbr-cli-example-swiftpm-linked-escape-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&escaping);
    place_package(&escaping);
    let outside = escaping.parent().expect("parent").join(format!(
        "hbr-cli-example-swiftpm-linked-outside-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&outside).expect("outside dir");
    std::fs::write(outside.join("Evil.swift"), "// outside the package\n").expect("source");
    std::os::unix::fs::symlink(&outside, escaping.join("Sources/IssueReporting/Linked"))
        .expect("escape link");
    let error = hbr_cli::project::load_project(&escaping, &env, &driver)
        .err()
        .expect("an out-of-package link refuses");
    println!("escaping link refusal = {}", error.diagnostic().message());

    let _ = std::fs::remove_dir_all(&scratch);
    let _ = std::fs::remove_dir_all(&escaping);
    let _ = std::fs::remove_dir_all(&outside);
}

/// Places the scratch package: the `IssueReporting` target links the
/// `IssueReportingPackageSupport` sources through an in-package
/// directory link.
fn place_package(root: &Path) {
    let linked = root.join("Sources/IssueReporting");
    let support = root.join("Sources/IssueReportingPackageSupport");
    std::fs::create_dir_all(&linked).expect("linked target sources");
    std::fs::create_dir_all(&support).expect("support sources");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"IssueReportingKit\",\n    products: [\n        \
         .library(name: \"IssueReporting\", targets: [\"IssueReporting\"])\n    ],\n    \
         targets: [\n        .target(name: \"IssueReporting\")\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        linked.join("SwiftTesting.swift"),
        "func _currentTest() -> _Test? { nil }\n",
    )
    .expect("target source");
    std::fs::write(support.join("_Test.swift"), "package struct _Test {}\n")
        .expect("shared source");
    let links = linked.join("Symbolic Links");
    std::fs::create_dir_all(&links).expect("link dir");
    std::os::unix::fs::symlink(
        "../../IssueReportingPackageSupport",
        links.join("IssueReportingPackageSupport"),
    )
    .expect("source link");
}
