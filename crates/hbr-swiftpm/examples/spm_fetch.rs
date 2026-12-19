//! HM-22 demo (milestones/HM-22.md): the resolution seam — `Package.resolved`
//! v1/v2/v3 in one model (A4), the git fetch through the [`ToolDriver`]
//! seam with a §A.6-scrubbed env into `<cache>/repos` (A3), the checkout
//! verified against the pinned revision (A1), the digest-keyed skip, the
//! fail-closed unpinned diagnostic (A2) and the originHash mismatch
//! warning. Uses fakes on Linux (§A.12 T2): the git work is scripted, the
//! seam contract is real.
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_fetch`

use std::collections::BTreeMap;
use std::path::Path;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    CheckoutLedger, PackageResolved, ResolvedDependency, load_manifest, resolve_checkouts,
};

/// The pinned revision the fake git reports for `rev-parse HEAD`.
const REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";

/// The manifest: one remote dependency, one local path dependency.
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

/// The v3 lockfile with a stale origin hash (the warn evidence).
const STALE_V3: &str = r#"{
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

/// A lockfile without the swift-log pin (the fail-closed evidence).
const EMPTY_V2: &str = r#"{ "pins" : [], "version" : 2 }"#;

/// A scripted git fake: clone and checkout succeed, `rev-parse HEAD`
/// reports the pinned revision — the immutable checkout the seam verifies.
fn fake_git() -> FakeDriver {
    FakeDriver::new(vec![
        ScriptStep::new(&["git", "clone"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(&["git", "checkout"], ToolResponse::plain(0, "", Vec::new())),
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
        ),
    ])
}

fn raw_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());
    env.insert(
        "HBR_JUNK".to_owned(),
        "must-never-reach-the-child".to_owned(),
    );
    env
}

/// A2: an unpinned remote dependency fails closed with the fix naming
/// `hobereau resolve` — before any subprocess runs.
fn demo_fail_closed(manifest: &hbr_swiftpm::PackageManifest, root: &Path, repos: &Path) {
    let unpinned = PackageResolved::from_json(EMPTY_V2).expect("the empty lockfile parses");
    let mut empty_ledger = CheckoutLedger::new();
    let error = resolve_checkouts(
        &fake_git(),
        root,
        &raw_env(),
        manifest,
        &unpinned,
        repos,
        &mut empty_ledger,
    )
    .expect_err("the unpinned remote dependency fails closed");
    println!(
        "fail closed:\n  {}\n",
        hbr_diag::render_human(&error.diagnostic())
    );
}

/// A1 + A3: the pinned resolve fetches through the seam and verifies the
/// checkout revision; the digest hit then skips the fetch — zero calls.
fn demo_fetch(manifest: &hbr_swiftpm::PackageManifest, resolved: &PackageResolved) {
    let root = Path::new("/tmp/hbr-spm-fetch-demo-root");
    let repos = Path::new("/tmp/hbr-spm-fetch-demo-repos");
    let driver = fake_git();
    let mut ledger = CheckoutLedger::new();
    let first = resolve_checkouts(
        &driver,
        root,
        &raw_env(),
        manifest,
        resolved,
        repos,
        &mut ledger,
    )
    .expect("the pinned dependency resolves");
    for dependency in &first.dependencies {
        match dependency {
            ResolvedDependency::Local { identity, path } => {
                println!("local   {identity:<10} path {path} (no pin, no fetch)");
            }
            ResolvedDependency::Pinned {
                identity,
                url,
                revision,
                checkout,
                fetched,
            } => {
                println!("pinned  {identity:<10} {revision} @ {}", checkout.display());
                println!("           url {url}, fetched: {fetched}");
            }
        }
    }
    println!(
        "\nfirst resolve: {} git invocation(s) through `ToolDriver`, env keys {:?}",
        driver.invocations().len(),
        driver
            .invocations()
            .first()
            .map(|req| req.env.keys().collect::<Vec<_>>())
    );
    assert!(
        driver
            .invocations()
            .iter()
            .all(|req| !req.env.contains_key("HBR_JUNK")),
        "the scrubbed env never carries HBR_* into the child"
    );

    let again = resolve_checkouts(
        &driver,
        root,
        &raw_env(),
        manifest,
        resolved,
        repos,
        &mut ledger,
    )
    .expect("the ledger hit resolves without subprocess calls");
    // Same identities and checkouts; only the fetched flag differs.
    for (second, one) in again.dependencies.iter().zip(&first.dependencies) {
        match (second, one) {
            (
                ResolvedDependency::Pinned {
                    identity, checkout, ..
                },
                ResolvedDependency::Pinned {
                    identity: first_identity,
                    checkout: first_checkout,
                    ..
                },
            ) => {
                assert_eq!(identity, first_identity);
                assert_eq!(checkout, first_checkout);
            }
            (second, one) => assert_eq!(second, one, "the local dependency is stable"),
        }
    }
    assert_eq!(ledger.len(), 1, "the ledger holds the verified checkout");
    println!(
        "second resolve: checkout digest matches the pin — fetch skipped, ledger holds \
         {ledger_len} checkout(s)",
        ledger_len = ledger.len()
    );
}

/// A4 + the origin-hash warn: the v3 lockfile parses into the one model
/// and the stale `originHash` produces the warning diagnostic.
fn demo_origin_hash(resolved: &PackageResolved) {
    println!(
        "lockfile: {} pin(s), origin hash {}",
        resolved.pins.len(),
        match &resolved.origin_hash {
            Some(hash) => hash[..12].to_owned(),
            None => "<none>".to_owned(),
        }
    );
    let warning = resolved
        .check_origin_hash(&[MANIFEST], &[])
        .expect("the stale origin hash warns");
    println!(
        "originHash warning:\n  {}\n",
        hbr_diag::render_human(&warning)
    );
}

fn main() {
    let root = Path::new("/tmp/hbr-spm-fetch-demo-root");
    let repos = Path::new("/tmp/hbr-spm-fetch-demo-repos");
    let manifest = load_manifest(
        &fake_git(),
        root,
        &raw_env(),
        MANIFEST,
        "demo-toolchain-fingerprint",
        &mut hbr_swiftpm::DumpCache::new(),
    )
    .expect("the declarative manifest parses with zero subprocess calls");
    assert_eq!(manifest.manifest.name, "Fetcher");

    // A4: the v3 lockfile parses into the one model, and the stale
    // originHash warns (HM-22 scope).
    let resolved = PackageResolved::from_json(STALE_V3).expect("the v3 lockfile parses");
    demo_origin_hash(&resolved);
    demo_fail_closed(&manifest.manifest, root, repos);
    demo_fetch(&manifest.manifest, &resolved);
}
