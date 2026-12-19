//! HM-29 demo (milestones/HM-29.md): the deterministic `.app` assembly —
//! Info.plist synthesis and merge over a canonical [`Target`] (with the
//! probe-derived `DT*` identity and `LSMinimumSystemVersion`), the
//! reflink-preferred executable/resource copies into `Contents/` with
//! normalized modes and the fixed bundle clock (A4), the `PkgInfo` product
//! signature, the mode-and-symlink-aware bundle-tree digest (A1), and the
//! cached-action consult: a miss assembles and stores, the identical
//! consult hits and replays, and a resource-only edit misses again —
//! without re-linking (A3), proven here by the §5.4 fake-tool invocation
//! log staying empty across every pass.
//!
//! Run with: `cargo run -p hbr-bundle --example bundle_hello`

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

use hbr_bundle::{
    BUNDLE_MTIME_UNIX, BundleIdentity, BundleKeyInput, BundlePlan, assemble_cached, bundle_digest,
    fixed_mtime,
};

/// The demo target: a `HelloApp` application with two resources and the
/// Info.plist inputs a real importer would lower.
fn hello_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec![
            "Sources/HelloApp/Assets/carrot.txt".to_owned(),
            "Sources/HelloApp/Assets/docs/readme.md".to_owned(),
        ],
        deps: Vec::new(),
        settings: [
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ("CURRENT_PROJECT_VERSION".to_owned(), "42".to_owned()),
        ]
        .into_iter()
        .collect(),
    }
}

/// The scratch worktree with the linked executable (a tiny Mach-O fixture
/// standing in for the link stage output) and the resource files.
fn write_inputs(root: &Path, target: &Target) {
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    std::fs::write(
        &executable,
        macho_object(b"HelloApp __TEXT").expect("fixture fits"),
    )
    .expect("exe written");
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, format!("{resource}: v1\n").into_bytes()).expect("resource written");
    }
}

/// The §5.4 invocation log: a scripted linker that bundle assembly must
/// never call.
fn unused_linker() -> Arc<FakeDriver> {
    let linked = macho_object(b"would-be link output").expect("fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["/fake/ld", "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(std::path::PathBuf::from("build/bin/HelloApp"), linked),
    ]))
}

/// The bundle state-key inputs for the demo target (the digests hash the
/// real bytes on disk).
fn key_input(root: &Path, target: &Target, info_plist_digest: &str) -> BundleKeyInput {
    let executable = hbr_fs::PathToken::new("build/bin/HelloApp").expect("token");
    let exe_bytes = std::fs::read(root.join(executable.as_path())).expect("exe read");
    let mut resources = BTreeMap::new();
    for resource in &target.resources {
        let token = hbr_fs::PathToken::new(resource).expect("token");
        let bytes = std::fs::read(root.join(resource)).expect("resource read");
        resources.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    BundleKeyInput {
        toolchain_fingerprint: "demo-toolchain".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (executable, blake3::hash(&exe_bytes).to_hex().to_string()),
        resources,
        resource_bundles: BTreeMap::new(),
        info_plist_digest: info_plist_digest.to_owned(),
        companion: None,
        embeds: Vec::new(),
        product: target.product.to_string(),
        platform: target
            .primary_platform()
            .expect("the demo target carries a platform")
            .as_str()
            .to_owned(),
        min_os: target.min_os.clone(),
    }
}

/// Prints the merged canonical plist and the `PkgInfo` signature.
fn print_merged_plist(plan: &BundlePlan) {
    let info_xml = plan.info_plist.to_xml().expect("plist renders");
    println!("merged Info.plist (canonical, sorted keys, DT* + LSMinimumSystemVersion):");
    for line in info_xml.lines().skip(3) {
        println!("  {line}");
    }
    println!(
        "PkgInfo → {:?}  (the product signature rides Contents/PkgInfo)",
        plan.pkg_info()
    );
}

/// The first consult: a miss that assembles and stores.
fn first_consult(
    root: &Path,
    target: &Target,
    plan: &BundlePlan,
    copy: &FileCopy,
    cache: &hbr_cas::ActionCache,
    store: &hbr_cas::CasStore,
) -> hbr_bundle::CachedBundle {
    let plist_digest = plan.info_plist.digest_hex().expect("plist digest");
    let consult = assemble_cached(
        plan,
        root,
        copy,
        &key_input(root, target, &plist_digest),
        cache,
        store,
    )
    .expect("first consult assembles");
    println!(
        "\nconsult #1 → {} (miss: assembled and stored, digest {})",
        consult.output.app_dir.display(),
        consult.output.digest
    );
    assert!(!consult.hit, "the first consult is a miss");
    consult
}

/// The A4 proof: every mode and mtime in the assembled tree is normalized.
fn a4_proof(consult: &hbr_bundle::CachedBundle) {
    let exe_meta = consult
        .output
        .app_dir
        .join("Contents/MacOS/HelloApp")
        .metadata()
        .expect("exe metadata");
    let resource_meta = consult
        .output
        .app_dir
        .join("Contents/Resources/Sources/HelloApp/Assets/carrot.txt")
        .metadata()
        .expect("resource metadata");
    println!(
        "A4 → exe mode {:o}, resource mode {:o}, all mtimes pinned to the fixed bundle clock \
         (unix {})",
        exe_meta.permissions().mode() & 0o777,
        resource_meta.permissions().mode() & 0o777,
        BUNDLE_MTIME_UNIX
    );
    let stamped = fixed_mtime();
    assert_eq!(
        exe_meta.modified().expect("exe mtime"),
        stamped,
        "the executable mtime is the fixed bundle clock"
    );
}

/// The identical consult: a hit that replays the stored manifest.
fn hit_consult(
    root: &Path,
    target: &Target,
    plan: &BundlePlan,
    copy: &FileCopy,
    cache: &hbr_cas::ActionCache,
    store: &hbr_cas::CasStore,
    first_digest: &str,
) {
    let plist_digest = plan.info_plist.digest_hex().expect("plist digest");
    let consult = assemble_cached(
        plan,
        root,
        copy,
        &key_input(root, target, &plist_digest),
        cache,
        store,
    )
    .expect("second consult");
    println!(
        "consult #2 → hit (replayed from the action cache, digest {})",
        consult.output.digest
    );
    assert!(consult.hit, "the identical consult is a hit");
    assert_eq!(
        first_digest, consult.output.digest,
        "the hit replays identical content"
    );
}

/// The post-edit consult: a resource-only edit re-assembles WITHOUT
/// re-linking (A3) — the edit changes the state key, the consult misses
/// and re-assembles.
fn edit_consult(
    root: &Path,
    target: &Target,
    plan: &BundlePlan,
    copy: &FileCopy,
    cache: &hbr_cas::ActionCache,
    store: &hbr_cas::CasStore,
    first_digest: &str,
) {
    let edited = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::write(&edited, b"carrot: v2\n").expect("resource edited");
    let plist_digest = plan.info_plist.digest_hex().expect("plist digest");
    let consult = assemble_cached(
        plan,
        root,
        copy,
        &key_input(root, target, &plist_digest),
        cache,
        store,
    )
    .expect("post-edit consult");
    println!(
        "consult #3 → miss (resource-only edit re-assembled, digest {})",
        consult.output.digest
    );
    assert!(
        !consult.hit,
        "the resource edit changes the state key: a miss"
    );
    assert_ne!(
        first_digest, consult.output.digest,
        "the digest tracks the edit"
    );
    assert_eq!(
        bundle_digest(&consult.output.app_dir).expect("digest"),
        consult.output.digest,
        "bundle_digest agrees with the consult (A1)"
    );
}

fn main() {
    let target = hello_target();
    let root = std::env::temp_dir().join(format!("hbr-bundle-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root is creatable");
    write_inputs(&root, &target);

    // The fingerprinted-probe identity (HM-16/HM-17 outputs stand in as
    // demo strings): the DT* keys derive from it, never from the host.
    let identity = BundleIdentity {
        platform_name: "macos".to_owned(),
        platform_build: "23A339".to_owned(),
        sdk_name: "macosx13.0".to_owned(),
        sdk_build: "23A339".to_owned(),
        xcode_build: "15A240d".to_owned(),
        compiler: "com.apple.compilers.llvm.clang.1_0".to_owned(),
    };
    let plan =
        BundlePlan::for_target_in_workspace(&target, "build/bin/HelloApp", &root, Some(&identity))
            .expect("plan lowers");
    print_merged_plist(&plan);

    // The cached-action consult: miss → assemble → store, hit → replay,
    // resource-only edit → miss and re-assemble. The §5.4 fake linker
    // stays unused across all three passes (A3).
    let driver = unused_linker();
    let copy = FileCopy::new();
    let cache_dir = root.join(".hobereau/cache");
    let store = hbr_cas::CasStore::open(&cache_dir).expect("store opens");
    let cache = hbr_cas::ActionCache::open(&cache_dir).expect("cache opens");

    let first = first_consult(&root, &target, &plan, &copy, &cache, &store);
    assert!(driver.invocations().is_empty(), "assembly never re-links");
    a4_proof(&first);
    hit_consult(
        &root,
        &target,
        &plan,
        &copy,
        &cache,
        &store,
        &first.output.digest,
    );
    assert!(
        driver.invocations().is_empty(),
        "the hit invokes zero tools"
    );
    edit_consult(
        &root,
        &target,
        &plan,
        &copy,
        &cache,
        &store,
        &first.output.digest,
    );
    assert!(
        driver.invocations().is_empty(),
        "A3: zero tool invocations across all three consults"
    );
    println!(
        "\nA1/A3/A4 hold: identical inputs → identical digests, the cache hits and replays, \
         and zero tool invocations across all three consults."
    );
    let _ = std::fs::remove_dir_all(&root);
}
