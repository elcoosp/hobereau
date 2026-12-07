//! HM-21 demo (milestones/HM-21.md): the declarative `Package.swift`
//! subset — settings arrays, the four extra target kinds, `sources`,
//! `exclude`, `publicHeadersPath` — and the `swift package dump-package`
//! fallback through the [`ToolDriver`] seam, cached by (manifest digest,
//! toolchain fingerprint). Uses fakes on Linux (§A.12 T2).
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_parse`

use std::collections::BTreeMap;
use std::path::Path;

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_swiftpm::{DumpCache, ManifestSource, TargetKind, load_manifest, parse_manifest};

/// A declarative manifest exercising the full HM-21 subset.
const DECLARATIVE: &str = r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "RichApp",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(
            name: "RichApp",
            dependencies: ["RichCore"],
            sources: ["Cmd"],
            exclude: ["Cmd/scratch.txt"],
            swiftSettings: [
                .enableUpcomingFeature("StrictConcurrency"),
                .unsafeFlags(["-warnings-as-errors"]),
            ]
        ),
        .target(name: "RichCore", publicHeadersPath: "include"),
        .macro(name: "RichMacros"),
        .plugin(name: "RichPlugin", capability: .buildTool),
        .binaryTarget(name: "PrebuiltKit", path: "Vendor/PrebuiltKit.xcframework"),
        .systemLibrary(name: "LibZ", pkgConfig: "libz"),
    ]
)
"#;

/// An imperative manifest — the `#if` directive is outside the subset, so
/// the load falls back to `swift package dump-package` (HM-21 A1).
const IMPERATIVE: &str = "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"Imperative\")\n#endif\n";

/// The dump-package JSON the fake driver serves for the fallback.
const DUMP_JSON: &str = r#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;

/// A scripted `ToolDriver` (the DAG gives this crate no dependency on
/// hbr-fixtures, so the demo implements the seam directly — the tests use
/// `hbr_fixtures::FakeDriver`).
struct ScriptedDump;

impl ToolDriver for ScriptedDump {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        println!(
            "  tool call: {} (env keys: {:?})",
            req.argv.join(" "),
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
    // The declarative subset: zero subprocess calls (HM-21 A1).
    let manifest = parse_manifest(DECLARATIVE).expect("declarative manifest parses");
    println!(
        "declarative: {} with {} targets, tools-version {}",
        manifest.name,
        manifest.targets.len(),
        manifest.tools_version.as_deref().unwrap_or("?")
    );
    for target in &manifest.targets {
        let kind = match &target.kind {
            TargetKind::Library { dynamic } if *dynamic => "dynamic library",
            TargetKind::Library { .. } => "library",
            TargetKind::Executable => "executable",
            TargetKind::Test => "test bundle",
            TargetKind::Macro => "macro",
            TargetKind::Plugin { capability } => capability.as_str(),
            TargetKind::Binary { .. } => "binary",
            TargetKind::SystemLibrary => "system library",
        };
        println!(
            "  {kind:<14} {} (sources {:?}, exclude {:?}, headers {:?}, swiftSettings {:?})",
            target.name,
            target.sources,
            target.exclude,
            target.public_headers_path,
            target.swift_settings
        );
    }

    // The unified load: declarative in-process, imperative through the
    // seam, the result cached by (digest, toolchain fingerprint) (A1/A2).
    let driver = ScriptedDump;
    let mut cache = DumpCache::new();
    let root = Path::new("/tmp/hbr-spm-demo-root");

    println!("\nimperative load (first call — fallback runs):");
    let loaded = load_manifest(
        &driver,
        root,
        &scrubbed_env(),
        IMPERATIVE,
        "demo-toolchain-fingerprint",
        &mut cache,
    )
    .expect("the fallback produces the manifest");
    match loaded.source {
        ManifestSource::Declarative => println!("  parsed declaratively (no subprocess)"),
        ManifestSource::DumpFallback { reason } => println!(
            "  fell back to dump-package because: {}\n  dumped package: {}",
            reason, loaded.manifest.name
        ),
    }

    println!("imperative load (second call — cache hit):");
    let again = load_manifest(
        &driver,
        root,
        &scrubbed_env(),
        IMPERATIVE,
        "demo-toolchain-fingerprint",
        &mut cache,
    )
    .expect("the cache hit produces the manifest");
    assert_eq!(loaded.manifest, again.manifest, "the hit matches");
    assert!(cache.contains(IMPERATIVE, "demo-toolchain-fingerprint"));
    println!(
        "  zero subprocess calls; cache holds {} (digest, fingerprint) pair(s)",
        cache.len()
    );

    // A3: the unsupported construct is named with its span.
    let reason = parse_manifest(IMPERATIVE).expect_err("unsupported construct");
    println!("\nunsupported construct:\n  {reason}");
    let diagnostic = hbr_swiftpm::SwiftpmError::ManifestUnsupported { reason }.diagnostic();
    println!("  {}\n", hbr_diag::render_human(&diagnostic));
}
