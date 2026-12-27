//! The Swift-target-consumed-from-ObjC wiring demo (HM-55 corpus slice;
//! uses fakes — no real toolchain needed): an Objective-C target of the
//! same package `@import`s a Swift target's module (the sentry-cocoa
//! `SentryObjCInternal` → `Sentry` shape). The loader gives the consumed
//! Swift target its generated `ObjC` interface header name, writes the
//! module map beside that header in the module's build directory and
//! puts the directory on the Objective-C consumer's include search path.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example swift_objc_iface
//! ```
//!
//! The demo places a scratch package with one Swift library target and
//! one Objective-C target importing it, loads the package through the
//! real loader and prints the wired setting, search path and module map.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;

fn main() {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-swift-objc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let env = BTreeMap::new();
    let loaded = hbr_cli::project::load_project(&scratch, &env, &driver)
        .expect("the mixed Swift/ObjC package loads");
    let settings_of = |name: &str| {
        loaded
            .targets
            .iter()
            .find(|target| target.name == name)
            .unwrap_or_else(|| panic!("target {name} loads"))
            .settings
            .clone()
    };
    let sentry = settings_of("Sentry");
    println!(
        "Sentry SWIFT_OBJC_INTERFACE_HEADER_NAME = {}",
        sentry
            .get("SWIFT_OBJC_INTERFACE_HEADER_NAME")
            .map_or("", String::as_str)
    );
    let objc = settings_of("ObjCKit");
    println!(
        "ObjCKit HEADER_SEARCH_PATHS = {}",
        objc.get("HEADER_SEARCH_PATHS").map_or("", String::as_str)
    );
    let map = std::fs::read_to_string(scratch.join("build/Sentry/module.modulemap"))
        .expect("the Swift module map is written");
    println!("build/Sentry/module.modulemap:\n{map}");
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the scratch package: a Swift library target `Sentry` and an
/// Objective-C target `ObjCKit` importing it.
fn place_package(root: &Path) {
    let swift = root.join("Sources/Sentry");
    let objc = root.join("Sources/ObjCKit/include");
    std::fs::create_dir_all(&swift).expect("swift sources");
    std::fs::create_dir_all(&objc).expect("objc sources");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"Mixed\",\n    targets: [\n        .target(name: \"Sentry\"),\n        \
         .target(name: \"ObjCKit\", dependencies: [\"Sentry\"])\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(swift.join("SentrySDK.swift"), "public class SentrySDK {}\n")
        .expect("swift source");
    std::fs::write(
        root.join("Sources/ObjCKit/Kit.m"),
        "@import Sentry;\nvoid kit(void) {}\n",
    )
    .expect("objc source");
    std::fs::write(objc.join("Kit.h"), "void kit(void);\n").expect("objc header");
}
