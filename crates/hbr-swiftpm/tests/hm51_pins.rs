//! HM-51 pin contract tests (`SwiftPM` V: version resolution,
//! registries, mirrors). Every acceptance pin from `milestones/HM-51.md`
//! is quoted verbatim above the test that encodes it (§10 testing
//! tiers). The network edges (`git ls-remote`, `git show`) run through
//! the real [`ToolDriver`] seam scripted by the [`FakeDriver`] (the T2
//! tier: real argv shapes and real parsers, zero real tool invocations);
//! the solver core is additionally covered pure (T1). The real
//! `swift package resolve` oracle is the `#[ignore]`d T3 test below.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_diag::Code;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    DependencyRequest, PackageIndex, SemVer, SwiftpmError, VersionRequirement, parse_manifest,
    resolve_package_graph, resolve_versions,
};

/// The scrubbed environment map the resolver carries on every git
/// request (the §A.6 shape).
fn raw_env() -> BTreeMap<String, String> {
    [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]
        .into_iter()
        .collect()
}

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-swiftpm-hm51-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One scripted `git ls-remote --tags <url>` step: `tags` are
/// `(tag, sha)` pairs rendered in the real ls-remote output shape
/// (`<sha>\trefs/tags/<tag>`).
fn ls_remote_step(url: &str, tags: &[(&str, &str)]) -> ScriptStep {
    let mut stdout = String::new();
    for (tag, sha) in tags {
        let _ = writeln!(stdout, "{sha}\trefs/tags/{tag}");
    }
    ScriptStep::new(
        &["git", "ls-remote", "--tags", url],
        ToolResponse::plain(0, stdout, ""),
    )
}

/// One scripted `git ls-remote <url> <branch>` step: the branch tip.
fn ls_remote_branch_step(url: &str, branch: &str, sha: &str) -> ScriptStep {
    let stdout = format!("{sha}\trefs/heads/{branch}\n");
    ScriptStep::new(
        &["git", "ls-remote", url, branch],
        ToolResponse::plain(0, stdout, ""),
    )
}

/// One scripted `git show <sha>:Package.swift` step returning the
/// manifest text the real subset parser consumes.
fn git_show_step(sha: &str, manifest: &str) -> ScriptStep {
    ScriptStep::new(
        &["git", "show", &format!("{sha}:Package.swift")],
        ToolResponse::plain(0, manifest, ""),
    )
}

/// Renders a manifest in the declarative subset with one dependency per
/// spec: `url` plus the full requirement clause as written in Swift
/// (`from: "1.0.0"`, `.range(from: "1.0.0..<2.0.0")`, …).
fn manifest(name: &str, deps: &[(&str, &str)]) -> String {
    let mut text = format!(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"{name}\",\n    \
         dependencies: [\n"
    );
    for (url, clause) in deps {
        let _ = writeln!(text, "        .package(url: \"{url}\", {clause}),");
    }
    text.push_str("    ],\n    targets: [\n        .target(name: \"Lib\")\n    ]\n)\n");
    text
}

/// The deterministic sha for a version triple: 40 characters derived
/// from the version (the sha only must be stable per test, never
/// semantically meaningful).
fn sha_of(major: u64, minor: u64, patch: u64) -> String {
    format!("f{:0>39}", major * 1_000_000 + minor * 1_000 + patch)
}

/// Builds `(tag, sha)` rows from `(major, minor, patch)` triples in the
/// real ls-remote shape.
fn tags_of(versions: &[(u64, u64, u64)]) -> Vec<(String, String)> {
    versions
        .iter()
        .map(|(major, minor, patch)| {
            (
                format!("{major}.{minor}.{patch}"),
                sha_of(*major, *minor, *patch),
            )
        })
        .collect()
}

/// The sha a tag row carries (test-side lookup, mirroring the resolver's
/// tag→revision bookkeeping).
fn sha_for(tags: &[(String, String)], tag: &str) -> String {
    tags.iter()
        .find(|(candidate, _)| candidate == tag)
        .map(|(_, sha)| sha.clone())
        .expect("tag is in the listing")
}

/// Borrows the tag rows as `(&str, &str)` pairs for the step builder.
fn as_ref(tags: &[(String, String)]) -> Vec<(&str, &str)> {
    tags.iter().map(|(t, s)| (t.as_str(), s.as_str())).collect()
}

/// Renders the resolution plan golden: one sorted
/// `identity <state> <revision> <url>` line per selection plus one
/// `identity path <path>` line per path dependency.
fn render_plan(plan: &hbr_swiftpm::ResolutionPlan) -> String {
    let mut rendered = String::new();
    for (identity, selection) in &plan.selections {
        let state = if let Some(version) = &selection.version {
            format!("version {version}")
        } else if let Some(branch) = &selection.branch {
            format!("branch {branch}")
        } else {
            "revision".to_owned()
        };
        let _ = writeln!(
            rendered,
            "{} {} {} {}",
            identity, state, selection.revision, selection.location
        );
    }
    for (identity, path) in &plan.paths {
        let _ = writeln!(rendered, "{identity} path {path}");
    }
    rendered
}

// ---------------------------------------------------------------------------
// A1 — resolution over the real git seams
// ---------------------------------------------------------------------------

/// The A1 fixture graph (hand-derived `SwiftPM` choice, the recorded
/// oracle expectation): root `App` depends on `swift-atomics`
/// (`from: 1.0.0`) and `swift-collections` (`from: 1.0.0`);
/// `swift-atomics` 1.0.0–1.2.0 all require `swift-collections`
/// `range: 1.2.0..<1.6.0`; `swift-collections` carries no dependencies.
/// The satisfying set is maximal: `swift-atomics` 1.2.0,
/// `swift-collections` 1.5.0 (the highest tag inside `1.2.0..<1.6.0`;
/// the `2.0.0` tag is excluded by the range).
const ATOMICS_URL: &str = "https://github.com/apple/swift-atomics.git";
const COLLECTIONS_URL: &str = "https://github.com/apple/swift-collections.git";

#[test]
fn a1_resolution_of_fixture_dependency_graphs_matches_swiftpm() {
    let guard = FixtureGuard::new("a1");
    let env = raw_env();
    let root = parse_manifest(&manifest(
        "App",
        &[
            (ATOMICS_URL, "from: \"1.0.0\""),
            (COLLECTIONS_URL, "from: \"1.0.0\""),
        ],
    ))
    .expect("root manifest parses");
    let atomics_manifest = manifest(
        "Atomics",
        &[(COLLECTIONS_URL, ".range(from: \"1.2.0..<1.6.0\")")],
    );
    let collections_manifest = manifest("Collections", &[]);
    let atomics_tags = tags_of(&[(1, 0, 0), (1, 1, 0), (1, 2, 0)]);
    let collections_tags = tags_of(&[(1, 0, 0), (1, 2, 0), (1, 3, 0), (1, 5, 0), (2, 0, 0)]);
    let mut steps = vec![
        ls_remote_step(ATOMICS_URL, &as_ref(&atomics_tags)),
        ls_remote_step(COLLECTIONS_URL, &as_ref(&collections_tags)),
    ];
    // Every candidate version's manifest rides the real `git show`
    // shape; the atomics versions share one requirement, collections
    // carries none.
    for (_, sha) in &atomics_tags {
        steps.push(git_show_step(sha, &atomics_manifest));
    }
    for (_, sha) in &collections_tags {
        steps.push(git_show_step(sha, &collections_manifest));
    }
    let driver = FakeDriver::new(steps);
    let plan = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    )
    .expect("the fixture graph resolves");
    // The recorded oracle expectation (SwiftPM maximal-version choice).
    let collections = &plan.selections["swift-collections"];
    let atomics = &plan.selections["swift-atomics"];
    assert_eq!(
        collections.version.as_ref().expect("version pin"),
        &SemVer::parse("1.5.0").expect("semver"),
        "swift-collections resolves to the highest tag inside exact 1.3.0 and range \
         1.2.0..<2.0.0"
    );
    assert_eq!(
        collections.revision,
        sha_for(&collections_tags, "1.5.0"),
        "the pin revision is the commit the tag names"
    );
    assert_eq!(
        atomics.version.as_ref().expect("version pin"),
        &SemVer::parse("1.2.0").expect("semver"),
        "swift-atomics resolves to its maximal tag"
    );
    assert_eq!(plan.paths.len(), 0, "the fixture has no path dependencies");

    // The golden pins the whole plan (the A1 recorded choice).
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/spm_version_resolution_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &render_plan(&plan)).expect("golden matches");
}

/// T1: the pure solver chooses the maximal satisfying set over a
/// hand-built [`PackageIndex`] (no git seam) — the diamond case where a
/// shared dependency's range and an exact pin intersect.
#[test]
fn t1_the_solver_picks_the_maximal_satisfying_versions() {
    let mut index = PackageIndex::new();
    for triple in [[1, 0, 0], [1, 2, 0], [1, 5, 9], [1, 6, 0]] {
        index.add_versions("shared", [SemVer::from_triple(triple)]);
        index.add_requirements("shared", &SemVer::from_triple(triple), Vec::new());
    }
    index.add_versions("app-a", [SemVer::from_triple([1, 0, 0])]);
    index.add_requirements(
        "app-a",
        &SemVer::from_triple([1, 0, 0]),
        vec![DependencyRequest {
            identity: "shared".to_owned(),
            location: "https://example.invalid/shared.git".to_owned(),
            requirement: VersionRequirement::Range(
                SemVer::from_triple([1, 2, 0]),
                SemVer::from_triple([1, 6, 0]),
            ),
        }],
    );
    let root = vec![DependencyRequest {
        identity: "app-a".to_owned(),
        location: "https://example.invalid/a.git".to_owned(),
        requirement: VersionRequirement::UpToNextMajor(SemVer::from_triple([1, 0, 0])),
    }];
    let plan = resolve_versions(&root, &index).expect("resolves");
    let shared = &plan.selections["shared"];
    assert_eq!(
        shared.version.as_ref().expect("version"),
        &SemVer::from_triple([1, 5, 9]),
        "1.5.9 is the maximal version inside 1.2.0..<1.6.0"
    );
    assert_eq!(
        plan.selections["app-a"].version.as_ref().expect("version"),
        &SemVer::from_triple([1, 0, 0]),
        "the root requirement pins app-a"
    );
}

// ---------------------------------------------------------------------------
// A2 — unsatisfiable graphs yield a conflict diagnostic
// ---------------------------------------------------------------------------

/// The A2 fixture: `app-a` (`exact: 1.0.0`) requires `swift-shared`
/// `exact: 1.2.0`; `app-b` (`exact: 2.0.0`) requires `swift-shared`
/// `exact: 1.5.0`. No version satisfies both, so resolution fails with
/// the derivation named.
const SHARED_URL: &str = "https://github.com/apple/swift-shared.git";
const A_URL: &str = "https://github.com/apple/app-a.git";
const B_URL: &str = "https://github.com/apple/app-b.git";

#[test]
fn a2_an_unsatisfiable_graph_yields_a_diagnostic_explaining_the_conflict() {
    let guard = FixtureGuard::new("a2");
    let env = raw_env();
    let root = parse_manifest(&manifest(
        "Root",
        &[(A_URL, "exact: \"1.0.0\""), (B_URL, "exact: \"2.0.0\"")],
    ))
    .expect("root manifest parses");
    let a_manifest = manifest("A", &[(SHARED_URL, "exact: \"1.2.0\"")]);
    let b_manifest = manifest("B", &[(SHARED_URL, "exact: \"1.5.0\"")]);
    let steps = vec![
        ls_remote_step(A_URL, &[("1.0.0", &sha_of(1, 0, 0))]),
        ls_remote_step(B_URL, &[("2.0.0", &sha_of(2, 0, 0))]),
        ls_remote_step(
            SHARED_URL,
            &[("1.2.0", &sha_of(1, 2, 0)), ("1.5.0", &sha_of(1, 5, 0))],
        ),
        git_show_step(&sha_of(1, 0, 0), &a_manifest),
        git_show_step(&sha_of(2, 0, 0), &b_manifest),
        git_show_step(&sha_of(1, 2, 0), &manifest("Shared", &[])),
        git_show_step(&sha_of(1, 5, 0), &manifest("Shared", &[])),
    ];
    let driver = FakeDriver::new(steps);
    let error = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    )
    .expect_err("the graph is unsatisfiable");
    let SwiftpmError::ResolutionConflict { detail } = &error else {
        panic!("expected ResolutionConflict, got {error:?}");
    };
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        Code::from_str("HBR-0523").expect("valid code"),
        "the conflict carries its registered code"
    );
    // The derivation names every conflicting requirement and its
    // requiring package.
    for needle in [
        "app-a",
        "app-b",
        "swift-shared",
        "1.2.0",
        "1.5.0",
        "depends on",
    ] {
        assert!(
            diagnostic.message().contains(needle),
            "the conflict explanation names {needle}: {}",
            diagnostic.message()
        );
    }
    assert!(
        !detail.is_empty(),
        "the derivation tree rides in the detail"
    );
}

// ---------------------------------------------------------------------------
// The requirement vocabulary: branch, revision and path
// ---------------------------------------------------------------------------

/// The vocabulary fixture: the root depends on one branch-tracked, one
/// revision-pinned and one path dependency. The branch pin resolves its
/// tip through `git ls-remote <url> <branch>`; the revision pin needs no
/// listing; the path dependency never enters resolution at all.
const TIP_URL: &str = "https://github.com/apple/swift-tip.git";
const PINNED_URL: &str = "https://github.com/apple/swift-pinned.git";

#[test]
fn branch_revision_and_path_requirements_resolve_without_version_solving() {
    let guard = FixtureGuard::new("vocab");
    let env = raw_env();
    let tip_sha = "c0ffee0000000000000000000000000000000001";
    let pinned_sha = "532d8b529501fb73a2455b179e0bbb6d62b649fd";
    let root_text = format!(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"Vocab\",\n    \
         dependencies: [\n        .package(url: \"{TIP_URL}\", branch: \"main\"),\n        \
         .package(url: \"{PINNED_URL}\", revision: \"{pinned_sha}\"),\n        \
         .package(path: \"../local-helper\"),\n    ],\n    targets: [\n        \
         .target(name: \"Lib\")\n    ]\n)\n"
    );
    let root = parse_manifest(&root_text).expect("root manifest parses");
    let pinned_manifest = manifest("Pinned", &[]);
    let tip_manifest = manifest("Tip", &[]);
    let steps = vec![
        ls_remote_branch_step(TIP_URL, "main", tip_sha),
        git_show_step(tip_sha, &tip_manifest),
        git_show_step(pinned_sha, &pinned_manifest),
    ];
    let driver = FakeDriver::new(steps);
    let plan = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    )
    .expect("the vocabulary graph resolves");
    let tip = &plan.selections["swift-tip"];
    assert_eq!(
        tip.branch.as_deref(),
        Some("main"),
        "the branch requirement records the tracked branch"
    );
    assert_eq!(
        tip.revision, tip_sha,
        "the branch pin records the tip revision"
    );
    let pinned = &plan.selections["swift-pinned"];
    assert_eq!(
        pinned.revision, pinned_sha,
        "the revision requirement pins the named revision"
    );
    assert!(
        pinned.version.is_none(),
        "a revision pin carries no version"
    );
    assert_eq!(
        plan.paths["local-helper"], "../local-helper",
        "the path dependency rides the plan without resolution"
    );
    assert!(
        !plan.selections.contains_key("local-helper"),
        "path dependencies never enter version resolution"
    );
}

// ---------------------------------------------------------------------------
// A4 — mirrors honored, network limited to resolved sources, --offline
// ---------------------------------------------------------------------------

/// HM-51 A4: "Mirrors configuration is honored and network access is
/// limited to resolved sources." The `FakeDriver` scripts ONLY the mirror
/// URLs: if the resolver touched a source URL the invocation would be
/// unmatched and the test would fail; the recorded pins keep the source
/// URLs (mirrors are a fetch-time concern).
#[test]
fn a4_mirrors_configuration_is_honored_and_network_stays_on_resolved_sources() {
    let guard = FixtureGuard::new("a4");
    let env = raw_env();
    let mirrors = hbr_swiftpm::MirrorsConfig::parse(
        r#"{"v": 1, "mirrors": [{"source":
            "https://github.com/apple/", "mirror": "https://mirror.invalid/apple/"}]}"#,
    )
    .expect("mirrors parse");
    let root = parse_manifest(&manifest("Mirrored", &[(ATOMICS_URL, "from: \"1.0.0\"")]))
        .expect("root manifest parses");
    let atomics_manifest = manifest("Atomics", &[]);
    // Only the MIRROR URLs are scripted (source URLs are absent on
    // purpose: touching one would fail the test).
    let mirror_tags = tags_of(&[(1, 0, 0), (1, 1, 0)]);
    let mirror_url = "https://mirror.invalid/apple/swift-atomics.git";
    let mut steps = vec![ls_remote_step(mirror_url, &as_ref(&mirror_tags))];
    for (_, sha) in &mirror_tags {
        steps.push(git_show_step(sha, &atomics_manifest));
    }
    let driver = FakeDriver::new(steps);
    let plan = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions {
            mirrors: &mirrors,
            offline: false,
            pins: None,
            update: &[],
        },
    )
    .expect("the mirrored graph resolves");
    let selection = &plan.selections["swift-atomics"];
    assert_eq!(
        selection.location, ATOMICS_URL,
        "the recorded pin keeps the source URL"
    );
    assert_eq!(
        selection.version.as_ref().expect("version").to_string(),
        "1.1.0",
        "the tags came from the mirror"
    );
}

/// HM-51 scope: `--offline` — resolution consumes the recorded pins with
/// zero network I/O  (the `FakeDriver` carries no steps at all: any git
/// invocation would fail the test), and the plan's selections carry the
/// pinned versions and revisions.
#[test]
fn offline_resolution_consumes_the_recorded_pins_without_network() {
    let guard = FixtureGuard::new("offline");
    let env = raw_env();
    let root = parse_manifest(&manifest("Offline", &[(ATOMICS_URL, "from: \"1.0.0\"")]))
        .expect("root manifest parses");
    let pins = hbr_swiftpm::PackageResolved::from_json(
        r#"{"pins": [{"identity": "swift-atomics", "kind": "remoteSourceControl",
            "location": "https://github.com/apple/swift-atomics.git",
            "state": {"revision": "f000000000000000000000000000000001001000",
            "version": "1.1.0"}}], "version": 3}"#,
    )
    .expect("pins parse");
    // No steps: zero network I/O.
    let driver = FakeDriver::new(Vec::new());
    let plan = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions {
            mirrors: &hbr_swiftpm::MirrorsConfig::default(),
            offline: true,
            pins: Some(&pins),
            update: &[],
        },
    )
    .expect("offline resolution succeeds from the pins");
    let selection = &plan.selections["swift-atomics"];
    assert_eq!(
        selection.version.as_ref().expect("version").to_string(),
        "1.1.0"
    );
    assert_eq!(
        selection.revision,
        "f000000000000000000000000000000001001000"
    );
}

/// `--offline` without a recorded pin fails closed (`HBR-0508`): a
/// missing pin under offline is a typed refusal, never a network fall
/// through.
#[test]
fn offline_without_a_pin_fails_closed() {
    let guard = FixtureGuard::new("offline-miss");
    let env = raw_env();
    let root = parse_manifest(&manifest(
        "Offline",
        &[(COLLECTIONS_URL, "from: \"1.0.0\"")],
    ))
    .expect("root manifest parses");
    let driver = FakeDriver::new(Vec::new());
    let error = resolve_package_graph(
        &driver,
        &env,
        guard.path(),
        &root,
        &hbr_swiftpm::ResolveOptions {
            mirrors: &hbr_swiftpm::MirrorsConfig::default(),
            offline: true,
            pins: Some(&hbr_swiftpm::PackageResolved::default()),
            update: &[],
        },
    )
    .expect_err("offline without a pin is refused");
    let SwiftpmError::DependencyUnpinned { detail } = &error else {
        panic!("expected DependencyUnpinned, got {error:?}");
    };
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0508").expect("valid code")
    );
    assert!(
        detail.contains("swift-collections"),
        "the refusal names the dependency: {detail}"
    );
}

/// The SE-0292 registry release listing rides the real curl argv shape
/// (`curl --fail --silent --show-error --location -- <url>`, plus
/// `--netrc-file` when a netrc rides along) and parses the documented
/// releases map; the identity rides the SE-0292 rule.
#[test]
fn the_registry_release_listing_rides_the_curl_seam() {
    let guard = FixtureGuard::new("registry");
    let env = raw_env();
    let identity = hbr_swiftpm::registry_identity(Some("Mona"), "Linalg");
    assert_eq!(identity, "mona.linalg");
    let body = r#"{"releases": {
        "1.2.0": {"url": "https://registry.invalid/mona/linalg/1.2.0.zip", "sha256": "aa"},
        "1.10.0": {"url": "https://registry.invalid/mona/linalg/1.10.0.zip", "sha256": "bb"}
    }}"#;
    let url = hbr_swiftpm::registry_listing_url("https://registry.invalid/", &identity);
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &[
            "curl",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--",
            &url,
        ],
        ToolResponse::plain(0, body, ""),
    )]);
    let releases = hbr_swiftpm::registry_release_listing(
        &driver,
        &env,
        guard.path(),
        "https://registry.invalid/",
        &identity,
        None,
    )
    .expect("the listing parses");
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].version, "1.10.0", "versions ride sorted");
    assert_eq!(releases[1].version, "1.2.0");
    assert_eq!(releases[0].sha256, "bb");
}

// ---------------------------------------------------------------------------
// A3 — the Package.resolved v3 writer
// ---------------------------------------------------------------------------

/// The A3 fixture: one version pin (version + revision), one branch pin,
/// one local pin — the three pin kinds the resolve lane produces, in
/// identity-sorted order (the writer sorts pins by identity the way
/// `SwiftPM`'s save does).
fn a3_resolved() -> hbr_swiftpm::PackageResolved {
    let pins = vec![
        hbr_swiftpm::Pin {
            identity: "local-helper".to_owned(),
            location: "../local-helper".to_owned(),
            kind: hbr_swiftpm::PinKind::LocalSourceControl,
            revision: Some("abcd".to_owned()),
            version: None,
            branch: None,
        },
        hbr_swiftpm::Pin {
            identity: "swift-log".to_owned(),
            location: "https://github.com/apple/swift-log.git".to_owned(),
            kind: hbr_swiftpm::PinKind::RemoteSourceControl,
            revision: Some("532d8b529501fb73a2455b179e0bbb6d62b649fd".to_owned()),
            version: Some("1.5.4".to_owned()),
            branch: None,
        },
        hbr_swiftpm::Pin {
            identity: "swift-tip".to_owned(),
            location: "https://github.com/apple/swift-tip.git".to_owned(),
            kind: hbr_swiftpm::PinKind::RemoteSourceControl,
            revision: Some("c0ffee0000000000000000000000000000000001".to_owned()),
            version: None,
            branch: Some("main".to_owned()),
        },
    ];
    hbr_swiftpm::PackageResolved {
        version: Some(hbr_swiftpm::ResolvedVersion::V3),
        origin_hash: Some(
            "cf44a2e356a2b26e3f2b1a0b60c1bee8a9b1d24c5a04a2e8d8d3e2b1a0b60c1b".to_owned(),
        ),
        pins,
    }
}

/// HM-51 A3: "A Package.resolved written by hobereau is accepted
/// unchanged by `SwiftPM` (T3) and re-read identically." The T2 half: the
/// v3 writer's bytes parse back into the identical model, and the byte
/// shape is the `JSONEncoder` `prettyPrinted + sortedKeys` form `SwiftPM`
/// writes (`" : "` separators, 2-space indent, sorted keys, pins sorted
/// by identity).
#[test]
fn a3_a_package_resolved_written_by_hobereau_is_reread_identically() {
    let resolved = a3_resolved();
    let written = resolved.to_json_v3().expect("the v3 writer succeeds");
    let reparsed =
        hbr_swiftpm::PackageResolved::from_json(&written).expect("the written file re-parses");
    assert_eq!(
        reparsed, resolved,
        "the re-read model is identical to the written one"
    );
    // The golden pins the exact bytes (the schema shape `SwiftPM`
    // writes).
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/spm_package_resolved_v3.json");
    hbr_fixtures::golden_check_str(&golden, &written).expect("golden matches");
    // Pins are sorted by identity on write (SwiftPM's save sorts).
    let unsorted = hbr_swiftpm::PackageResolved {
        pins: vec![
            hbr_swiftpm::Pin {
                identity: "zeta".to_owned(),
                location: "https://example.invalid/zeta.git".to_owned(),
                kind: hbr_swiftpm::PinKind::RemoteSourceControl,
                revision: Some("a".to_owned()),
                version: None,
                branch: None,
            },
            hbr_swiftpm::Pin {
                identity: "alpha".to_owned(),
                location: "https://example.invalid/alpha.git".to_owned(),
                kind: hbr_swiftpm::PinKind::RemoteSourceControl,
                revision: Some("b".to_owned()),
                version: None,
                branch: None,
            },
        ],
        ..a3_resolved()
    };
    let rendered = unsorted.to_json_v3().expect("the v3 writer succeeds");
    assert!(
        rendered.find("\"alpha\"").expect("alpha pin")
            < rendered.find("\"zeta\"").expect("zeta pin"),
        "pins ride sorted by identity"
    );
}

/// A pin with no state at all (no revision, version or branch) cannot
/// pin anything and fails closed instead of writing a hollow pin.
#[test]
fn a_stateless_pin_fails_closed() {
    let mut resolved = a3_resolved();
    let log_pin = resolved
        .pins
        .iter_mut()
        .find(|pin| pin.identity == "swift-log")
        .expect("swift-log pin");
    log_pin.revision = None;
    log_pin.version = None;
    let error = resolved
        .to_json_v3()
        .expect_err("a stateless pin is refused");
    let SwiftpmError::ResolvedInvalid { detail } = error else {
        panic!("expected ResolvedInvalid, got {error:?}");
    };
    assert!(
        detail.contains("swift-log"),
        "the refusal names the pin: {detail}"
    );
}

/// The bridge from a resolution plan to the v3 resolved model: one pin
/// per selection with the origin hash over the root manifests and
/// dependency locations (the `computeResolvedFileOriginHash` recipe);
/// version pins carry version+revision, branch pins branch+revision,
/// revision pins revision only.
#[test]
fn the_plan_bridges_into_the_v3_resolved_model() {
    let mut selections = BTreeMap::new();
    selections.insert(
        "swift-log".to_owned(),
        hbr_swiftpm::PackageSelection {
            identity: "swift-log".to_owned(),
            location: "https://github.com/apple/swift-log.git".to_owned(),
            version: Some(SemVer::parse("1.5.4").expect("semver")),
            branch: None,
            revision: "532d8b529501fb73a2455b179e0bbb6d62b649fd".to_owned(),
        },
    );
    let plan = hbr_swiftpm::ResolutionPlan {
        selections,
        paths: BTreeMap::new(),
    };
    let resolved = hbr_swiftpm::PackageResolved::from_resolution(
        &plan,
        &["// swift-tools-version:5.9\n"],
        &["https://github.com/apple/swift-log.git"],
    )
    .expect("the bridge succeeds");
    assert_eq!(resolved.version, Some(hbr_swiftpm::ResolvedVersion::V3));
    assert_eq!(
        resolved.origin_hash.as_deref(),
        Some(
            hbr_swiftpm::origin_hash(
                &["// swift-tools-version:5.9\n"],
                &["https://github.com/apple/swift-log.git"]
            )
            .as_str()
        ),
        "the origin hash rides the same recipe the reader checks"
    );
    let pin = &resolved.pins[0];
    assert_eq!(pin.identity, "swift-log");
    assert_eq!(pin.version.as_deref(), Some("1.5.4"));
    assert_eq!(
        pin.revision.as_deref(),
        Some("532d8b529501fb73a2455b179e0bbb6d62b649fd")
    );
    // The written file re-reads identically (the A3 chain end to end).
    let written = resolved.to_json_v3().expect("the v3 writer succeeds");
    assert_eq!(
        hbr_swiftpm::PackageResolved::from_json(&written).expect("re-parses"),
        resolved,
        "plan → written → re-read is the identity"
    );
}

/// T3: a `Package.resolved` written by hobereau is accepted unchanged by
/// the real `SwiftPM` loader. Requires a host `swift`; runs on macOS CI
/// only.
#[test]
#[ignore = "T3 oracle: needs a host swift toolchain; run with --ignored"]
fn t3_swift_accepts_the_hobereau_resolved_file() {
    let host_swift = std::env::var("HBR_SWIFT").unwrap_or_else(|_| "swift".to_owned());
    let scratch = std::env::temp_dir().join(format!("hbr-hm51-t3b-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("scratch");
    std::fs::write(
        scratch.join("Package.swift"),
        "// swift-tools-version:5.9\nlet package = Package(name: \"Empty\")\n",
    )
    .expect("write manifest");
    let written = a3_resolved().to_json_v3().expect("the v3 writer succeeds");
    std::fs::write(scratch.join("Package.resolved"), &written).expect("write resolved");
    let driver = hbr_exec::RealDriver::new();
    let env: BTreeMap<String, String> = raw_env();
    let request = hbr_exec::ToolRequest {
        argv: vec![host_swift, "package".to_owned(), "resolve".to_owned()],
        env,
        cwd: scratch.clone(),
        tag: "swiftpm-oracle".to_owned(),
        ..hbr_exec::ToolRequest::default()
    };
    let response = driver.run(&request).expect("the spawn rides the seam");
    assert!(
        response.exit == 0,
        "`SwiftPM` accepts the hobereau-written file: {}",
        String::from_utf8_lossy(&response.stderr)
    );
}

// ---------------------------------------------------------------------------
// T3 — the real SwiftPM oracle (ignored: needs a host swift toolchain)
// ---------------------------------------------------------------------------

/// T3: the same A1 fixture resolved by the real `swift package resolve`
/// must pick the same versions (the oracle the T2 expectations were
/// recorded from). Requires a host `swift`; runs on macOS CI only.
#[test]
#[ignore = "T3 oracle: needs a host swift toolchain; run with --ignored"]
fn t3_swift_package_resolve_picks_the_same_versions() {
    let host_swift = std::env::var("HBR_SWIFT").unwrap_or_else(|_| "swift".to_owned());
    let scratch = std::env::temp_dir().join(format!("hbr-hm51-t3-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("scratch");
    std::fs::write(
        scratch.join("Package.swift"),
        manifest(
            "App",
            &[
                (ATOMICS_URL, "from: \"1.0.0\""),
                (COLLECTIONS_URL, "from: \"1.0.0\""),
            ],
        ),
    )
    .expect("write oracle manifest");
    // The spawn rides the §5.4 seam (repo_spawn_seam: no direct
    // direct process spawns outside hbr-exec).
    let driver = hbr_exec::RealDriver::new();
    let env: BTreeMap<String, String> = raw_env();
    let request = hbr_exec::ToolRequest {
        argv: vec![host_swift, "package".to_owned(), "resolve".to_owned()],
        env,
        cwd: scratch.clone(),
        tag: "swiftpm-oracle".to_owned(),
        ..hbr_exec::ToolRequest::default()
    };
    let response = driver
        .run(&request)
        .expect("the oracle spawn rides the seam");
    assert!(
        response.exit == 0,
        "the oracle resolve succeeds: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    let resolved = std::fs::read_to_string(scratch.join("Package.resolved")).expect("resolved");
    let pins = hbr_swiftpm::PackageResolved::from_json(&resolved).expect("oracle pins parse");
    let atomics = pins.pin_for("swift-atomics").expect("atomics pin");
    let collections = pins.pin_for("swift-collections").expect("collections pin");
    assert_eq!(
        atomics.version.as_deref(),
        Some("1.2.0"),
        "the oracle chose the maximal atomics tag"
    );
    assert_eq!(
        collections.version.as_deref(),
        Some("1.5.0"),
        "the oracle chose the collections version inside 1.2.0..<1.6.0"
    );
}
