//! The transitive pinned `SwiftPM` dependency demo (HM-55 corpus slice;
//! uses fakes — no real toolchain needed):
//! `load_project_with_dependencies_scoped` also loads the packages
//! `Package.resolved` pins but the root manifest never declares, so a
//! dependency's product edge to a transitively pinned provider resolves.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example extdeps_transitive
//! ```
//!
//! The demo places a scratch package whose root depends on `MathKit`
//! (pinned); `MathKit`'s target depends on the `InlineKit` product of the
//! transitively pinned `inlinekit` package (no root declaration). Both
//! checkouts sit under `.hobereau/deps`, the fetch lane's
//! `git rev-parse HEAD` verification is scripted, and the merged target
//! order plus the rewritten edges are printed.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

/// The pinned revision both fixture pins carry.
const REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";

fn main() {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-extdeps-transitive-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
    )])) as Arc<dyn ToolDriver>;
    let loaded = hbr_cli::project::load_project_with_dependencies_scoped(
        &scratch,
        &BTreeMap::new(),
        &driver,
        None,
    )
    .expect("the package with its transitive pinned dependency loads");
    println!(
        "targets: {:?}",
        loaded
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
    );
    for name in ["InlineKit", "MathKit", "Root"] {
        let target = loaded
            .targets
            .iter()
            .find(|target| target.name == name)
            .unwrap_or_else(|| panic!("{name} loads"));
        println!(
            "{name} deps: {:?}",
            target
                .deps
                .iter()
                .map(|dep| dep.name.as_str())
                .collect::<Vec<_>>()
        );
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the scratch package: the root manifest (declaring only
/// `MathKit`), the two-pin `Package.resolved` and both pinned checkouts
/// under `.hobereau/deps`.
fn place_package(root: &Path) {
    let sources = root.join("Sources/Root");
    std::fs::create_dir_all(&sources).expect("root sources");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"RootPkg\",\n    dependencies: [\n        .package(url: \
         \"https://github.com/example/MathKit.git\", from: \"1.0.0\")\n    ],\n    targets: [\n        \
         .executableTarget(\n            name: \"Root\",\n            dependencies: [\n                \
         .product(name: \"MathKit\", package: \"mathkit\")\n            ]\n        )\n    ]\n)\n",
    )
    .expect("root manifest");
    std::fs::write(sources.join("main.swift"), "print(1)\n").expect("root source");
    std::fs::write(
        root.join("Package.resolved"),
        format!(
            "{{\n  \"pins\" : [\n    {{\n      \"identity\" : \"mathkit\",\n      \"kind\" : \
             \"remoteSourceControl\",\n      \"location\" : \
             \"https://github.com/example/MathKit.git\",\n      \"state\" : {{ \"revision\" : \
             \"{REV}\", \"version\" : \"1.0.0\" }}\n    }},\n    {{\n      \"identity\" : \
             \"inlinekit\",\n      \"kind\" : \"remoteSourceControl\",\n      \"location\" : \
             \"https://github.com/example/InlineKit.git\",\n      \"state\" : {{ \"revision\" : \
             \"{REV}\", \"version\" : \"1.0.0\" }}\n    }}\n  ],\n  \"version\" : 2\n}}\n"
        ),
    )
    .expect("resolved");
    place_checkout(
        &root.join(".hobereau/deps/mathkit"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", targets: \
         [\"MathKit\"])\n    ],\n    dependencies: [\n        .package(url: \
         \"https://github.com/example/InlineKit.git\", from: \"1.0.0\")\n    ],\n    targets: \
         [\n        .target(name: \"MathKit\", dependencies: [\n            .product(name: \
         \"InlineKit\", package: \"inlinekit\")\n        ])\n    ]\n)\n",
        "Sources/MathKit/MathKit.swift",
    );
    place_checkout(
        &root.join(".hobereau/deps/inlinekit"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"InlineKit\",\n    products: [\n        .library(name: \"InlineKit\", targets: \
         [\"InlineKit\"])\n    ],\n    targets: [\n        .target(name: \"InlineKit\")\n    ]\n)\n",
        "Sources/InlineKit/InlineKit.swift",
    );
}

/// Places one pinned checkout: the `.git` marker, the package manifest
/// and one source file.
fn place_checkout(checkout: &Path, manifest: &str, source: &str) {
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout git marker");
    let file = checkout.join(source);
    std::fs::create_dir_all(file.parent().expect("source parent")).expect("checkout sources");
    std::fs::write(checkout.join("Package.swift"), manifest).expect("checkout manifest");
    std::fs::write(file, "// source\n").expect("checkout source");
}
