//! HM-21/HM-23 demo (lowering focus): the declarative `Package.swift`
//! parser, the dump-package fallback through the [`ToolDriver`] seam, the
//! `Package.resolved` pins, the lowering into `hbr-model` targets, and the
//! HM-23 end-to-end lowering with real source discovery, resource bundles
//! (`Bundle.module` accessors) and the synthesized C module maps. The
//! parse/fallback/cache demo itself is `examples/spm_parse.rs`.
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_lower`

use std::collections::BTreeMap;
use std::path::Path;

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_swiftpm::{DumpCache, PackageResolved, lower_package, lower_package_at, parse_manifest};

/// A declarative manifest — parsed with zero subprocess calls (A1).
const DECLARATIVE: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "HelloApp",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "HelloCore", targets: ["HelloCore"]),
        .executable(name: "HelloApp", targets: ["HelloApp"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.2.0"),
        .package(path: "Vendor/LocalLib"),
    ],
    targets: [
        .executableTarget(
            name: "HelloApp",
            dependencies: ["HelloCore", .product(name: "ArgumentParser", package: "swift-argument-parser")],
            resources: [.process("Assets/Story.storyboard")],
        ),
        .target(name: "HelloCore", dependencies: [.target(name: "Util")]),
        .target(name: "Util"),
        .target(name: "MyClib"),
        .testTarget(name: "HelloTests", dependencies: ["HelloCore"]),
    ]
)
"#;

/// An imperative manifest — outside the subset, so it falls back to
/// `swift package dump-package` through the `ToolDriver` seam (A1).
const IMPERATIVE: &str = r#"// swift-tools-version:5.9
let settings: [SwiftSetting] = [.enableUpcomingFeature("X")]
let package = Package(
    name: "Weird",
    targets: [.target(name: "WeirdLib", swiftSettings: settings)]
)
"#;

/// The dump-package JSON the scripted driver serves for the fallback.
const DUMP_JSON: &str = r#"{"name":"Weird","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"WeirdLib","type":"library","dependencies":[]}]}"#;

/// The pins honoring the remote dependency (A2).
const RESOLVED: &str = r#"{
  "pins" : [
    {
      "identity" : "swift-argument-parser",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/apple/swift-argument-parser.git",
      "state" : { "revision" : "c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6", "version" : "1.2.3" }
    }
  ],
  "version" : 2
}"#;

/// A minimal scripted `ToolDriver` (the DAG gives this crate no dependency
/// on hbr-fixtures, so the demo implements the seam directly).
struct ScriptedDump;

impl ToolDriver for ScriptedDump {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        println!("  tool call: {}", req.argv.join(" "));
        println!(
            "  scrubbed env keys: {:?}",
            req.env.keys().collect::<Vec<_>>()
        );
        Ok(ToolResponse::plain(
            0,
            DUMP_JSON.as_bytes().to_vec(),
            Vec::new(),
        ))
    }
}

fn scrubbed_env() -> BTreeMap<String, String> {
    hbr_exec::EnvPolicy::from_env(&BTreeMap::new(), Path::new("/tmp/hbr-spm-demo-tmp")).scrub()
}

fn main() {
    // Declarative path: pure parsing, zero subprocess calls (A1).
    let manifest = parse_manifest(DECLARATIVE).expect("declarative manifest parses");
    println!(
        "declarative: {} with {} targets, tools-version {}",
        manifest.name,
        manifest.targets.len(),
        manifest.tools_version.as_deref().unwrap_or("?")
    );

    // Lowering honors the pins (A2) and carries test targets and resource
    // bundles into the model (A3).
    let resolved = PackageResolved::from_json(RESOLVED).expect("pins parse");
    let targets = lower_package(&manifest, Some(&resolved)).expect("lowers");
    for target in &targets {
        println!(
            "  {} -> {} (min macOS {}, deps {:?}, resources {:?})",
            target.name, target.product, target.min_os, target.deps, target.resources
        );
    }

    // HM-23: the end-to-end lowering materializes the on-disk discovery
    // (A2), the `<Pkg>_<Target>.bundle` records with the `Bundle.module`
    // accessors (A1) and the C target's synthesized module map (A3).
    let demo_root = std::env::temp_dir().join("hbr-spm-demo-lower");
    let _ = std::fs::remove_dir_all(&demo_root);
    for (path, body) in [
        ("Sources/HelloApp/main.swift", "print(\"hello\")"),
        ("Sources/HelloApp/Assets/Story.storyboard", "<storyboard/>"),
        ("Sources/HelloCore/core.swift", "func core() {}"),
        ("Sources/Util/util.swift", "func util() {}"),
        ("Sources/MyClib/src/mine.c", "int mine(void) { return 0; }"),
        ("Sources/MyClib/include/MyClib.h", "int mine(void);"),
        ("Tests/HelloTests/tests.swift", "func tests() {}"),
    ] {
        let file = demo_root.join(path);
        std::fs::create_dir_all(file.parent().expect("fixture parent")).expect("mkdirs");
        std::fs::write(file, body).expect("fixture file");
    }
    let lowered =
        lower_package_at(&demo_root, &manifest, Some(&resolved)).expect("end-to-end lowering");
    println!("\nend-to-end lowering (HM-23) with discovery:");
    for target in &lowered.targets {
        println!("  {}: sources {:?}", target.name, target.sources);
    }
    for bundle in &lowered.resource_bundles {
        let name_line = bundle
            .accessor_source
            .lines()
            .find(|line| line.contains("let bundleName"))
            .expect("the bundle name is baked into the accessor");
        println!(
            "  bundle {} for {} ({} resource(s), accessor: {})",
            bundle.bundle_name,
            bundle.target,
            bundle.resources.len(),
            name_line.trim()
        );
    }
    for map in &lowered.module_maps {
        println!("  module map for {} (c99 {}):", map.target, map.c99name);
        for line in map.content.lines() {
            println!("    {line}");
        }
    }

    // An unpinned remote dependency fails closed (A2).
    let unpinned = PackageResolved::from_json(r#"{"pins": [], "version": 2}"#).expect("parses");
    match lower_package(&manifest, Some(&unpinned)) {
        Err(error) => println!(
            "\nfail-closed demo:\n{}",
            hbr_diag::render_human(&error.diagnostic())
        ),
        Ok(_) => unreachable!("the empty resolved file must fail closed"),
    }

    // Fallback path: the imperative manifest rides the ToolDriver seam
    // with a scrubbed env, memoized by (manifest digest, toolchain
    // fingerprint) (HM-21 A2).
    let driver = ScriptedDump;
    let mut cache = DumpCache::new();
    let root = Path::new("/tmp/hbr-spm-demo-root");
    println!("\nimperative fallback (first call):");
    let dumped = cache
        .dump(&driver, root, &scrubbed_env(), IMPERATIVE, "demo-toolchain")
        .expect("dump fallback");
    println!("  dumped package: {}", dumped.name);
    println!("imperative fallback (cached call):");
    let again = cache
        .dump(&driver, root, &scrubbed_env(), IMPERATIVE, "demo-toolchain")
        .expect("cache hit");
    println!(
        "  cache key: {}/demo-toolchain",
        hbr_swiftpm::manifest_digest(IMPERATIVE)[..16].to_owned()
    );
    assert_eq!(dumped, again, "the cache hit matches");
}
