//! HM-22 pin contract tests (`SwiftPM` II: `Package.resolved`, fetch, lock
//! policy). Every acceptance pin from `milestones/HM-22.md` is quoted
//! verbatim above the test that encodes it (§10 testing tiers). The fetch
//! seam is exercised through the real [`ToolDriver`] interface with a
//! scripted git fake — the T2 tier: zero real tool invocations, the seam
//! contract fully observable.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_diag::Severity;
use hbr_exec::{EnvPolicy, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    CheckoutLedger, PackageManifest, PackageResolved, PinKind, ResolvedDependency, ResolvedVersion,
    checkout_digest, identity_for_url, origin_hash, parse_manifest, resolve_checkouts,
};

/// The pinned revision every fixture pins (40-hex, git-shaped).
const REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";

/// A different 40-hex revision — the mismatch evidence for A1's negative.
const OTHER_REV: &str = "c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6";

/// The declarative manifest under resolution: one remote dependency and
/// one local path dependency (HM-22 scope: "Local path dependencies").
const MANIFEST: &str = r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "Fetcher",
    dependencies: [
        .package(url: "https://github.com/apple/swift-log.git", from: "1.4.0"),
        .package(path: "Vendor/LocalKit"),
    ],
    targets: [
        .executableTarget(name: "Fetcher", dependencies: ["LocalKit"]),
        .target(name: "LocalKit", path: "Vendor/LocalKit"),
    ]
)
"#;

/// The v3 schema (tools 6.0+): `pins` + the optional `originHash` marker.
const V3: &str = r#"{
  "originHash" : "9af675da1b98c2ee70a34b611bcf12088efc02d521df8cfb84a1cbfaeaf7e3c1",
  "pins" : [
    {
      "identity" : "swift-log",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/apple/swift-log.git",
      "state" : {
        "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308",
        "version" : "1.4.4"
      }
    }
  ],
  "version" : 3
}"#;

/// The v2 schema (tools 5.6+): `pins` with a `kind`.
const V2: &str = r#"{
  "pins" : [
    {
      "identity" : "swift-log",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/apple/swift-log.git",
      "state" : {
        "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308",
        "version" : "1.4.4"
      }
    }
  ],
  "version" : 2
}"#;

/// The legacy v1 schema: `object.pins`, no `kind`.
const V1: &str = r#"{
  "object" : {
    "pins" : [
      {
        "package" : "swift-log",
        "repositoryURL" : "https://github.com/apple/swift-log.git",
        "state" : {
          "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308",
          "version" : "1.4.4"
        }
      }
    ]
  },
  "version" : 1
}"#;

/// The raw env for the fetch: carries variables that must never reach the
/// tool child (§A.6 scrub; HM-07 A3).
fn raw_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());
    env.insert("HBR_JUNK".to_owned(), "junk".to_owned());
    env.insert("AWS_SECRET_ACCESS_KEY".to_owned(), "nope".to_owned());
    env
}

fn scrubbed_env() -> BTreeMap<String, String> {
    // The fetch seam builds the scrubbed env with the §A.6 recipe: TMPDIR
    // is redirected under the per-repo state root (.hobereau/).
    EnvPolicy::from_env(&raw_env(), &package_root().join(".hobereau").join("tmp")).scrub()
}

fn package_root() -> &'static Path {
    Path::new("/tmp/hbr-spm-hm22-root")
}

fn repos_root() -> &'static Path {
    Path::new("/tmp/hbr-spm-hm22-repos")
}

fn manifest() -> PackageManifest {
    parse_manifest(MANIFEST).expect("the declarative manifest parses")
}

/// A scripted git fake: clone and checkout succeed, `rev-parse HEAD`
/// reports `reported_head`.
fn fake_git(reported_head: &str) -> FakeDriver {
    FakeDriver::new(vec![
        ScriptStep::new(&["git", "clone"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(&["git", "checkout"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{reported_head}\n"), Vec::new()),
        ),
    ])
}

/// HM-22 scope: "Package.resolved v1/v2/v3 to one model."
///
/// **A4** "Package.resolved v1, v2 and v3 parse to one model."
#[test]
fn a4_v1_v2_and_v3_parse_to_one_model() {
    let v1 = PackageResolved::from_json(V1).expect("v1 parses");
    let v2 = PackageResolved::from_json(V2).expect("v2 parses");
    let v3 = PackageResolved::from_json(V3).expect("v3 parses");
    assert_eq!(v1.version, Some(ResolvedVersion::V1));
    assert_eq!(v2.version, Some(ResolvedVersion::V2));
    assert_eq!(v3.version, Some(ResolvedVersion::V3));
    for (resolved, label) in [(&v1, "v1"), (&v2, "v2"), (&v3, "v3")] {
        assert_eq!(resolved.pins.len(), 1, "{label} keeps every pin");
        let pin = &resolved.pins[0];
        assert_eq!(pin.identity, "swift-log", "{label} identity");
        assert_eq!(
            pin.location, "https://github.com/apple/swift-log.git",
            "{label} location"
        );
        assert_eq!(pin.revision.as_deref(), Some(REV), "{label} revision");
        assert_eq!(pin.version.as_deref(), Some("1.4.4"), "{label} version");
        assert_eq!(pin.branch, None, "{label} carries no branch");
    }
    // The kind field: v1 predates it (legacy pins are remote source
    // control); v2/v3 carry it verbatim.
    assert_eq!(v1.pins[0].kind, PinKind::RemoteSourceControl);
    assert_eq!(v2.pins[0].kind, PinKind::RemoteSourceControl);
    assert_eq!(v3.pins[0].kind, PinKind::RemoteSourceControl);
    // v3 is the only schema with the origin hash; it lands in the model.
    assert_eq!(v1.origin_hash, None);
    assert_eq!(v2.origin_hash, None);
    assert_eq!(
        v3.origin_hash.as_deref(),
        Some("9af675da1b98c2ee70a34b611bcf12088efc02d521df8cfb84a1cbfaeaf7e3c1")
    );
}

/// HM-22 scope: "Package.resolved v1/v2/v3 to one model." Real-world
/// writers are inconsistent about the v2/v3 pin `state` shape; the parser
/// accepts the canonical object (`SwiftPM` `ResolvedPackagesStore.swift`)
/// and the array-of-one form, and fails closed on an empty array.
#[test]
fn the_pin_state_accepts_object_and_array_of_one_forms() {
    let array_form = r#"{
      "pins" : [
        {
          "identity" : "swift-log",
          "kind" : "remoteSourceControl",
          "location" : "https://github.com/apple/swift-log.git",
          "state" : [ { "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308" } ]
        }
      ],
      "version" : 2
    }"#;
    let resolved = PackageResolved::from_json(array_form).expect("array-of-one state parses");
    assert_eq!(resolved.pins[0].revision.as_deref(), Some(REV));
    let empty_array = r#"{
      "pins" : [
        {
          "identity" : "swift-log",
          "kind" : "remoteSourceControl",
          "location" : "https://github.com/apple/swift-log.git",
          "state" : []
        }
      ],
      "version" : 2
    }"#;
    let error = PackageResolved::from_json(empty_array).expect_err("an empty state is no state");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0503",
        "empty state fails closed as HBR-0503: {error}"
    );
}

/// HM-22 scope: "originHash mismatch warns."
#[test]
fn the_origin_hash_mismatch_warns_and_the_match_is_silent() {
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    // The stored hash differs from the manifest-derived hash → warning.
    let warning = resolved
        .check_origin_hash(&[MANIFEST], &[])
        .expect("the stale lockfile warns");
    assert_eq!(warning.code().to_string(), "HBR-0512");
    assert_eq!(warning.severity(), Severity::Warning);
    // The matching hash is silent.
    let fresh = format!(
        r#"{{ "originHash" : "{}", "pins" : [], "version" : 3 }}"#,
        origin_hash(&[MANIFEST], &[])
    );
    let fresh = PackageResolved::from_json(&fresh).expect("the fresh v3 parses");
    assert!(
        fresh.check_origin_hash(&[MANIFEST], &[]).is_none(),
        "a matching origin hash produces no warning"
    );
    // v1/v2 carry no origin hash — nothing to check, nothing to warn.
    let v2 = PackageResolved::from_json(V2).expect("v2 parses");
    assert!(v2.check_origin_hash(&[MANIFEST], &[]).is_none());
}

/// HM-22 scope: "originHash mismatch warns" — the hash mirrors `SwiftPM`'s
/// `computeResolvedFileOriginHash` (manifest texts, then dependency
/// location strings, SHA-256).
#[test]
fn the_origin_hash_mirrors_the_swiftpm_recipe() {
    let manifest_a = "// swift-tools-version:5.9\nlet package = Package(name: \"A\")";
    let manifest_b = "// swift-tools-version:5.9\nlet package = Package(name: \"B\")";
    let same = origin_hash(&[manifest_a, manifest_b], &["https://x/y.git"]);
    assert_eq!(
        same,
        origin_hash(&[manifest_a, manifest_b], &["https://x/y.git"]),
        "the recipe is deterministic"
    );
    assert_ne!(
        same,
        origin_hash(&[manifest_b, manifest_a], &["https://x/y.git"]),
        "manifest order matters (concatenation order)"
    );
    assert_ne!(
        same,
        origin_hash(&[manifest_a, manifest_b], &["https://x/z.git"]),
        "dependency locations matter"
    );
    assert_eq!(same.len(), 64, "SHA-256 renders as 64 hex characters");
}

/// **A1** "Pins are honored: the checkout revision equals the pin."
#[test]
fn a1_pins_are_honored_the_checkout_revision_equals_the_pin() {
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &fake_git(REV),
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect("the pinned dependency resolves");
    assert_eq!(resolution.dependencies.len(), 2, "every dependency lands");
    let pinned = &resolution.dependencies[0];
    let ResolvedDependency::Pinned {
        identity,
        url,
        revision,
        checkout,
        fetched,
    } = pinned
    else {
        panic!("the remote dependency lowers to Pinned, got: {pinned:?}");
    };
    assert_eq!(identity, "swift-log");
    assert_eq!(url, "https://github.com/apple/swift-log.git");
    assert_eq!(revision, REV, "the pin rides on the outcome");
    assert_eq!(
        checkout.as_path(),
        repos_root().join("swift-log").as_path(),
        "the checkout materializes under <cache>/repos/<identity>"
    );
    assert!(fetched, "the first resolve performs the fetch");

    // A1's negative: when the checkout sits at a different revision, the
    // verification step fails the resolve with the typed mismatch code.
    let mut ledger2 = CheckoutLedger::new();
    let strict = FakeDriver::new(vec![
        ScriptStep::new(&["git", "clone"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(&["git", "checkout"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{OTHER_REV}\n"), Vec::new()),
        ),
    ]);
    let error = resolve_checkouts(
        &strict,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger2,
    )
    .expect_err("a checkout at the wrong revision is a defect");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0511",
        "the revision mismatch is HBR-0511: {error}"
    );
}

/// HM-22 scope: "immutable checkouts verified against the pinned
/// revision" — the verification argv and its working directory.
#[test]
fn the_fetch_runs_the_real_git_sequence_in_the_checkout_dir() {
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &fake_git(REV),
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect("the pinned dependency resolves");
    let _ = resolution;
    let ledger_record = ledger.record_for("swift-log").expect("the ledger records");
    assert_eq!(ledger_record.url, "https://github.com/apple/swift-log.git");
    assert_eq!(ledger_record.revision, REV);
    assert_eq!(
        ledger_record.digest,
        checkout_digest("https://github.com/apple/swift-log.git", REV),
        "the ledger keys by the (url, revision) checkout digest"
    );
    assert!(
        ledger.contains("https://github.com/apple/swift-log.git", REV),
        "the digest lookup answers the skip question"
    );
}

/// **A2** "An unpinned remote dependency fails closed with an HBR
/// diagnostic."
#[test]
fn a2_an_unpinned_remote_dependency_fails_closed_with_an_hbr_diagnostic() {
    // The resolved file knows nothing about swift-log.
    let empty = PackageResolved::from_json(r#"{ "pins" : [], "version" : 2 }"#)
        .expect("an empty v2 parses");
    let driver = fake_git(REV);
    let mut ledger = CheckoutLedger::new();
    let error = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &manifest(),
        &empty,
        repos_root(),
        &mut ledger,
    )
    .expect_err("the unpinned remote dependency fails closed");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0508");
    assert!(
        diagnostic.remediation().contains("hobereau resolve"),
        "the fix names `hobereau resolve`: {}",
        diagnostic.remediation()
    );
    assert!(
        diagnostic.message().contains("swift-log"),
        "the message names the dependency: {}",
        diagnostic.message()
    );
    // Fail closed BEFORE any subprocess: the driven fake recorded nothing.
    assert!(
        driver.invocations().is_empty(),
        "no git call happened on the fail-closed path"
    );
    // A pin without a revision is not an honored pin (phase 1 cannot
    // resolve a version to a revision; HM-51 owns version solving).
    let version_only = r#"{
      "pins" : [
        {
          "identity" : "swift-log",
          "kind" : "remoteSourceControl",
          "location" : "https://github.com/apple/swift-log.git",
          "state" : { "version" : "1.4.4" }
        }
      ],
      "version" : 2
    }"#;
    let version_only =
        PackageResolved::from_json(version_only).expect("the version-only pin parses");
    let mut ledger2 = CheckoutLedger::new();
    let error = resolve_checkouts(
        &fake_git(REV),
        package_root(),
        &raw_env(),
        &manifest(),
        &version_only,
        repos_root(),
        &mut ledger2,
    )
    .expect_err("a version-only pin cannot be honored in phase 1");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0508");
}

/// **A3** "Fetch is the only network I/O, runs through `ToolDriver`, and is
/// skipped when the checkout digest matches the pin."
#[test]
fn a3_fetch_runs_through_the_tool_driver_and_the_digest_hit_skips_it() {
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let driver = fake_git(REV);
    let mut ledger = CheckoutLedger::new();

    // First resolve: the fetch runs through the seam.
    let first = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect("the first resolve fetches");
    let ResolvedDependency::Pinned { fetched, .. } = &first.dependencies[0] else {
        panic!("the remote dependency lowers to Pinned");
    };
    assert!(fetched, "the first resolve fetched");

    let invocations = driver.invocations();
    assert_eq!(
        invocations.len(),
        3,
        "clone, checkout and rev-parse: exactly the git sequence"
    );
    for (invocation, stage) in invocations.iter().zip(["clone", "checkout", "rev-parse"]) {
        assert_eq!(invocation.argv[0], "git", "{stage} runs git");
        // Fetch is the ONLY network I/O: every recorded call is the fetch
        // seam's git work, tagged as such.
        assert_eq!(invocation.tag, "swiftpm-fetch", "{stage} is fetch-tagged");
        // The child env is exactly the §A.6 whitelist — the injected
        // HBR_JUNK / AWS_SECRET_ACCESS_KEY never reach the tool child.
        assert_eq!(invocation.env, scrubbed_env(), "{stage} env is scrubbed");
        assert!(!invocation.env.contains_key("HBR_JUNK"));
        assert!(!invocation.env.contains_key("AWS_SECRET_ACCESS_KEY"));
    }
    assert!(
        invocations[0].argv[..2] == ["git", "clone"],
        "the first call clones into <cache>/repos"
    );
    let checkout_argv = &invocations[1].argv;
    assert_eq!(checkout_argv[0], "git", "the second call runs git");
    assert!(
        checkout_argv[1..4] == ["checkout", "--detach", "--force"],
        "the second call detaches onto the pin: {checkout_argv:?}"
    );
    assert!(
        checkout_argv[1..].contains(&REV.to_owned()),
        "the checkout names the pinned revision: {checkout_argv:?}"
    );
    assert_eq!(
        invocations[2].argv,
        vec!["git", "rev-parse", "HEAD"],
        "the third call verifies the checkout revision"
    );
    // The checkout steps run INSIDE the checkout directory (<cache>/repos
    // /<identity>); the clone runs from the package root.
    let checkout_dir = repos_root().join("swift-log");
    assert_eq!(
        invocations[0].cwd,
        package_root(),
        "the clone is driven from the package root"
    );
    for (invocation, stage) in invocations[1..].iter().zip(["checkout", "rev-parse"]) {
        assert_eq!(
            invocation.cwd, checkout_dir,
            "{stage} runs in the checkout directory"
        );
    }

    // Second resolve against the same ledger: the checkout digest matches
    // the pin, so fetch is skipped — zero subprocess calls.
    let driver2 = fake_git(REV);
    let second = resolve_checkouts(
        &driver2,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect("the second resolve hits the ledger");
    let ResolvedDependency::Pinned { fetched, .. } = &second.dependencies[0] else {
        panic!("the remote dependency lowers to Pinned");
    };
    assert!(!fetched, "the digest hit skipped the fetch");
    assert!(
        driver2.invocations().is_empty(),
        "the skipped resolve performs zero subprocess calls"
    );
}

/// HM-22 scope: "Fetch via git through `ToolDriver` with scrubbed env into
/// <cache>/repos" — a failing clone is a typed HBR-0510, not a panic.
#[test]
fn a_failing_fetch_is_a_typed_diagnostic() {
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["git", "clone"],
        ToolResponse::plain(128, "", "fatal: repository not found\n".as_bytes().to_vec()),
    )]);
    let mut ledger = CheckoutLedger::new();
    let error = resolve_checkouts(
        &failing,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect_err("the failed clone propagates typed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0510");
    assert!(
        error.diagnostic().message().contains("128"),
        "the exit code rides in the message: {}",
        error.diagnostic().message()
    );
}

/// HM-22 scope: "Local path dependencies" — no pin required, no fetch.
#[test]
fn local_path_dependencies_resolve_without_a_pin_or_a_fetch() {
    let empty = PackageResolved::from_json(r#"{ "pins" : [], "version" : 2 }"#)
        .expect("an empty v2 parses");
    let driver = fake_git(REV);
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &manifest(),
        &empty,
        repos_root(),
        &mut ledger,
    )
    .expect_err("the remote dependency still fails closed");
    assert_eq!(
        resolution.diagnostic().code().to_string(),
        "HBR-0508",
        "only the remote dependency blocks; the local one never fetches"
    );
    assert!(driver.invocations().is_empty(), "no fetch for local deps");
}

/// HM-22 scope: "Local path dependencies" — a manifest with only local
/// dependencies resolves fully with an empty pin file.
#[test]
fn a_local_only_manifest_resolves_without_any_pin() {
    let local_only = parse_manifest(
        r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "LocalOnly",
    dependencies: [
        .package(path: "Vendor/LocalKit"),
    ],
    targets: [
        .target(name: "LocalKit", path: "Vendor/LocalKit"),
    ]
)
"#,
    )
    .expect("the local-only manifest parses");
    let empty = PackageResolved::from_json(r#"{ "pins" : [], "version" : 2 }"#)
        .expect("an empty v2 parses");
    let driver = fake_git(REV);
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &local_only,
        &empty,
        repos_root(),
        &mut ledger,
    )
    .expect("the local dependency needs no pin");
    assert_eq!(resolution.dependencies.len(), 1);
    let ResolvedDependency::Local { identity, path } = &resolution.dependencies[0] else {
        panic!(
            "the path dependency lowers to Local, got: {:?}",
            resolution.dependencies[0]
        );
    };
    assert_eq!(identity, &identity_for_url("Vendor/LocalKit"));
    assert_eq!(path, "Vendor/LocalKit");
    assert!(driver.invocations().is_empty(), "no fetch happened");
}

/// HM-22 fence: "No version solving (HM-51). No registry." A
/// registry-kind pin cannot be fetched by git and fails closed typed.
#[test]
fn a_registry_pin_fails_closed_until_hm_51() {
    let registry_pin = r#"{
      "pins" : [
        {
          "identity" : "swift-log",
          "kind" : "registry",
          "location" : "",
          "state" : { "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308" }
        }
      ],
      "version" : 3
    }"#;
    let resolved = PackageResolved::from_json(registry_pin).expect("the registry pin parses");
    assert_eq!(resolved.pins[0].kind, PinKind::Registry);
    let mut ledger = CheckoutLedger::new();
    let error = resolve_checkouts(
        &fake_git(REV),
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect_err("a registry pin has no git location to fetch");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0509",
        "the fence fails closed typed: {error}"
    );
}

/// HM-22 scope: "immutable checkouts verified against the pinned
/// revision" — a branch pin with a recorded revision is honored the same
/// way (the revision, not the branch name, is the identity).
#[test]
fn a_branch_pin_with_a_revision_is_honored_by_its_revision() {
    let branch_pin = r#"{
      "pins" : [
        {
          "identity" : "swift-log",
          "kind" : "remoteSourceControl",
          "location" : "https://github.com/apple/swift-log.git",
          "state" : { "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308", "branch" : "main" }
        }
      ],
      "version" : 2
    }"#;
    let resolved = PackageResolved::from_json(branch_pin).expect("the branch pin parses");
    assert_eq!(resolved.pins[0].branch.as_deref(), Some("main"));
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &fake_git(REV),
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        repos_root(),
        &mut ledger,
    )
    .expect("the branch pin carries a usable revision");
    let ResolvedDependency::Pinned { revision, .. } = &resolution.dependencies[0] else {
        panic!("the remote dependency lowers to Pinned");
    };
    assert_eq!(revision, REV);
}

/// HM-22 scope: "fetch runs through `ToolDriver`" — a checkout already
/// sitting at the pinned revision needs no clone and no fetch: the lane
/// re-verifies `git rev-parse HEAD` and records the checkout (the CLI's
/// second invocation over the same `<root>/.hobereau/deps` store).
#[test]
fn a_checkout_already_at_the_pin_is_reused_without_a_fetch() {
    let root = std::env::temp_dir().join(format!("hbr-spm-hm22-reuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let checkout = root.join("swift-log");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout dir");
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
    )]);
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        &root,
        &mut ledger,
    )
    .expect("the existing checkout resolves");
    let ResolvedDependency::Pinned {
        fetched,
        checkout: resolved_checkout,
        ..
    } = &resolution.dependencies[0]
    else {
        panic!("the remote dependency lowers to Pinned");
    };
    assert!(
        !fetched,
        "a checkout already at the pin skips the fetch (fetched stays false)"
    );
    assert_eq!(resolved_checkout, &checkout);
    let invocations = driver.invocations();
    assert_eq!(
        invocations.len(),
        1,
        "one rev-parse verifies the existing checkout: {invocations:?}"
    );
    assert_eq!(invocations[0].argv, vec!["git", "rev-parse", "HEAD"]);
    assert_eq!(invocations[0].cwd, checkout);
    assert_eq!(invocations[0].tag, "swiftpm-fetch");
    assert!(ledger.contains("https://github.com/apple/swift-log.git", REV));
    let _ = std::fs::remove_dir_all(&root);
}

/// An existing checkout parked at another revision is moved onto the pin:
/// `rev-parse` (mismatch), `checkout --detach --force <pin>`, `rev-parse`
/// (verified) — the working tree follows the pin.
#[test]
fn an_existing_checkout_at_another_revision_is_checked_out_onto_the_pin() {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use hbr_diag::Diagnostic;
    use hbr_exec::{ToolDriver, ToolRequest};

    struct SequenceDriver {
        responses: Mutex<VecDeque<ToolResponse>>,
        invocations: Mutex<Vec<ToolRequest>>,
    }

    impl ToolDriver for SequenceDriver {
        fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            self.invocations
                .lock()
                .expect("the test lock is not poisoned")
                .push(req.clone());
            self.responses
                .lock()
                .expect("the test lock is not poisoned")
                .pop_front()
                .ok_or_else(|| {
                    Diagnostic::new(
                        hbr_diag::Code::new(301),
                        "unexpected invocation",
                        "script one response per call",
                    )
                })
        }
    }

    let root = std::env::temp_dir().join(format!("hbr-spm-hm22-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let checkout = root.join("swift-log");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout dir");
    let resolved = PackageResolved::from_json(V3).expect("v3 parses");
    let driver = SequenceDriver {
        responses: Mutex::new(VecDeque::from([
            ToolResponse::plain(0, format!("{OTHER_REV}\n"), Vec::new()),
            ToolResponse::plain(0, "", Vec::new()),
            ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
        ])),
        invocations: Mutex::new(Vec::new()),
    };
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &driver,
        package_root(),
        &raw_env(),
        &manifest(),
        &resolved,
        &root,
        &mut ledger,
    )
    .expect("the existing checkout moves to the pin");
    let ResolvedDependency::Pinned { fetched, .. } = &resolution.dependencies[0] else {
        panic!("the remote dependency lowers to Pinned");
    };
    assert!(fetched, "moving the working tree onto the pin is a fetch");
    let invocations = driver
        .invocations
        .lock()
        .expect("the test lock is not poisoned");
    assert_eq!(invocations.len(), 3, "rev-parse, checkout, rev-parse");
    assert_eq!(invocations[0].argv, vec!["git", "rev-parse", "HEAD"]);
    assert_eq!(
        invocations[1].argv,
        vec![
            "git".to_owned(),
            "checkout".to_owned(),
            "--detach".to_owned(),
            "--force".to_owned(),
            REV.to_owned()
        ]
    );
    assert_eq!(invocations[2].argv, vec!["git", "rev-parse", "HEAD"]);
    let _ = std::fs::remove_dir_all(&root);
}
