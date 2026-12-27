//! The external `SwiftPM` package dependency lane demo (HM-55 corpus
//! slice; uses fakes — no real toolchain needed):
//! `load_project_with_dependencies_scoped` consumes the fetch lane, loads
//! the pinned dependency's package from its checkout, lowers its targets
//! before the root targets and rewrites the product edges to provider
//! targets so the module search path reaches the dependent.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example extdeps
//! ```
//!
//! The demo places a scratch package whose executable imports the
//! `MathKit` product of a pinned remote dependency, pre-creates the
//! pinned checkout under `.hobereau/deps/mathkit`, scripts the fetch
//! lane's `git rev-parse HEAD` verification and prints the merged target
//! order (the dependency first) plus the rewritten product edge.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

/// The pinned revision the fixture dependency declares.
const REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";

fn main() {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-extdeps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    place_package(&scratch);
    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
    )])) as Arc<dyn ToolDriver>;
    let env = BTreeMap::new();
    let loaded =
        hbr_cli::project::load_project_with_dependencies_scoped(&scratch, &env, &driver, None)
            .expect("the package with its pinned dependency loads");
    println!(
        "targets: {:?}",
        loaded
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
    );
    let root = loaded
        .targets
        .iter()
        .find(|target| target.name == "Root")
        .expect("the root target loads");
    println!(
        "Root HEADER_SEARCH_PATHS (the C include closure, empty for a Swift-only dependency): {}",
        root.settings
            .get("HEADER_SEARCH_PATHS")
            .map_or("", String::as_str)
    );
    println!(
        "Root deps: {:?}",
        root.deps
            .iter()
            .map(|dep| dep.name.as_str())
            .collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Places the scratch package: a root executable importing the `MathKit`
/// product plus the pinned checkout `mathkit` under `.hobereau/deps`.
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
             \"{REV}\", \"version\" : \"1.0.0\" }}\n    }}\n  ],\n  \"version\" : 2\n}}\n"
        ),
    )
    .expect("resolved");
    let checkout = root.join(".hobereau/deps/mathkit");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout git marker");
    std::fs::create_dir_all(checkout.join("Sources/MathKit")).expect("dependency sources");
    std::fs::write(
        checkout.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", targets: \
         [\"MathKit\"])\n    ],\n    targets: [\n        .target(name: \"MathKit\")\n    ]\n)\n",
    )
    .expect("dependency manifest");
    std::fs::write(
        checkout.join("Sources/MathKit/MathKit.swift"),
        "public let math = 1\n",
    )
    .expect("dependency source");
}
