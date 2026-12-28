//! The remote binary-target demo (HM-55 `sparkle` corpus entry; uses
//! fakes — no network and no real toolchain needed): a `SwiftPM` package
//! whose only target is a `.binaryTarget(name:url:checksum:)` and which
//! has no `Sources/<name>` tree at all (exactly the `sparkle` manifest's
//! shape). The build-path loader resolves the artifact through the HM-50
//! checksum lane (`curl` + `unzip` scripted by the `FakeDriver`), verifies
//! the declared SHA-256, locates the extracted `.xcframework` and selects
//! the macos/arm64 slice — no source walk is attempted.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example binary_target
//! ```

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{SliceDestination, XcFramework, binary_artifact_digest, locate_xcframework};

/// The archive fixture bytes; the declared checksum is their SHA-256.
const ARCHIVE: &[u8] = b"PK\x03\x04 example archive bytes";
/// The SHA-256 hex of [`ARCHIVE`].
const CHECKSUM: &str = "a468af19d426a1236f855a9bf3bb9cd87988c781ceb4ea2c456f9bb7cda4405c";
/// The declared artifact URL.
const URL: &str = "https://example.com/Sparkle-for-Swift-Package-Manager.zip";

/// A real-shaped `XCFramework` `Info.plist` (the sparkle artifact's shape).
const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>AvailableLibraries</key>
	<array>
		<dict>
			<key>LibraryIdentifier</key>
			<string>macos-arm64_x86_64</string>
			<key>LibraryPath</key>
			<string>Sparkle.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
				<string>x86_64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>macos</string>
		</dict>
	</array>
	<key>CFBundlePackageType</key>
	<string>XFWK</string>
	<key>XCFrameworkFormatVersion</key>
	<string>1.0</string>
</dict>
</plist>
"#;

fn main() {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-binary-target-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let identity = binary_artifact_digest(URL, CHECKSUM);
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, ARCHIVE.to_vec(), Vec::new()),
        ),
        ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            format!("{identity}.partial/Sparkle.xcframework/Info.plist"),
            PLIST.as_bytes().to_vec(),
        ),
    ])) as Arc<dyn ToolDriver>;
    let loaded = hbr_cli::project::load_project_with_dependencies_scoped(
        &scratch,
        &BTreeMap::new(),
        &driver,
        None,
    )
    .expect("the binary-target package loads");
    for target in &loaded.targets {
        println!(
            "{} product={} sources={}",
            target.name,
            target.product.as_str(),
            target.sources.len()
        );
        assert_eq!(target.product.as_str(), "XCFramework");
        assert!(target.sources.is_empty(), "a binary target has no sources");
    }
    let artifact = scratch.join(".hobereau/artifacts").join(&identity);
    let framework = locate_xcframework(&artifact, "Sparkle").expect("the xcframework is located");
    let parsed = XcFramework::open(&framework).expect("the real Info.plist parses");
    let slice = parsed
        .select_slice(&SliceDestination::new("macos", "arm64", None))
        .expect("the macos arm64 slice is selected");
    println!("selected slice: {}", slice.library_identifier);
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the Sparkle-shaped scratch package (no `Sources/` directory).
fn place_package(root: &Path) {
    std::fs::create_dir_all(root).expect("package root");
    std::fs::write(
        root.join("Package.swift"),
        format!(
            "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(\n    \
             name: \"Sparkle\",\n    products: [\n        .library(name: \"Sparkle\", targets: \
             [\"Sparkle\"])\n    ],\n    targets: [\n        .binaryTarget(\n            name: \
             \"Sparkle\",\n            url: \"{URL}\",\n            checksum: \"{CHECKSUM}\"\n        \
             )\n    ]\n)\n"
        ),
    )
    .expect("manifest");
}
