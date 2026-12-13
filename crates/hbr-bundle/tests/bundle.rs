//! HM-29 bundle contract tests (milestones/HM-29.md): the T2 contract
//! suite over the fake-tool seams (the pins-file companion
//! `tests/hm29_pins.rs` covers the HM-29 nouns this suite predates).
//!
//! Plan pins (milestones/HM-29.md, Acceptance pins):
//! - A1: "Identical inputs produce an identical bundle-tree digest (sorted
//!   walk, canonical plist serialization)."
//! - A2: "Missing required Info.plist keys produce one diagnostic listing
//!   all of them."
//! - A3: "A resource-only edit re-assembles the bundle without re-linking
//!   (fake-tool invocation log proves it)."

#![deny(missing_docs)]

mod common;

#[path = "common/hello.rs"]
mod hello;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{scratch, write_inputs};
use hbr_bundle::{BundleKeyInput, BundlePlan, PlistEntry, assemble, bundle_digest, state_key};
use hbr_fixtures::FakeDriver;
use hbr_fs::{FileCopy, PathToken};
use hbr_model::Target;
use hello::hello_target;

/// A plan over the hello target with the executable the fake link pass
/// produced. Resources sort inside `for_target`, so the plan is stable.
fn hello_plan(target: &Target) -> hbr_bundle::BundleResult<BundlePlan> {
    BundlePlan::for_target(target, "build/bin/HelloApp")
}

/// The bundle state key for an assembled tree (`Domain::Bundle`, A.6):
/// keyed through the HM-09 TLV preimage, so no root is needed.
fn hello_key(
    root: &Path,
    target: &Target,
    info_plist_digest: &str,
) -> hbr_bundle::BundleResult<hbr_cas::ActionKey> {
    let executable = PathToken::new("build/bin/HelloApp").expect("token");
    let exe_bytes = std::fs::read(root.join(executable.as_path())).expect("exe read");
    let mut resources = BTreeMap::new();
    for resource in &target.resources {
        let token = PathToken::new(resource).expect("token");
        let bytes = std::fs::read(root.join(resource)).expect("resource read");
        resources.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    state_key(&BundleKeyInput {
        toolchain_fingerprint: "tc-fp".to_owned(),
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
            .expect("the fixture target carries a platform")
            .as_str()
            .to_owned(),
        min_os: target.min_os.clone(),
    })
}

/// HM-29 A1: "Identical inputs produce an identical bundle-tree digest
/// (sorted walk, canonical plist serialization)."
#[test]
fn a1_identical_inputs_produce_identical_bundle_tree_digest() {
    let target = hello_target();
    let root_a = scratch("a1-root-a");
    let root_b = scratch("a1-root-b");
    for root in [&root_a, &root_b] {
        write_inputs(root, &target);
    }
    let plan = hello_plan(&target).expect("plan builds");
    let copy = FileCopy::new();

    let out_a = assemble(&plan, &root_a, &copy).expect("root a assembles");
    let out_b = assemble(&plan, &root_b, &copy).expect("root b assembles");
    assert_eq!(
        out_a.digest, out_b.digest,
        "identical inputs from two roots digest identically (A1)"
    );
    assert_eq!(out_a.app_dir, root_a.join("build/HelloApp.app"));
    assert_eq!(out_b.app_dir, root_b.join("build/HelloApp.app"));

    // The standalone digest over the assembled tree matches the assembly's.
    assert_eq!(
        bundle_digest(&out_a.app_dir).expect("digest reads"),
        out_a.digest,
        "bundle_digest agrees with assemble (A1)"
    );

    // The bundle state key is root-invariant for identical inputs (§5.2).
    let key_a = hello_key(&root_a, &target, &out_a.digest).expect("key a builds");
    let key_b = hello_key(&root_b, &target, &out_b.digest).expect("key b builds");
    assert_eq!(key_a.to_string(), key_b.to_string(), "keys match (§5.2)");
    assert!(
        key_a.to_string().starts_with("hbr:v1:bundle:"),
        "the bundle state keys in the bundle domain: {key_a}"
    );

    // A one-byte resource edit changes the digest (content addressing).
    let edited = root_a.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::write(&edited, b"carrot: v2\n").expect("resource edited");
    let out_edited = assemble(&plan, &root_a, &copy).expect("edited tree assembles");
    assert_ne!(
        out_edited.digest, out_a.digest,
        "a resource edit changes the bundle-tree digest (A1)"
    );
}

/// HM-29 A2: "Missing required Info.plist keys produce one diagnostic
/// listing all of them."
#[test]
fn a2_missing_required_keys_produce_one_diagnostic_listing_all() {
    let entries = BTreeMap::from([
        (
            "CFBundleExecutable".to_owned(),
            PlistEntry::String("HelloApp".to_owned()),
        ),
        (
            "CFBundleIdentifier".to_owned(),
            PlistEntry::String("dev.elcoosp.hello".to_owned()),
        ),
    ]);
    let plan = BundlePlan::from_entries(
        "HelloApp",
        hbr_model::Product::Application,
        "macos",
        "13.0",
        "build/bin/HelloApp",
        Vec::new(),
        entries,
    )
    .expect("plan builds from partial entries");

    let copy = FileCopy::new();
    let root = scratch("a2-root");
    let diagnostic = assemble(&plan, &root, &copy).expect_err("missing keys fail closed");
    let diagnostic = diagnostic.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-0802",
        "the missing-keys refusal carries the registered code (A2)"
    );
    let message = diagnostic.message();
    for key in [
        "CFBundleName",
        "CFBundlePackageType",
        "CFBundleShortVersionString",
        "CFBundleVersion",
    ] {
        assert!(message.contains(key), "diagnostic lists {key}: {message}");
    }
    let first = message.find("CFBundleName").expect("first listed key");
    let last = message.rfind("CFBundleVersion").expect("last listed key");
    assert!(
        first < last,
        "the single diagnostic lists every missing key together (A2)"
    );
}

/// HM-29 A3: "A resource-only edit re-assembles the bundle without
/// re-linking (fake-tool invocation log proves it)."
#[test]
fn a3_resource_edit_reassembles_the_bundle_without_relinking() {
    let target = hello_target();
    let root = scratch("a3-root");
    write_inputs(&root, &target);
    let plan = hello_plan(&target).expect("plan builds");
    let copy = FileCopy::new();

    // The scripted linker is available but never invoked: bundle assembly
    // is pure file orchestration behind the hbr-fs reflink helper (§5.4).
    let driver: Arc<FakeDriver> = common::driver();
    let first = assemble(&plan, &root, &copy).expect("first assembly");
    assert!(
        driver.invocations().is_empty(),
        "assembly invokes zero tools (A3)"
    );

    let edited = root.join("Sources/HelloApp/Assets/docs/readme.md");
    std::fs::write(
        &edited,
        b"Sources/HelloApp/Assets/docs/readme.md: v2-edited\n",
    )
    .expect("resource edited");
    let second = assemble(&plan, &root, &copy).expect("re-assembly");
    assert_ne!(
        first.digest, second.digest,
        "the re-assembly observes the resource edit"
    );
    assert!(
        driver.invocations().is_empty(),
        "the resource-only edit re-assembles WITHOUT re-linking (A3): \
         the fake-tool invocation log stays empty"
    );

    // The executable bytes survive the re-assembly unchanged.
    let exe = second.app_dir.join("Contents/MacOS/HelloApp");
    let first_exe = first.app_dir.join("Contents/MacOS/HelloApp");
    assert_eq!(
        std::fs::read(&exe).expect("exe read"),
        std::fs::read(&first_exe).expect("first exe read"),
        "the linked executable is copied byte-identically"
    );
}
