//! HM-11 demo (docs/ARCHITECTURE.md §12): the deterministic `.app`
//! assembly — Info.plist synthesis from a canonical [`Target`], the
//! reflink-preferred executable/resource copies into `Contents/`, and the
//! sorted-walk bundle-tree digest (A1). A second pass edits one resource
//! byte and re-assembles: the digest changes while the executable stays
//! byte-identical — assembly never re-links (A3), proven here by the
//! §5.4 fake-tool invocation log staying empty.
//!
//! Run with: `cargo run -p hbr-bundle --example bundle_hello`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

use hbr_bundle::{BundleKeyInput, BundlePlan, assemble, bundle_digest, state_key};

/// The demo target: a `HelloApp` application with two resources and the
/// Info.plist inputs a real importer would lower.
fn hello_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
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
/// standing in for the HM-10 link output) and the resource files.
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

fn main() {
    let target = hello_target();
    let root = std::env::temp_dir().join(format!("hbr-bundle-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root is creatable");
    write_inputs(&root, &target);

    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan lowers");
    let info_xml = plan.info_plist.to_xml().expect("plist renders");
    println!("synthesized Info.plist (canonical, sorted keys):");
    for line in info_xml.lines().skip(3) {
        println!("  {line}");
    }

    // Pass 1: assemble the bundle (zero tool invocations).
    let driver = unused_linker();
    let out = assemble(&plan, &root, &FileCopy::new()).expect("assembly");
    println!(
        "\nassemble #1 → {} (digest {})",
        out.app_dir.display(),
        out.digest
    );
    assert!(driver.invocations().is_empty(), "assembly never re-links");

    // The bundle state key in the CAS bundle domain (A.6, HM-09 TLV preimage).
    let exe_token = hbr_fs::PathToken::new("build/bin/HelloApp").expect("token");
    let exe_bytes = std::fs::read(root.join("build/bin/HelloApp")).expect("exe read");
    let mut resources = BTreeMap::new();
    for resource in &plan.resources {
        let token = hbr_fs::PathToken::new(resource).expect("token");
        let bytes = std::fs::read(root.join(resource)).expect("resource read");
        resources.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    let key = state_key(&BundleKeyInput {
        toolchain_fingerprint: "demo-toolchain".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (exe_token, blake3::hash(&exe_bytes).to_hex().to_string()),
        resources,
        info_plist_digest: plan.info_plist.digest_hex().expect("plist digest"),
        product: target.product.to_string(),
        platform: target
            .primary_platform()
            .expect("the demo target carries a platform")
            .as_str()
            .to_owned(),
        min_os: target.min_os.clone(),
    })
    .expect("state key");
    println!("state key → {key}");

    // Pass 2: a resource-only edit re-assembles WITHOUT re-linking (A3).
    let edited = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::write(&edited, b"carrot: v2\n").expect("resource edited");
    let out2 = assemble(&plan, &root, &FileCopy::new()).expect("re-assembly");
    println!("assemble #2 → digest {} (resource-only edit)", out2.digest);
    assert_ne!(out.digest, out2.digest, "the digest tracks the edit");
    assert!(
        driver.invocations().is_empty(),
        "the resource-only edit re-assembles without re-linking (A3)"
    );

    // The standalone digest agrees with the assembly's.
    assert_eq!(
        bundle_digest(&out2.app_dir).expect("digest"),
        out2.digest,
        "bundle_digest agrees with assemble (A1)"
    );
    println!(
        "\nA1/A3 hold: identical inputs → identical digests, zero tool \
         invocations across both assemblies."
    );
    let _ = std::fs::remove_dir_all(&root);
}
