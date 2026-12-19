//! HM-29 pin tests (milestones/HM-29.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! `Contents/{MacOS,Resources,Info.plist,PkgInfo}` layout, the
//! mode-and-symlink-aware bundle digest, the canonical plist merge
//! (`INFOPLIST_FILE` + `INFOPLIST_KEY_*` + generated + `DT*` keys), the fixed
//! bundle clock and the cached-action consult over the HM-10
//! [`hbr_cas::ActionCache`] / [`hbr_cas::CasStore`] (T1 for the pure
//! logic, T2 for the file-writing seams over fakes — zero real tools).
//!
//! Plan pins (milestones/HM-29.md, Acceptance pins):
//! - A1: "Identical inputs produce an identical bundle-tree digest (sorted
//!   walk, canonical plist serialization)."
//! - A2: "Missing required Info.plist keys produce one diagnostic listing
//!   all of them."
//! - A3: "A resource-only edit re-assembles the bundle without re-linking
//!   (fake-tool invocation log proves it)."
//! - A4: "File modes and mtimes in the bundle are normalized."

#![deny(missing_docs)]

mod common;

#[path = "common/hello.rs"]
mod hello;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{driver, scratch, write_inputs};
use hbr_bundle::{
    BundleIdentity, BundleKeyInput, BundlePlan, assemble, assemble_cached, bundle_digest,
    fixed_mtime, parse_info_plist_xml,
};
use hbr_cas::{ActionCache, CasStore};
use hbr_fixtures::golden_check_str;
use hbr_fs::{FileCopy, PathToken};
use hello::hello_target;

/// The `BundleIdentity` a fingerprinted probe (HM-16/HM-17) would hand to
/// the bundle stage: every DT* key derives from these probe outputs —
/// never from the host clock.
fn hello_identity() -> BundleIdentity {
    BundleIdentity {
        platform_name: "macos".to_owned(),
        platform_build: "23A339".to_owned(),
        sdk_name: "macosx13.0".to_owned(),
        sdk_build: "23A339".to_owned(),
        xcode_build: "15A240d".to_owned(),
        compiler: "com.apple.compilers.llvm.clang.1_0".to_owned(),
    }
}

/// The bundle state-key inputs for the hello target assembled from `root`
/// (the executable and resource digests are hashed off the real bytes).
fn hello_key_input(
    root: &Path,
    target: &hbr_model::Target,
    info_plist_digest: &str,
) -> BundleKeyInput {
    let executable = PathToken::new("build/bin/HelloApp").expect("token");
    let exe_bytes = std::fs::read(root.join(executable.as_path())).expect("exe read");
    let mut resources = BTreeMap::new();
    for resource in &target.resources {
        let token = PathToken::new(resource).expect("token");
        let bytes = std::fs::read(root.join(resource)).expect("resource read");
        resources.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    BundleKeyInput {
        toolchain_fingerprint: "tc-fp".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (executable, blake3::hash(&exe_bytes).to_hex().to_string()),
        resources,
        resource_bundles: BTreeMap::new(),
        info_plist_digest: info_plist_digest.to_owned(),
        product: target.product.to_string(),
        platform: target
            .primary_platform()
            .expect("the fixture target carries a platform")
            .as_str()
            .to_owned(),
        companion: None,
        embeds: Vec::new(),
        min_os: target.min_os.clone(),
    }
}

/// A canonical Info.plist file (the exact subset the bundle reader
/// accepts) for the `INFOPLIST_FILE` merge tests.
const PLIST_FILE_BYTES: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>CFBundleDevelopmentRegion</key>\n\
  <string>en</string>\n\
  <key>CFBundleExecutable</key>\n\
  <string>WrongFrom</string>\n\
  <key>LSApplicationCategoryType</key>\n\
  <string>public.app-category.utilities</string>\n\
</dict>\n\
</plist>\n";

/// Writes the target inputs plus an `Info.plist` file and points the
/// target's `INFOPLIST_FILE` setting at it (repo-relative).
fn write_inputs_with_plist_file(root: &Path, target: &hbr_model::Target) -> PathBuf {
    let relative = PathBuf::from("Sources/HelloApp/Info.plist");
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().expect("plist parent")).expect("plist dir");
    std::fs::write(&path, PLIST_FILE_BYTES).expect("plist file written");
    write_inputs(root, target);
    relative
}

/// HM-29 A4: "File modes and mtimes in the bundle are normalized."
///
/// Sources carry hostile modes and mtimes (a 0600 resource, a 0777
/// directory, a 0711 executable, fresh wall-clock timestamps); the
/// assembled tree normalizes every one of them — executable `0755`,
/// resources/Info.plist/PkgInfo `0644`, directories `0755`, and every
/// mtime pinned to the fixed bundle clock (never the host clock).
#[test]
#[cfg(unix)]
fn a4_file_modes_and_mtimes_in_the_bundle_are_normalized() {
    use std::os::unix::fs::PermissionsExt;

    let target = hello_target();
    let root = scratch("a4-root");
    write_inputs(&root, &target);
    // Hostile source modes and mtimes.
    let resource = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::set_permissions(&resource, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    let assets = root.join("Sources/HelloApp/Assets");
    std::fs::set_permissions(&assets, std::fs::Permissions::from_mode(0o777)).expect("chmod dir");
    let exe = root.join("build/bin/HelloApp");
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o711)).expect("chmod exe");
    assert!(
        filetime_of(&resource) > fixed_mtime(),
        "precondition: the source mtime is a wall-clock stamp, not the fixed bundle clock"
    );

    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan lowers");
    let out = assemble(&plan, &root, &FileCopy::new()).expect("assembly");
    let expected = fixed_mtime();

    for (relative, expected_mode) in [
        ("Contents", 0o755),
        ("Contents/MacOS", 0o755),
        ("Contents/Resources", 0o755),
        ("Contents/MacOS/HelloApp", 0o755),
        (
            "Contents/Resources/Sources/HelloApp/Assets/carrot.txt",
            0o644,
        ),
        (
            "Contents/Resources/Sources/HelloApp/Assets/docs/readme.md",
            0o644,
        ),
        ("Contents/Info.plist", 0o644),
        ("Contents/PkgInfo", 0o644),
    ] {
        let path = out.app_dir.join(relative);
        let metadata = std::fs::symlink_metadata(&path).expect(relative);
        #[cfg(unix)]
        assert_eq!(
            metadata.permissions().mode() & 0o777,
            expected_mode,
            "A4: {relative} carries normalized mode {expected_mode:o}"
        );
        assert_eq!(
            metadata.modified().expect(relative),
            expected,
            "A4: {relative} carries the fixed bundle mtime"
        );
    }

    // A later source-side mtime change cannot leak into the bundle: the
    // second assembly re-normalizes from scratch.
    std::fs::write(&resource, b"carrot: touched\n").expect("resource touched");
    let out2 = assemble(&plan, &root, &FileCopy::new()).expect("re-assembly");
    let stamped = out2
        .app_dir
        .join("Contents/Resources/Sources/HelloApp/Assets/carrot.txt")
        .metadata()
        .expect("resource metadata");
    assert_eq!(
        stamped.modified().expect("mtime"),
        expected,
        "A4: the re-assembled bundle carries the fixed mtime, never the host clock"
    );
}

/// The filetime of `path` (test helper).
#[cfg(unix)]
fn filetime_of(path: &Path) -> std::time::SystemTime {
    std::fs::symlink_metadata(path)
        .expect("metadata")
        .modified()
        .expect("mtime")
}

/// HM-29 A1 + scope: "`BundleDigest` over sorted entries with mode and
/// symlink targets" — two trees of identical bytes but different modes
/// digest differently, and a symlink entry is hashed by its target string,
/// not by the bytes behind it.
#[test]
#[cfg(unix)]
fn a1_digest_records_carry_mode_and_symlink_targets() {
    use std::os::unix::fs::PermissionsExt;

    let root = scratch("a1-digest-root");
    let tree = root.join("tree");
    std::fs::create_dir_all(&tree).expect("tree");
    std::fs::write(tree.join("blob"), b"same bytes").expect("write");

    let plain = bundle_digest(&tree).expect("digest");
    std::fs::set_permissions(tree.join("blob"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod");
    let executable_mode = bundle_digest(&tree).expect("digest");
    assert_ne!(
        plain, executable_mode,
        "the digest record carries the mode: the same bytes at a different mode digest differently"
    );

    // A symlink is hashed by its target string: a link to `blob` with a
    // different link target (same bytes behind both) changes the digest.
    std::fs::set_permissions(tree.join("blob"), std::fs::Permissions::from_mode(0o644))
        .expect("chmod back");
    std::fs::write(tree.join("sibling"), b"same bytes").expect("sibling write");
    std::fs::rename(tree.join("blob"), tree.join("target-a")).expect("rename");
    std::fs::rename(tree.join("sibling"), tree.join("target-b")).expect("rename");
    let tree_a = root.join("tree-a");
    std::fs::rename(&tree, &tree_a).expect("tree a");
    std::os::unix::fs::symlink("target-a", tree_a.join("link")).expect("symlink a");

    let tree_b = root.join("tree-b");
    std::fs::create_dir_all(&tree_b).expect("tree b");
    std::fs::write(tree_b.join("target-a"), b"same bytes").expect("target a");
    std::fs::write(tree_b.join("target-b"), b"same bytes").expect("target b");
    std::os::unix::fs::symlink("target-b", tree_b.join("link")).expect("symlink b");

    let digest_a = bundle_digest(&tree_a).expect("digest a");
    let digest_b = bundle_digest(&tree_b).expect("digest b");
    assert_ne!(
        digest_a, digest_b,
        "the digest record carries the symlink target: identical target bytes under different \
         links digest differently"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-29 A1: "Identical inputs produce an identical bundle-tree digest
/// (sorted walk, canonical plist serialization)." + scope layout: the
/// assembled tree carries `Contents/{MacOS,Resources,Info.plist,PkgInfo}`,
/// the `PkgInfo` signature matches the product, and the normalized listing
/// is golden-pinned (sorted paths with modes).
#[test]
#[cfg(unix)]
fn a1_layout_carries_pkginfo_and_the_normalized_listing_is_golden() {
    use std::os::unix::fs::PermissionsExt;

    let target = hello_target();
    let root = scratch("a1-layout-root");
    write_inputs(&root, &target);
    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan lowers");
    let out = assemble(&plan, &root, &FileCopy::new()).expect("assembly");

    let pkg_info = out.app_dir.join("Contents/PkgInfo");
    let pkg_bytes = std::fs::read(&pkg_info).expect("PkgInfo read");
    assert_eq!(
        pkg_bytes, b"APPL????\n",
        "PkgInfo carries the product signature (APPL for the application product)"
    );

    // The sorted listing with normalized modes is golden-pinned: the
    // layout shape (every Contents member) and the A4 modes are visible.
    let mut listing = Vec::new();
    for token in hbr_fs::walk_sorted(&out.app_dir).expect("walk") {
        let path = out.app_dir.join(token.as_path());
        let metadata = std::fs::symlink_metadata(&path).expect("metadata");
        let mode = metadata.permissions().mode() & 0o777;
        let kind = if metadata.is_dir() { "dir " } else { "file" };
        listing.push(format!("{kind} {mode:o} {}\n", token.as_str()));
    }
    listing.sort();
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/bundle_listing_v1.txt");
    golden_check_str(&golden, &listing.concat()).expect("the bundle listing matches the golden");

    // Two roots assemble identical listings (A1, filesystem identity).
    let root_b = scratch("a1-layout-root-b");
    write_inputs(&root_b, &target);
    let out_b = assemble(&plan, &root_b, &FileCopy::new()).expect("assembly b");
    assert_eq!(
        out.digest, out_b.digest,
        "A1: identical inputs, identical digest"
    );
    let _ = std::fs::remove_dir_all(&root_b);
}

/// HM-29 scope: "Info.plist synthesis and merge: `INFOPLIST_FILE`,
/// `INFOPLIST_KEY_*`, generated keys (`CFBundleExecutable`, identifier,
/// versions, `LSMinimumSystemVersion`, `DT*` keys from toolchain and SDK)" —
/// the merge precedence is `INFOPLIST_FILE` < `INFOPLIST_KEY_*` < generated
/// keys < DT* identity, the canonical serialization is golden-pinned, and
/// `LSMinimumSystemVersion` derives from the target's min OS.
#[test]
#[cfg(unix)]
fn a1_info_plist_merge_precedence_is_golden_pinned() {
    let mut target = hello_target();
    target.settings.insert(
        "INFOPLIST_FILE".to_owned(),
        "Sources/HelloApp/Info.plist".to_owned(),
    );
    target.settings.insert(
        "LSApplicationCategoryType".to_owned(),
        "public.app-category.utilities".to_owned(),
    );
    target.settings.insert(
        "INFOPLIST_KEY_LSApplicationCategoryType".to_owned(),
        "public.app-category.developer-tools".to_owned(),
    );
    let root = scratch("a1-merge-root");
    write_inputs_with_plist_file(&root, &target);
    let identity = hello_identity();
    let plan =
        BundlePlan::for_target_in_workspace(&target, "build/bin/HelloApp", &root, Some(&identity))
            .expect("the workspace lowering merges the plist file");

    let entries = plan.info_plist.entries();
    // INFOPLIST_FILE provided the base entry…
    assert_eq!(
        entries.get("CFBundleDevelopmentRegion"),
        Some(&hbr_bundle::PlistEntry::String("en".to_owned())),
        "INFOPLIST_FILE entries ride through as the merge base"
    );
    // …the file's CFBundleExecutable is overridden by the generated key…
    assert_eq!(
        entries.get("CFBundleExecutable"),
        Some(&hbr_bundle::PlistEntry::String("HelloApp".to_owned())),
        "generated keys win over INFOPLIST_FILE entries"
    );
    // …INFOPLIST_KEY_* overrides the same-named bare setting…
    assert_eq!(
        entries.get("LSApplicationCategoryType"),
        Some(&hbr_bundle::PlistEntry::String(
            "public.app-category.developer-tools".to_owned()
        )),
        "INFOPLIST_KEY_* settings override bare settings of the same key"
    );
    // …and the DT* identity keys land.
    assert_eq!(
        entries.get("DTPlatformName"),
        Some(&hbr_bundle::PlistEntry::String("macos".to_owned())),
        "DTPlatformName derives from the probe identity"
    );
    assert_eq!(
        entries.get("DTSDKBuild"),
        Some(&hbr_bundle::PlistEntry::String("23A339".to_owned())),
        "DTSDKBuild derives from the probe identity"
    );
    assert_eq!(
        entries.get("LSMinimumSystemVersion"),
        Some(&hbr_bundle::PlistEntry::String("13.0".to_owned())),
        "LSMinimumSystemVersion derives from the target min OS"
    );

    let xml = plan.info_plist.to_xml().expect("canonical render");
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/bundle_info_plist_v1.txt");
    golden_check_str(&golden, &xml).expect("the merged canonical plist matches the golden");

    // The identity is key-affecting: a different probe identity changes
    // the plist digest and therefore the state key.
    let changed = BundleIdentity {
        xcode_build: "15B100b".to_owned(),
        ..identity
    };
    let plan_changed =
        BundlePlan::for_target_in_workspace(&target, "build/bin/HelloApp", &root, Some(&changed))
            .expect("plan with changed identity");
    assert_ne!(
        plan.info_plist.digest_hex().expect("digest"),
        plan_changed.info_plist.digest_hex().expect("digest"),
        "the DT* identity is key-affecting (different probe → different plist digest)"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-29 A2: "Missing required Info.plist keys produce one diagnostic
/// listing all of them." — the merge cannot rescue a plist whose file and
/// settings leave required keys absent; the refusal is still ONE
/// diagnostic listing every missing key.
#[test]
fn a2_missing_required_keys_survive_the_merge_as_one_diagnostic() {
    let mut target = hello_target();
    target.settings.remove("INFOPLIST_KEY_CFBundleIdentifier");
    target.settings.remove("MARKETING_VERSION");
    let root = scratch("a2-merge-root");
    write_inputs_with_plist_file(&root, &target);
    // The file carries none of the identifier/version keys either.
    let plan = BundlePlan::for_target_in_workspace(
        &target,
        "build/bin/HelloApp",
        &root,
        Some(&hello_identity()),
    )
    .expect("the plan lowers");
    let diagnostic = plan.validate().expect_err("required keys are missing");
    let diagnostic = diagnostic.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-0802",
        "the missing-keys refusal carries the registered code (A2)"
    );
    let message = diagnostic.message();
    assert!(
        message.contains("CFBundleIdentifier"),
        "diagnostic lists the missing identifier: {message}"
    );
    // The versions carry the documented Xcode defaults; the multi-key
    // listing shape is pinned by the contract suite (tests/bundle.rs A2).
    for absent in ["CFBundleDevelopmentRegion", "CFBundleExecutable"] {
        assert!(
            !message.contains(absent),
            "present keys are never listed as missing: {absent}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-29 scope: "`INFOPLIST_FILE`" — a malformed or unsupported plist file
/// fails closed with the registered diagnostic (unknown value shapes are
/// the reader's refusals; the nested-dict and integer-array shapes the
/// phase-1 reader originally refused are the HM-67 extension — the
/// platform plist keys carry them — so the pinned refusal moved to the
/// genuinely unknown `<date>` shape, the HM-66 fence-test precedent), and
/// a target whose settings name `INFOPLIST_FILE` cannot lower through the
/// root-free path.
#[test]
fn info_plist_file_fails_closed_on_unsupported_shapes() {
    // The HM-67 extension admits nested dicts: they parse now.
    let nested = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n  <key>CFBundleIconFiles</key>\n  <dict><key>Bad</key><string>shape</string></dict>\n</dict>\n</plist>\n";
    let parsed = parse_info_plist_xml(nested).expect("nested dicts parse (the HM-67 subset)");
    assert_eq!(parsed.len(), 1, "the nested dict is the icon entry's value");

    // An unknown element is refused with the position named.
    let unknown = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n  <key>Stamp</key>\n  <date>2026-12-08T00:00:00Z</date>\n</dict>\n</plist>\n";
    let error = parse_info_plist_xml(unknown).expect_err("unknown shapes are refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0811");

    // A missing file fails closed at the workspace lowering.
    let mut target = hello_target();
    target.settings.insert(
        "INFOPLIST_FILE".to_owned(),
        "Sources/HelloApp/Absent.plist".to_owned(),
    );
    let root = scratch("a2-missing-file-root");
    write_inputs(&root, &target);
    let error = BundlePlan::for_target_in_workspace(
        &target,
        "build/bin/HelloApp",
        &root,
        Some(&hello_identity()),
    )
    .expect_err("a missing INFOPLIST_FILE fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0811");

    // The root-free lowering refuses to silently skip INFOPLIST_FILE.
    let mut target = hello_target();
    target.settings.insert(
        "INFOPLIST_FILE".to_owned(),
        "Sources/HelloApp/Info.plist".to_owned(),
    );
    let error = BundlePlan::for_target(&target, "build/bin/HelloApp")
        .expect_err("the root-free lowering refuses INFOPLIST_FILE");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0811");
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-29 scope: "bundle is a cached action" — the first consult is a miss
/// that assembles and stores, the second consult with the same inputs is a
/// hit that replays the stored manifest (repairing a damaged tree without
/// re-assembly), and both paths stay tool-free.
#[test]
#[cfg(unix)]
fn bundle_is_a_cached_action_miss_then_hit() {
    let target = hello_target();
    let root = scratch("cache-root");
    write_inputs(&root, &target);
    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan lowers");
    let copy = FileCopy::new();
    let driver: Arc<hbr_fixtures::FakeDriver> = driver();
    let cache_dir = root.join(".hobereau/cache");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    let key_input = |plist_digest: String| hello_key_input(&root, &target, &plist_digest);

    let first = assemble_cached(
        &plan,
        &root,
        &copy,
        &key_input(plan.info_plist.digest_hex().expect("plist digest")),
        &cache,
        &store,
    )
    .expect("first consult assembles");
    assert!(!first.hit, "the first consult is a cache miss");
    assert!(
        driver.invocations().is_empty(),
        "the miss path invokes zero tools"
    );

    let second = assemble_cached(
        &plan,
        &root,
        &copy,
        &key_input(plan.info_plist.digest_hex().expect("plist digest")),
        &cache,
        &store,
    )
    .expect("second consult");
    assert!(second.hit, "the identical consult is a cache hit");
    assert_eq!(
        first.output.digest, second.output.digest,
        "the hit replays the same content: identical digest"
    );
    assert!(
        driver.invocations().is_empty(),
        "the hit path invokes zero tools"
    );

    // The hit path repairs a damaged tree from the stored manifest.
    std::fs::remove_file(second.output.app_dir.join("Contents/Info.plist")).expect("tree damaged");
    let repaired = assemble_cached(
        &plan,
        &root,
        &copy,
        &key_input(plan.info_plist.digest_hex().expect("plist digest")),
        &cache,
        &store,
    )
    .expect("repaired consult");
    assert!(repaired.hit, "the damaged tree still consults as a hit");
    assert!(
        repaired.output.app_dir.join("Contents/Info.plist").exists(),
        "the hit replays the stored manifest and restores the damaged member"
    );
    assert_eq!(
        repaired.output.digest, first.output.digest,
        "the repaired tree digests identically"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-29 A3: "A resource-only edit re-assembles the bundle without
/// re-linking (fake-tool invocation log proves it)." — through the cached
/// action: the edit changes the state key, the consult misses, the bundle
/// re-assembles with the new bytes, and the invocation log stays empty.
#[test]
#[cfg(unix)]
fn a3_resource_edit_reassembles_through_the_cache_without_relinking() {
    let target = hello_target();
    let root = scratch("a3-cache-root");
    write_inputs(&root, &target);
    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan lowers");
    let copy = FileCopy::new();
    let driver: Arc<hbr_fixtures::FakeDriver> = driver();
    let cache_dir = root.join(".hobereau/cache");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    let key_for = |plist_digest: String| hello_key_input(&root, &target, &plist_digest);

    let first = assemble_cached(
        &plan,
        &root,
        &copy,
        &key_for(plan.info_plist.digest_hex().expect("plist digest")),
        &cache,
        &store,
    )
    .expect("first consult");
    assert!(!first.hit, "the first consult misses");

    let edited = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::write(&edited, b"carrot: v2\n").expect("resource edited");

    let second = assemble_cached(
        &plan,
        &root,
        &copy,
        &key_for(plan.info_plist.digest_hex().expect("plist digest")),
        &cache,
        &store,
    )
    .expect("post-edit consult");
    assert!(
        !second.hit,
        "the resource edit changes the state key: the consult misses and re-assembles"
    );
    assert_ne!(
        first.output.digest, second.output.digest,
        "the re-assembly observes the resource edit"
    );
    let bundled = std::fs::read(
        second
            .output
            .app_dir
            .join("Contents/Resources/Sources/HelloApp/Assets/carrot.txt"),
    )
    .expect("bundled resource read");
    assert_eq!(
        bundled, b"carrot: v2\n",
        "the bundle carries the edited bytes"
    );
    assert!(
        driver.invocations().is_empty(),
        "A3: the resource-only edit re-assembles WITHOUT re-linking — the fake-tool invocation \
         log stays empty"
    );
    let _ = std::fs::remove_dir_all(&root);
}
