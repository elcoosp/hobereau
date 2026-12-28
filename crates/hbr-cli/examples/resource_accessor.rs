//! The `SwiftPM` Objective-C resource bundle accessor demo (HM-55
//! sentry-cocoa corpus slice; uses fakes — no real toolchain needed):
//! sentry-cocoa's `SentryTestUtilsObjC` is an Objective-C target with
//! resources whose source imports `SwiftPM`'s generated
//! `resource_bundle_accessor.h`. The loader writes the hermetic `.h`/`.m`
//! pair under `build/<target>/DerivedSources/`, adds the generated `.m`
//! to the target's sources and names the header in the
//! `SWIFTPM_RESOURCE_ACCESSOR_HEADER` setting the compile stage
//! pre-includes on the target's non-C units.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example resource_accessor
//! ```
//!
//! The demo places a scratch package with one Objective-C target carrying
//! a resource, loads it through the real loader and prints the generated
//! accessor files and the pre-include wiring.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;

fn main() {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-resource-accessor-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let env = BTreeMap::new();
    let loaded =
        hbr_cli::project::load_project(&scratch, &env, &driver).expect("the SwiftPM package loads");
    let target = loaded
        .targets
        .iter()
        .find(|target| target.name == "SentryTestUtilsObjC")
        .expect("the Objective-C target loads");
    let header = target
        .settings
        .get("SWIFTPM_RESOURCE_ACCESSOR_HEADER")
        .expect("the loader wires the accessor header setting");
    println!(
        "{} SWIFTPM_RESOURCE_ACCESSOR_HEADER = {header}",
        target.name
    );
    assert_eq!(
        header,
        "build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.h"
    );
    let generated = "build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.m";
    assert!(
        target.sources.iter().any(|source| source == generated),
        "the generated implementation joins the target's sources"
    );
    let text = std::fs::read_to_string(scratch.join(header)).expect("the header lands");
    assert!(
        text.contains("#define SWIFTPM_MODULE_BUNDLE SentryTestUtilsObjC_SWIFTPM_MODULE_BUNDLE()"),
        "the header defines the SwiftPM macro"
    );
    let implementation =
        std::fs::read_to_string(scratch.join(generated)).expect("the implementation lands");
    assert!(
        implementation.contains("SentryPkg_SentryTestUtilsObjC.bundle"),
        "the implementation resolves the package's bundle name"
    );
    println!("generated {header} and {generated}");
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the scratch package: an Objective-C target with one copied
/// resource and a source that imports the accessor header.
fn place_package(root: &Path) {
    let target = root.join("Sources/SentryTestUtilsObjC");
    std::fs::create_dir_all(target.join("Fixtures")).expect("target sources");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"SentryPkg\",\n    targets: [\n        .target(\n            \
         name: \"SentryTestUtilsObjC\",\n            resources: [.copy(\"Fixtures\")],\n            \
         cSettings: [.define(\"SWIFT_PACKAGE\")]\n        )\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        target.join("SentryTestResourceBundle.m"),
        "#if SWIFT_PACKAGE && !defined(SWIFTPM_MODULE_BUNDLE)\n\
         #    import \"resource_bundle_accessor.h\"\n\
         #endif\n\
         void *SentryTestResourceBundle(void) { return (__bridge void *)SWIFTPM_MODULE_BUNDLE; }\n",
    )
    .expect("objective-c source");
    std::fs::write(target.join("Fixtures/a.txt"), "fixture\n").expect("resource");
}
