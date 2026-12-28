//! The `XCTest` test-support search path demo (HM-55 sentry-cocoa corpus
//! slice; uses fakes — no real toolchain needed): a `SwiftPM` package whose
//! plain test-support `.target` imports `<XCTest/XCTest.h>` while only
//! its `.testTarget` is a test bundle. `SwiftPM` gives every target of the
//! package the platform's testing search paths (Swift Build sets
//! `ENABLE_TESTING_SEARCH_PATHS=YES` project-wide), so the loader lowers
//! the switch onto every target and the compile stage adds
//! `Developer/Library/Frameworks` (`-F`) and `Developer/usr/lib` (`-I`).
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example xctest_support
//! ```
//!
//! The demo places a scratch package with one plain Objective-C target
//! and one test target, loads it through the real loader and prints the
//! testing search path switch on every lowered target.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;

fn main() {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-xctest-support-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let env = BTreeMap::new();
    let loaded =
        hbr_cli::project::load_project(&scratch, &env, &driver).expect("the SwiftPM package loads");
    for target in &loaded.targets {
        let switch = target
            .settings
            .get("ENABLE_TESTING_SEARCH_PATHS")
            .map_or("<unset>", String::as_str);
        println!("{} ENABLE_TESTING_SEARCH_PATHS = {switch}", target.name);
        assert_eq!(
            switch, "YES",
            "every SwiftPM target carries the testing search path switch"
        );
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the scratch package: an Objective-C test-support target and a
/// Swift test target that depends on it.
fn place_package(root: &Path) {
    let support = root.join("Sources/SentryTestUtilsObjC");
    let tests = root.join("Tests/SentryTests");
    std::fs::create_dir_all(&support).expect("support sources");
    std::fs::create_dir_all(&tests).expect("test sources");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"SentryPkg\",\n    targets: [\n        \
         .target(name: \"SentryTestUtilsObjC\"),\n        \
         .testTarget(name: \"SentryTests\", dependencies: [\"SentryTestUtilsObjC\"])\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        support.join("Utils.m"),
        "#import <XCTest/XCTest.h>\nvoid sentry_test_utils(void) {}\n",
    )
    .expect("objective-c source");
    std::fs::write(tests.join("SentryTests.swift"), "import XCTest\n").expect("test source");
}
