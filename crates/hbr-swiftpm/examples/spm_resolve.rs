//! HM-51 demo (version resolution focus): the requirement vocabulary
//! (`from`, ranges, exact, branch, revision, path), the in-process
//! solve over a scripted `ToolDriver` seam (the real `git ls-remote
//! --tags` and `git show <rev>:Package.swift` argv shapes — zero real
//! tool invocations, so the demo runs on Linux), the derivation-named
//! conflict diagnostic for an unsatisfiable graph, and the
//! `Package.resolved` v3 write + re-read chain.
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_resolve`

use std::collections::BTreeMap;
use std::fmt::Write as _;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    PackageResolved, SemVer, parse_manifest, resolve_package_graph, resolve_versions,
};

/// The demo package: one `from:` requirement, one exact pin and one
/// path dependency — the vocabulary the resolve lane consumes.
const ROOT: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "ResolveDemo",
    dependencies: [
        .package(url: "https://github.com/apple/swift-atomics.git", from: "1.0.0"),
        .package(url: "https://github.com/apple/swift-collections.git", .upToNextMajor(from: "1.0.0")),
        .package(path: "Vendor/LocalHelper"),
    ],
    targets: [.target(name: "Lib")]
)
"#;

/// The transitive manifest every candidate `swift-atomics` version
/// carries: a range on `swift-collections` that intersects the root's
/// `upToNextMajor`.
const ATOMICS: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "Atomics",
    dependencies: [
        .package(url: "https://github.com/apple/swift-collections.git", .range(from: "1.2.0..<1.6.0")),
    ],
    targets: [.target(name: "Lib")]
)
"#;

/// The transitive manifest of `swift-collections` (no further deps).
const COLLECTIONS: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "Collections",
    targets: [.target(name: "Lib")]
)
"#;

/// The deterministic fixture sha for a version triple.
fn sha_of(major: u64, minor: u64, patch: u64) -> String {
    format!("f{:0>39}", major * 1_000_000 + minor * 1_000 + patch)
}

/// Builds the ls-remote step for one URL's tags.
fn tags_step(url: &str, versions: &[(u64, u64, u64)]) -> ScriptStep {
    let mut stdout = String::new();
    for (major, minor, patch) in versions {
        let _ = writeln!(
            stdout,
            "{}\trefs/tags/{}.{}.{}",
            sha_of(*major, *minor, *patch),
            major,
            minor,
            patch
        );
    }
    ScriptStep::new(
        &["git", "ls-remote", "--tags", url],
        ToolResponse::plain(0, stdout, ""),
    )
}

/// Builds the `git show` step for one revision's manifest.
fn show_step(sha: &str, manifest: &str) -> ScriptStep {
    ScriptStep::new(
        &["git", "show", &format!("{sha}:Package.swift")],
        ToolResponse::plain(0, manifest, ""),
    )
}

/// Renders one resolved selection line.
fn render(plan: &hbr_swiftpm::ResolutionPlan) -> String {
    let mut out = String::new();
    for (identity, selection) in &plan.selections {
        let state = if let Some(version) = &selection.version {
            format!("version {version}")
        } else if let Some(branch) = &selection.branch {
            format!("branch {branch}")
        } else {
            "revision".to_owned()
        };
        let _ = writeln!(
            out,
            "  {identity}: {state} @ {} ({})",
            selection.revision, selection.location
        );
    }
    for (identity, path) in &plan.paths {
        let _ = writeln!(out, "  {identity}: path {path} (never resolved)");
    }
    out
}

/// The pure solve demo (T1): the maximal satisfying versions over a
/// hand-built index.
fn pure_demo() {
    let mut index = hbr_swiftpm::PackageIndex::new();
    index.add_versions(
        "shared",
        [
            SemVer::from_triple([1, 2, 0]),
            SemVer::from_triple([1, 5, 9]),
        ],
    );
    index.add_requirements("shared", &SemVer::from_triple([1, 2, 0]), Vec::new());
    index.add_requirements("shared", &SemVer::from_triple([1, 5, 9]), Vec::new());
    index.add_versions("app", [SemVer::from_triple([1, 0, 0])]);
    index.add_requirements(
        "app",
        &SemVer::from_triple([1, 0, 0]),
        vec![hbr_swiftpm::DependencyRequest {
            identity: "shared".to_owned(),
            location: "https://example.invalid/shared.git".to_owned(),
            requirement: hbr_swiftpm::VersionRequirement::Range(
                SemVer::from_triple([1, 2, 0]),
                SemVer::from_triple([1, 6, 0]),
            ),
        }],
    );
    let plan = resolve_versions(
        &[hbr_swiftpm::DependencyRequest {
            identity: "app".to_owned(),
            location: "https://example.invalid/app.git".to_owned(),
            requirement: hbr_swiftpm::VersionRequirement::UpToNextMajor(SemVer::from_triple([
                1, 0, 0,
            ])),
        }],
        &index,
    )
    .expect("the demo graph solves");
    println!("== pure solve (T1) ==");
    println!("{}", render(&plan));
}

/// The full graph walk demo (T2): the real `git ls-remote --tags` /
/// `git show` argv shapes scripted through the seam.
fn graph_demo(env: &BTreeMap<String, String>) -> hbr_swiftpm::ResolutionPlan {
    let atomics_url = "https://github.com/apple/swift-atomics.git";
    let collections_url = "https://github.com/apple/swift-collections.git";
    let mut steps = vec![
        tags_step(atomics_url, &[(1, 0, 0), (1, 2, 0)]),
        tags_step(
            collections_url,
            &[(1, 0, 0), (1, 2, 0), (1, 5, 0), (2, 0, 0)],
        ),
    ];
    for sha in [sha_of(1, 0, 0), sha_of(1, 2, 0)] {
        steps.push(show_step(&sha, ATOMICS));
    }
    for sha in [
        sha_of(1, 0, 0),
        sha_of(1, 2, 0),
        sha_of(1, 5, 0),
        sha_of(2, 0, 0),
    ] {
        steps.push(show_step(&sha, COLLECTIONS));
    }
    let driver = FakeDriver::new(steps);
    let root = parse_manifest(ROOT).expect("the demo manifest parses");
    let plan = resolve_package_graph(
        &driver,
        env,
        std::path::Path::new("."),
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    )
    .expect("the demo graph resolves");
    println!("== graph resolve (T2, scripted seams) ==");
    println!("{}", render(&plan));
    plan
}

/// The `Package.resolved` v3 write + re-read demo (A3).
fn resolved_demo(plan: &hbr_swiftpm::ResolutionPlan) {
    let atomics_url = "https://github.com/apple/swift-atomics.git";
    let collections_url = "https://github.com/apple/swift-collections.git";
    let resolved = PackageResolved::from_resolution(plan, &[ROOT], &[atomics_url, collections_url])
        .expect("the plan bridges into pins");
    let written = resolved.to_json_v3().expect("the v3 writer succeeds");
    println!("== Package.resolved v3 (A3) ==");
    println!("{written}");
    let re_read = PackageResolved::from_json(&written).expect("the written file re-parses");
    assert_eq!(
        re_read, resolved,
        "plan → written → re-read is the identity"
    );
}

/// The conflict diagnostic demo (A2): an unsatisfiable graph fails with
/// the derivation chain naming every conflicting requirement.
fn conflict_demo(env: &BTreeMap<String, String>) {
    let conflicting = r#"// swift-tools-version:5.9
let package = Package(
    name: "Conflict",
    dependencies: [
        .package(url: "https://github.com/apple/app-a.git", exact: "1.0.0"),
        .package(url: "https://github.com/apple/app-b.git", exact: "2.0.0"),
    ],
    targets: [.target(name: "Lib")]
)
"#;
    let a_manifest = r#"// swift-tools-version:5.9
let package = Package(
    name: "A",
    dependencies: [
        .package(url: "https://github.com/apple/swift-shared.git", exact: "1.2.0"),
    ],
    targets: [.target(name: "Lib")]
)
"#;
    let b_manifest = r#"// swift-tools-version:5.9
let package = Package(
    name: "B",
    dependencies: [
        .package(url: "https://github.com/apple/swift-shared.git", exact: "1.5.0"),
    ],
    targets: [.target(name: "Lib")]
)
"#;
    let steps = vec![
        tags_step("https://github.com/apple/app-a.git", &[(1, 0, 0)]),
        tags_step("https://github.com/apple/app-b.git", &[(2, 0, 0)]),
        tags_step(
            "https://github.com/apple/swift-shared.git",
            &[(1, 2, 0), (1, 5, 0)],
        ),
        show_step(&sha_of(1, 0, 0), a_manifest),
        show_step(&sha_of(2, 0, 0), b_manifest),
        show_step(&sha_of(1, 2, 0), COLLECTIONS),
        show_step(&sha_of(1, 5, 0), COLLECTIONS),
    ];
    let driver = FakeDriver::new(steps);
    let root = parse_manifest(conflicting).expect("the conflicting manifest parses");
    match resolve_package_graph(
        &driver,
        env,
        std::path::Path::new("."),
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    ) {
        Err(error) => {
            println!("== conflict (A2) ==");
            let diagnostic = error.diagnostic();
            println!("  {}: {}", diagnostic.code(), diagnostic.message());
        }
        Ok(_) => panic!("the conflicting demo graph must not resolve"),
    }
}

fn main() {
    pure_demo();
    let env: BTreeMap<String, String> = [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]
        .into_iter()
        .collect();
    let plan = graph_demo(&env);
    resolved_demo(&plan);
    conflict_demo(&env);
}
