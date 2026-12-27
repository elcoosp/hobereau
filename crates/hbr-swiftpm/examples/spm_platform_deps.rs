//! HM-55 corpus demo: `SwiftPM` prunes a package dependency the macOS build
//! graph does not use. `combine-schedulers` declares `opencombine` but only
//! references its product under
//! `.when(platforms: [.linux, .android], traits: ["OpenCombineSchedulers"])`,
//! so the upstream `Package.resolved` omits it and lowering must not demand
//! a pin for it. The demo also shows the dump-package null
//! `swiftLanguageVersions` tolerance.
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_platform_deps`

use hbr_swiftpm::{PackageResolved, lower_package, parse_manifest};

const SCHEDULERS: &str = r#"// swift-tools-version:6.1
let package = Package(
    name: "combine-schedulers",
    products: [
        .library(name: "CombineSchedulers", targets: ["CombineSchedulers"]),
    ],
    dependencies: [
        .package(url: "https://github.com/OpenCombine/OpenCombine.git", from: "0.14.0"),
    ],
    targets: [
        .target(
            name: "CombineSchedulers",
            dependencies: [
                .product(
                    name: "OpenCombineShim",
                    package: "OpenCombine",
                    condition: .when(platforms: [.linux, .android], traits: ["OpenCombineSchedulers"])
                ),
            ]
        ),
        .testTarget(name: "CombineSchedulersTests", dependencies: ["CombineSchedulers"]),
    ]
)
"#;

const DUMP_NULL_LANGUAGE: &str = r#"{
    "name": "swift-collections",
    "platforms": [],
    "products": [],
    "dependencies": [],
    "targets": [{"dependencies": [], "exclude": [], "name": "Collections", "resources": [], "settings": [], "type": "regular"}],
    "toolsVersion": {"_version": "6.0.0", "experimentalFeatures": []},
    "swiftLanguageVersions": null,
    "traits": []
}"#;

fn main() {
    let manifest =
        parse_manifest(SCHEDULERS).expect("the manifest is inside the declarative subset");
    let excluded = manifest
        .dependencies
        .iter()
        .find(|dependency| manifest.is_platform_excluded_on_macos(dependency));
    println!(
        "macOS-excluded dependency: {:?}",
        excluded.and_then(|dependency| dependency.url.clone())
    );
    // No Package.resolved covers opencombine: pruning means lowering needs
    // no pin for it and emits no macOS edge.
    let lowered =
        lower_package(&manifest, None).expect("the macOS-inactive dependency needs no pin");
    let schedulers = lowered
        .iter()
        .find(|target| target.name == "CombineSchedulers")
        .expect("the library target lowers");
    println!("lowered dependencies on macOS: {:?}", schedulers.deps);

    let null_language = hbr_swiftpm::PackageDescription::from_json(DUMP_NULL_LANGUAGE)
        .expect("null swiftLanguageVersions decodes")
        .into_manifest()
        .expect("the dump lowers");
    println!(
        "null swiftLanguageVersions lowers empty: {:?}",
        null_language.swift_language_versions
    );

    // The control: pinning the package lets lowering proceed as usual.
    let resolved = PackageResolved::from_json(
        r#"{"pins":[{"identity":"opencombine","kind":"remoteSourceControl","location":"https://github.com/OpenCombine/OpenCombine.git","state":{"revision":"0000000000000000000000000000000000000000","version":"0.14.0"}}],"version":2}"#,
    )
    .expect("the pin file parses");
    lower_package(&manifest, Some(&resolved)).expect("a pinned dependency also lowers");
}
