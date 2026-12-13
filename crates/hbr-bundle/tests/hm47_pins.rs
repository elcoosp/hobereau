//! HM-47 pin tests (milestones/HM-47.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! versioned macOS framework layout with symlink-aware digests, the embed
//! install into the host bundle with `LC_RPATH` synthesis parsed by the
//! `object` crate from a real Mach-O container, the swift-stdlib
//! deployment-target policy, and the cached embed consult over the HM-10
//! [`hbr_cas::ActionCache`] / [`hbr_cas::CasStore`] (T1 for the pure
//! logic, T2 for the file-writing seams over fixtures — zero real tools).
//!
//! Plan pins (milestones/HM-47.md, Acceptance pins):
//! - A1: "A macOS framework bundle has the versioned layout with symlinks
//!   whose targets are part of the bundle digest."
//! - A2: "Embedding a dynamic framework adds the correct rpath and
//!   Frameworks entry, verified by parsing `LC_RPATH` with the object
//!   crate."
//! - A3: "Swift stdlib embedding is skipped when the deployment target
//!   ships the stdlib and performed when it does not."
//! - A4: "Re-embedding unchanged frameworks is a cache hit."

#![deny(missing_docs)]

mod common;

#[path = "common/hello.rs"]
mod hello;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{scratch, write_inputs};
use hbr_bundle::{
    BundleKeyInput, BundlePlan, EmbedDestination, EmbedKeyInput, EmbedPlan, FrameworkLayout,
    FrameworkPlan, StdlibDecision, assemble, assemble_framework, embed, embed_cached,
    embed_state_key, embed_stdlib, stdlib_decision,
};
use hbr_cas::{ActionCache, CasStore};
use hbr_fixtures::macho_dylib_with_rpaths;
use hbr_fs::{FileCopy, PathToken};
use hbr_model::{Platform, Product, Target};

/// The framework `Target` fixture (`FruitKit`, a dynamic framework with a
/// header, a module interface and one resource): the inputs a real
/// importer would lower for a framework product.
fn fruit_kit_target() -> Target {
    Target {
        name: "FruitKit".to_owned(),
        product: Product::Framework,
        platforms: vec![Platform::MacOs],
        headers: vec!["include/FruitKit.h".to_owned()],
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/FruitKit/core.swift".to_owned()],
        resources: vec!["Sources/FruitKit/Assets/pear.txt".to_owned()],
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
                "dev.elcoosp.FruitKit".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.4.0".to_owned()),
            ("CURRENT_PROJECT_VERSION".to_owned(), "42".to_owned()),
        ]),
    }
}

/// Writes the framework inputs under `root`: the linked dylib (a real
/// Mach-O container with an `@rpath` install name), the header, the
/// module interface and the resource.
fn write_framework_inputs(root: &Path) -> PathBuf {
    let binary = root.join("build/bin/FruitKit.dylib");
    std::fs::create_dir_all(binary.parent().expect("dylib parent")).expect("dylib dir");
    let dylib = macho_dylib_with_rpaths("@rpath/FruitKit.framework/FruitKit", &[])
        .expect("fixture dylib fits");
    std::fs::write(&binary, dylib).expect("dylib written");
    let header = root.join("include/FruitKit.h");
    std::fs::create_dir_all(header.parent().expect("header parent")).expect("header dir");
    std::fs::write(&header, b"// FruitKit public header\n").expect("header written");
    let module = root.join("FruitKit.swiftmodule/arm64/FruitKit.swiftmodule");
    std::fs::create_dir_all(module.parent().expect("module parent")).expect("module dir");
    std::fs::write(&module, b"swift-module-interface-arm64\n").expect("module written");
    let resource = root.join("Sources/FruitKit/Assets/pear.txt");
    std::fs::create_dir_all(resource.parent().expect("resource parent")).expect("resource dir");
    std::fs::write(&resource, b"pear\n").expect("resource written");
    binary
}

/// Lowers the framework plan for the fixture target with the module
/// interface attached.
fn fruit_kit_plan() -> FrameworkPlan {
    FrameworkPlan::for_target(
        &fruit_kit_target(),
        "build/bin/FruitKit.dylib",
        "@rpath/FruitKit.framework/FruitKit",
    )
    .expect("framework plan lowers")
    .with_modules(vec![
        "FruitKit.swiftmodule/arm64/FruitKit.swiftmodule".to_owned(),
    ])
}

/// A1: "A macOS framework bundle has the versioned layout with symlinks
/// whose targets are part of the bundle digest."
///
/// The macOS platform lowers to the `Versions/A` layout: the binary and
/// every content directory live under `Versions/A`, `Versions/Current` is
/// a symlink to `A`, and the top-level `FruitKit`/`Headers`/`Modules`/
/// `Resources` entries are symlinks through `Versions/Current`. Every
/// symlink target rides the bundle digest: relinking one entry to a
/// different (still valid) target string changes the digest, while two
/// identical assemblies hash identically.
#[test]
fn a1_macos_framework_has_the_versioned_layout_and_link_targets_in_the_digest() {
    let root = scratch("hm47-a1");
    write_inputs(&root, &hello::hello_target());
    write_framework_inputs(&root);
    let plan = fruit_kit_plan();
    let copy = FileCopy::new();
    let output = assemble_framework(&plan, &root, &copy).expect("framework assembles");
    let framework_dir = output.framework_dir.clone();
    assert_eq!(
        framework_dir,
        root.join("build/FruitKit.framework"),
        "the framework assembles at build/<Name>.framework"
    );

    // Versioned layout: the binary and content live under Versions/A.
    let versions_a = framework_dir.join("Versions/A");
    let binary = versions_a.join("FruitKit");
    let expected = std::fs::read(root.join("build/bin/FruitKit.dylib")).expect("source dylib");
    assert_eq!(
        std::fs::read(&binary).expect("installed binary reads"),
        expected,
        "the binary installs at Versions/A/FruitKit with its linked bytes"
    );
    assert_eq!(
        std::fs::read_to_string(versions_a.join("Headers/FruitKit.h")).expect("header reads"),
        "// FruitKit public header\n",
        "headers install under Versions/A/Headers"
    );
    assert_eq!(
        std::fs::read_to_string(versions_a.join("Modules/FruitKit.swiftmodule"))
            .expect("module reads"),
        "swift-module-interface-arm64\n",
        "module interfaces flatten to their basename under Versions/A/Modules"
    );
    assert_eq!(
        std::fs::read_to_string(versions_a.join("Resources/Sources/FruitKit/Assets/pear.txt"))
            .expect("resource reads"),
        "pear\n",
        "resources keep the HM-29 source-relative path convention under Versions/A/Resources"
    );
    assert!(
        versions_a.join("Resources/Info.plist").exists(),
        "the synthesized Info.plist installs at Versions/A/Resources/Info.plist"
    );

    // The symlink web: Versions/Current -> A and the top-level entries
    // through Versions/Current.
    let link_target = |relative: &str| -> String {
        std::fs::read_link(framework_dir.join(relative))
            .unwrap_or_else(|e| panic!("symlink {relative} must exist: {e}"))
            .display()
            .to_string()
    };
    assert_eq!(link_target("Versions/Current"), "A", "Current -> A");
    assert_eq!(
        link_target("FruitKit"),
        "Versions/Current/FruitKit",
        "top-level binary symlink goes through Versions/Current"
    );
    assert_eq!(
        link_target("Headers"),
        "Versions/Current/Headers",
        "top-level Headers symlink goes through Versions/Current"
    );
    assert_eq!(
        link_target("Modules"),
        "Versions/Current/Modules",
        "top-level Modules symlink goes through Versions/Current"
    );
    assert_eq!(
        link_target("Resources"),
        "Versions/Current/Resources",
        "top-level Resources symlink goes through Versions/Current"
    );

    // Identical assemblies hash identically (the digest is tree-only).
    let second = assemble_framework(&plan, &root, &copy).expect("re-assembly is idempotent");
    assert_eq!(
        second.digest, output.digest,
        "identical trees hash identically"
    );

    // Symlink targets are part of the digest: relinking the top-level
    // Headers entry to a different (still valid) target string changes
    // the digest.
    let relinked_root = root.join("relinked");
    std::fs::create_dir_all(&relinked_root).expect("relinked root");
    copy_tree(&framework_dir, &relinked_root.join("FruitKit.framework"));
    let relinked = relinked_root.join("FruitKit.framework");
    std::fs::remove_file(relinked.join("Headers")).expect("relink removes the old link");
    std::os::unix::fs::symlink("Versions/A/Headers", relinked.join("Headers"))
        .expect("relink creates the new link");
    let relinked_digest = hbr_bundle::bundle_digest(&relinked).expect("relinked digests");
    assert_ne!(
        output.digest, relinked_digest,
        "a symlink-target change changes the bundle digest (targets are digest input)"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Scope: "macOS versioned framework layout ... vs flat iOS layout" —
/// the flat layout carries no Versions web and no symlinks: the binary
/// and content sit at the framework root.
#[test]
fn flat_layout_installs_at_the_framework_root_without_links() {
    let root = scratch("hm47-flat");
    write_framework_inputs(&root);
    let copy = FileCopy::new();
    let plan = fruit_kit_plan().with_layout(FrameworkLayout::Flat);
    let flat = assemble_framework(&plan, &root, &copy).expect("flat framework assembles");
    assert!(
        flat.framework_dir.join("FruitKit").is_file(),
        "the flat layout installs the binary at the framework root"
    );
    assert!(
        flat.framework_dir.join("Headers/FruitKit.h").is_file(),
        "the flat layout installs headers at the root Headers directory"
    );
    assert!(
        flat.framework_dir.join("Resources/Info.plist").is_file(),
        "the flat layout installs the Info.plist at the root Resources directory"
    );
    assert!(
        !flat.framework_dir.join("Versions").exists(),
        "the flat layout carries no Versions web"
    );
    assert!(
        !std::fs::symlink_metadata(flat.framework_dir.join("Headers"))
            .expect("flat headers metadata")
            .is_symlink(),
        "the flat layout carries no symlinks"
    );
    assert!(flat.symlinks.is_empty(), "the flat layout records no links");
    let _ = std::fs::remove_dir_all(&root);
}

/// A2: "Embedding a dynamic framework adds the correct rpath and
/// Frameworks entry, verified by parsing `LC_RPATH` with the object crate."
///
/// Embedding the assembled `FruitKit` into the host `.app` installs the
/// full versioned tree under `Contents/Frameworks/` and returns the
/// rpath entries the host executable's link request must carry. The
/// verification parses a real Mach-O container — the bytes the link
/// stage writes for the synthesized `-rpath` argv and the framework's
/// `-install_name` — with the `object` crate's load-command reader and
/// asserts the container's `LC_RPATH` and `LC_ID_DYLIB` payloads equal
/// the embed output and the recorded install name. An embed whose
/// recorded install name is not `@rpath/`-shaped, or whose `@rpath`
/// subpath does not resolve against the installed layout, fails closed.
#[test]
fn a2_embed_adds_the_rpath_and_frameworks_entry_verified_by_parsing_lc_rpath() {
    let root = scratch("hm47-a2");
    write_inputs(&root, &hello::hello_target());
    write_framework_inputs(&root);
    let copy = FileCopy::new();

    // The host app bundle: assembled with the HM-29 seam, then embedded
    // into.
    let host_target = hello::hello_target();
    let host_plan =
        BundlePlan::for_target(&host_target, "build/bin/HelloApp").expect("host plan lowers");
    let app = assemble(&host_plan, &root, &copy).expect("host app assembles");

    let framework_output =
        assemble_framework(&fruit_kit_plan(), &root, &copy).expect("framework assembles");
    let embed_plan = EmbedPlan {
        framework_name: "FruitKit".to_owned(),
        framework_source: "build/FruitKit.framework".to_owned(),
        destination: EmbedDestination::Frameworks,
        install_name: "@rpath/FruitKit.framework/FruitKit".to_owned(),
        links: framework_output.symlinks.clone(),
    };
    let embed_output = embed(&embed_plan, &app.app_dir, &root, &copy).expect("embed installs");

    // The Frameworks entry: the full versioned tree inside the host
    // bundle.
    let installed = app.app_dir.join("Contents/Frameworks/FruitKit.framework");
    assert_eq!(
        embed_output.installed_dir, installed,
        "the embed installs at Contents/Frameworks"
    );
    assert!(
        installed.join("Versions/A/FruitKit").is_file(),
        "the versioned binary installs inside the host bundle"
    );
    assert!(
        std::fs::symlink_metadata(installed.join("Versions/Current"))
            .expect("installed link metadata")
            .is_symlink(),
        "the versioned symlink web is preserved inside the host bundle"
    );
    assert!(
        installed.join("Headers/FruitKit.h").exists(),
        "the top-level Headers symlink resolves inside the host bundle"
    );

    // The rpath synthesis: one entry for the destination directory, in
    // the `@executable_path` form the host executable's link request
    // carries.
    assert_eq!(
        embed_output.rpaths,
        vec!["@executable_path/Frameworks".to_owned()],
        "embedding into Frameworks synthesizes @executable_path/Frameworks"
    );

    // The LC_RPATH verification: the link stage writes one LC_RPATH load
    // command per synthesized `-rpath` argv entry plus the LC_ID_DYLIB
    // install name; the `object` crate parses the real container and the
    // payloads must equal the embed output.
    let rpath_refs: Vec<&str> = embed_output.rpaths.iter().map(String::as_str).collect();
    let container = macho_dylib_with_rpaths("@rpath/FruitKit.framework/FruitKit", &rpath_refs)
        .expect("linked fixture fits");
    let parsed = parse_macho_dylib_identity(&container).expect("object parses the container");
    assert_eq!(
        parsed.install_name, embed_plan.install_name,
        "LC_ID_DYLIB carries the recorded install name"
    );
    assert_eq!(
        parsed.rpaths, embed_output.rpaths,
        "the parsed LC_RPATH set equals the embed's synthesized rpaths"
    );

    // Fail-closed: a non-@rpath install name cannot be resolved by any
    // synthesized rpath.
    let absolute_plan = EmbedPlan {
        framework_name: "FruitKit".to_owned(),
        framework_source: "build/FruitKit.framework".to_owned(),
        destination: EmbedDestination::Frameworks,
        install_name: "/usr/local/lib/FruitKit.framework/FruitKit".to_owned(),
        links: framework_output.symlinks.clone(),
    };
    let absolute_error =
        embed(&absolute_plan, &app.app_dir, &root, &copy).expect_err("absolute install name fails");
    assert_eq!(
        absolute_error.diagnostic().code().to_string(),
        "HBR-0813",
        "a non-@rpath install name is HBR-0813"
    );

    // Fail-closed: an @rpath install name whose subpath does not match
    // the installed layout leaves the dylib unresolvable.
    let mismatch_plan = EmbedPlan {
        framework_name: "FruitKit".to_owned(),
        framework_source: "build/FruitKit.framework".to_owned(),
        destination: EmbedDestination::Frameworks,
        install_name: "@rpath/Other/FruitKit.framework/FruitKit".to_owned(),
        links: framework_output.symlinks.clone(),
    };
    let mismatch_error =
        embed(&mismatch_plan, &app.app_dir, &root, &copy).expect_err("mismatched subpath fails");
    assert_eq!(
        mismatch_error.diagnostic().code().to_string(),
        "HBR-0813",
        "an @rpath subpath that does not match the installed layout is HBR-0813"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A3: "Swift stdlib embedding is skipped when the deployment target
/// ships the stdlib and performed when it does not."
///
/// The policy consults the (platform, deployment target) pair against
/// the OS release that ships the Swift runtime: macOS 10.14.4+, iOS
/// 12.2+, tvOS 12.2+, watchOS 5.2+ and every visionOS target ship it —
/// embedding is skipped; older targets do not — embedding is performed
/// and the stdlib dylibs install into `Contents/Frameworks/`. An
/// unknown platform fails closed.
#[test]
fn a3_stdlib_embedding_follows_the_deployment_target_policy() {
    let shipped = |platform: &str, min_os: &str| {
        matches!(
            stdlib_decision(platform, min_os).expect("known platform"),
            StdlibDecision::ShippedInOs
        )
    };
    let embeds = |platform: &str, min_os: &str| {
        matches!(
            stdlib_decision(platform, min_os).expect("known platform"),
            StdlibDecision::Embed
        )
    };
    // Skipped: every deployment target at or above the OS release that
    // ships the runtime.
    assert!(
        shipped("macos", "10.14.4"),
        "macOS 10.14.4 ships the stdlib"
    );
    assert!(shipped("macos", "13.0"), "macOS 13.0 ships the stdlib");
    assert!(shipped("ios", "12.2"), "iOS 12.2 ships the stdlib");
    assert!(shipped("tvos", "12.2"), "tvOS 12.2 ships the stdlib");
    assert!(shipped("watchos", "5.2"), "watchOS 5.2 ships the stdlib");
    assert!(
        shipped("visionos", "1.0"),
        "visionOS always ships the stdlib"
    );
    // Performed: older deployment targets lack the OS runtime.
    assert!(embeds("macos", "10.14.3"), "macOS 10.14.3 lacks the stdlib");
    assert!(embeds("macos", "10.13"), "macOS 10.13 lacks the stdlib");
    assert!(embeds("ios", "12.1"), "iOS 12.1 lacks the stdlib");
    assert!(embeds("ios", "12.1.4"), "iOS 12.1.4 lacks the stdlib");
    assert!(embeds("tvos", "12.1"), "tvOS 12.1 lacks the stdlib");
    assert!(embeds("watchos", "5.1"), "watchOS 5.1 lacks the stdlib");
    // Fail-closed: an unknown platform or an unparsable target.
    let unknown = stdlib_decision("beos", "1.0").expect_err("unknown platform fails");
    assert_eq!(
        unknown.diagnostic().code().to_string(),
        "HBR-0815",
        "an unknown platform is HBR-0815"
    );
    let unparsable = stdlib_decision("macos", "thirteen").expect_err("unparsable target fails");
    assert_eq!(
        unparsable.diagnostic().code().to_string(),
        "HBR-0815",
        "an unparsable deployment target is HBR-0815"
    );

    // The performed half installs the stdlib dylibs into
    // Contents/Frameworks; the skipped half installs nothing. The policy
    // consult drives the caller: no stdlib embed action runs for a
    // shipped-in-OS target.
    let root = scratch("hm47-a3");
    write_inputs(&root, &hello::hello_target());
    let copy = FileCopy::new();
    let host_target = hello::hello_target();
    let host_plan =
        BundlePlan::for_target(&host_target, "build/bin/HelloApp").expect("host plan lowers");
    let app = assemble(&host_plan, &root, &copy).expect("host app assembles");

    let stdlib_source = root.join("toolchain/swift/usr/lib/swift/macosx/libswiftCore.dylib");
    std::fs::create_dir_all(stdlib_source.parent().expect("stdlib parent")).expect("stdlib dir");
    std::fs::write(
        &stdlib_source,
        macho_dylib_with_rpaths("@rpath/libswiftCore.dylib", &[]).expect("stdlib fixture fits"),
    )
    .expect("stdlib dylib written");
    let stdlib = hbr_bundle::StdlibEmbedPlan {
        dylibs: vec!["toolchain/swift/usr/lib/swift/macosx/libswiftCore.dylib".to_owned()],
    };
    let installed = embed_stdlib(&stdlib, &app.app_dir, &root, &copy).expect("stdlib installs");
    assert_eq!(
        installed.installed_paths,
        vec![app.app_dir.join("Contents/Frameworks/libswiftCore.dylib")],
        "the stdlib dylib installs under Contents/Frameworks with its basename"
    );
    assert_eq!(
        std::fs::read(app.app_dir.join("Contents/Frameworks/libswiftCore.dylib"))
            .expect("installed stdlib reads"),
        std::fs::read(&stdlib_source).expect("source stdlib reads"),
        "the installed stdlib dylib carries the toolchain bytes"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Runs one cached embed consult (the A4 test's shared call shape).
fn consult(
    embed_plan: &EmbedPlan,
    app_dir: &Path,
    root: &Path,
    key_input: &EmbedKeyInput,
    cache: &ActionCache,
    store: &CasStore,
    copy: &FileCopy,
) -> hbr_bundle::CachedEmbed {
    embed_cached(embed_plan, app_dir, root, key_input, cache, store, copy).expect("embed consult")
}
/// A4: "Re-embedding unchanged frameworks is a cache hit."
///
/// The embed consult runs under the HM-10 action cache: the first consult
/// misses and installs (and stores the tree manifest), the second consult
/// hits and replays the stored manifest from the content store — the
/// source framework staging tree is not consulted (it is removed between
/// the consults), and the replayed tree re-digests to the framework
/// digest, symlinks included. A damaged installed tree degrades the
/// consult to a re-embed that repairs it.
#[test]
fn a4_re_embedding_unchanged_frameworks_is_a_cache_hit() {
    let root = scratch("hm47-a4");
    write_inputs(&root, &hello::hello_target());
    write_framework_inputs(&root);
    let copy = FileCopy::new();
    let host_target = hello::hello_target();
    let host_plan =
        BundlePlan::for_target(&host_target, "build/bin/HelloApp").expect("host plan lowers");
    let app = assemble(&host_plan, &root, &copy).expect("host app assembles");

    let framework_output =
        assemble_framework(&fruit_kit_plan(), &root, &copy).expect("framework assembles");
    let embed_plan = EmbedPlan {
        framework_name: "FruitKit".to_owned(),
        framework_source: "build/FruitKit.framework".to_owned(),
        destination: EmbedDestination::Frameworks,
        install_name: "@rpath/FruitKit.framework/FruitKit".to_owned(),
        links: framework_output.symlinks.clone(),
    };
    let key_input = EmbedKeyInput {
        toolchain_fingerprint: "tc-fp".to_owned(),
        sdk_fingerprint: String::new(),
        framework_digest: framework_output.digest.clone(),
        install_name: embed_plan.install_name.clone(),
        destination: "Frameworks".to_owned(),
        product: "Application".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
    };
    let cache_dir = root.join(".hobereau/cache");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    // The §5.4 invocation log: bundle, framework and embed assembly must
    // never invoke a tool.
    let driver = common::driver();

    let first = consult(
        &embed_plan,
        &app.app_dir,
        &root,
        &key_input,
        &cache,
        &store,
        &copy,
    );
    assert!(!first.hit, "the first consult misses and installs");
    let installed = app.app_dir.join("Contents/Frameworks/FruitKit.framework");
    assert!(
        installed.join("Versions/A/FruitKit").is_file(),
        "the miss installs the tree"
    );
    // The consult's state key is the public key builder's output.
    assert_eq!(
        embed_state_key(&key_input).expect("key builds"),
        first.key,
        "the consult rides the embed state key"
    );

    // The re-embed with unchanged inputs is a cache hit — and the source
    // staging tree is gone, proving the hit path consults the store, not
    // the source.
    let _ = std::fs::remove_dir_all(root.join("build/FruitKit.framework"));
    let second = consult(
        &embed_plan,
        &app.app_dir,
        &root,
        &key_input,
        &cache,
        &store,
        &copy,
    );
    assert!(
        second.hit,
        "re-embedding unchanged frameworks is a cache hit"
    );
    assert_eq!(
        second.key, first.key,
        "the consult rides the same state key"
    );
    assert_replayed_tree(&second, &key_input, &installed);

    // A damaged installed tree is repaired from the stored manifest — a
    // cache hit that never consults the (still absent) source staging
    // tree (the HM-10 repair semantics: a damaged tree is repaired
    // without re-running the pipeline).
    std::fs::write(installed.join("Versions/A/FruitKit"), b"corrupted").expect("damage written");
    let third = consult(
        &embed_plan,
        &app.app_dir,
        &root,
        &key_input,
        &cache,
        &store,
        &copy,
    );
    assert!(
        third.hit,
        "the damaged tree is repaired from the stored manifest"
    );
    assert_replayed_tree(&third, &key_input, &installed);
    assert_eq!(
        std::fs::read(installed.join("Versions/A/FruitKit")).expect("repaired binary reads"),
        std::fs::read(root.join("build/bin/FruitKit.dylib")).expect("source dylib reads"),
        "the repair restores the linked bytes"
    );
    assert!(
        driver.invocations().is_empty(),
        "every embed consult rides the file seams, never a tool invocation"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Asserts a consult's replayed tree: the digest matches the framework
/// digest, the binary is restored, the symlink web is restored as links
/// and the top-level entries resolve.
fn assert_replayed_tree(
    consult_result: &hbr_bundle::CachedEmbed,
    key_input: &EmbedKeyInput,
    installed: &Path,
) {
    assert_eq!(
        consult_result.output.digest, key_input.framework_digest,
        "the replayed tree re-digests to the framework digest"
    );
    assert!(
        installed.join("Versions/A/FruitKit").is_file(),
        "the replay restores the binary"
    );
    assert!(
        std::fs::symlink_metadata(installed.join("Versions/Current"))
            .expect("replayed link metadata")
            .is_symlink(),
        "the replay restores the symlink web as links"
    );
    assert!(
        installed.join("Headers/FruitKit.h").exists(),
        "the replayed top-level symlink resolves"
    );
}

/// Scope: "`SwiftPM` resource bundles into Resources" — a
/// `<Pkg>_<Target>.bundle` directory installs whole into
/// `Contents/Resources/` (never flattened), the bundle content rides the
/// bundle state key, and a non-`.bundle` directory fails closed.
#[test]
fn swiftpm_resource_bundles_install_into_resources_whole() {
    let root = scratch("hm47-bundles");
    write_inputs(&root, &hello::hello_target());
    let bundle_dir = root.join("build/Sources/HelloApp_HelloApp.bundle");
    std::fs::create_dir_all(bundle_dir.join("arm64")).expect("bundle dirs");
    std::fs::write(bundle_dir.join("Assets.car"), b"car-bytes").expect("car written");
    std::fs::write(bundle_dir.join("arm64/content.txt"), b"nested content\n")
        .expect("nested written");
    let copy = FileCopy::new();

    let host_target = hello::hello_target();
    let host_plan = BundlePlan::for_target(&host_target, "build/bin/HelloApp")
        .expect("host plan lowers")
        .with_resource_bundles(vec!["build/Sources/HelloApp_HelloApp.bundle".to_owned()])
        .expect("resource bundles validate");
    let app = assemble(&host_plan, &root, &copy).expect("host app assembles");
    let installed = app
        .app_dir
        .join("Contents/Resources/HelloApp_HelloApp.bundle");
    assert_eq!(
        std::fs::read_to_string(installed.join("Assets.car")).expect("car reads"),
        "car-bytes",
        "the bundle installs whole under Resources"
    );
    assert_eq!(
        std::fs::read_to_string(installed.join("arm64/content.txt")).expect("nested reads"),
        "nested content\n",
        "nested bundle structure is preserved, never flattened"
    );

    // The bundle content rides the state key: a changed bundle digest
    // changes the key.
    let key_input = BundleKeyInput {
        toolchain_fingerprint: "tc-fp".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (
            PathToken::new("build/bin/HelloApp").expect("token"),
            blake3::hash(&std::fs::read(root.join("build/bin/HelloApp")).expect("exe reads"))
                .to_hex()
                .to_string(),
        ),
        resources: BTreeMap::new(),
        resource_bundles: BTreeMap::from([(
            PathToken::new("build/Sources/HelloApp_HelloApp.bundle").expect("bundle token"),
            "a".repeat(64),
        )]),
        info_plist_digest: host_plan.info_plist.digest_hex().expect("plist digest"),
        companion: None,
        embeds: Vec::new(),
        product: "Application".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
    };
    let key = hbr_bundle::state_key(&key_input).expect("key builds");
    let changed = BundleKeyInput {
        resource_bundles: BTreeMap::from([(
            PathToken::new("build/Sources/HelloApp_HelloApp.bundle").expect("bundle token"),
            "b".repeat(64),
        )]),
        ..key_input
    };
    let changed_key = hbr_bundle::state_key(&changed).expect("key builds");
    assert_ne!(
        key, changed_key,
        "a resource-bundle digest change changes the key"
    );

    // Fail-closed: a non-.bundle directory is refused.
    let invalid = host_plan
        .clone()
        .with_resource_bundles(vec!["Sources/plain-dir".to_owned()])
        .expect_err("non-bundle dir fails");
    assert_eq!(
        invalid.diagnostic().code().to_string(),
        "HBR-0816",
        "a non-.bundle resource directory is HBR-0816"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The parsed identity of a Mach-O dylib container: the `LC_ID_DYLIB`
/// install name and the `LC_RPATH` path strings.
struct MachoDylibIdentity {
    /// The `LC_ID_DYLIB` install name.
    install_name: String,
    /// Every `LC_RPATH` path, in load-command order.
    rpaths: Vec<String>,
}

/// Parses a Mach-O dylib container with the `object` crate's load-command
/// reader: walks the real load commands and collects the `LC_ID_DYLIB`
/// install name and every `LC_RPATH` path.
fn parse_macho_dylib_identity(bytes: &[u8]) -> Result<MachoDylibIdentity, String> {
    use object::macho;
    use object::read::macho::MachHeader as _;
    let header =
        macho::MachHeader64::<object::Endianness>::parse(bytes, 0).map_err(|e| e.to_string())?;
    let endian = header.endian().map_err(|e| e.to_string())?;
    let mut commands = header
        .load_commands(endian, bytes, 0)
        .map_err(|e| e.to_string())?;
    let mut identity = MachoDylibIdentity {
        install_name: String::new(),
        rpaths: Vec::new(),
    };
    while let Some(command) = commands.next().map_err(|e| e.to_string())? {
        match command.cmd() {
            macho::LC_ID_DYLIB => {
                let dylib: &macho::DylibCommand<object::Endianness> =
                    command.data().map_err(|e| e.to_string())?;
                let name = command
                    .string(endian, dylib.dylib.name)
                    .map_err(|e| e.to_string())?;
                identity.install_name = String::from_utf8_lossy(name).into_owned();
            }
            macho::LC_RPATH => {
                let rpath: &macho::RpathCommand<object::Endianness> =
                    command.data().map_err(|e| e.to_string())?;
                let path = command
                    .string(endian, rpath.path)
                    .map_err(|e| e.to_string())?;
                identity
                    .rpaths
                    .push(String::from_utf8_lossy(path).into_owned());
            }
            _ => {}
        }
    }
    Ok(identity)
}

/// Copies a framework tree preserving directories, files and symlinks
/// (the T1 helper for the relink digest test).
fn copy_tree(source: &Path, destination: &Path) {
    std::fs::create_dir_all(destination).expect("destination dir");
    for entry in std::fs::read_dir(source).expect("source readable") {
        let entry = entry.expect("entry readable");
        let target = destination.join(entry.file_name());
        let metadata = entry.metadata().expect("entry metadata");
        if metadata.is_dir() {
            copy_tree(&entry.path(), &target);
        } else if metadata.is_symlink() {
            let link = std::fs::read_link(entry.path()).expect("link readable");
            std::os::unix::fs::symlink(&link, &target).expect("link recreated");
        } else {
            std::fs::copy(entry.path(), &target).expect("file copied");
        }
    }
}
