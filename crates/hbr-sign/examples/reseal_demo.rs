//! The HM-13 demo (docs/ARCHITECTURE.md §13, `examples/reseal_demo.rs`):
//! assembles the demo bundle with the HM-11 pipeline, re-seals it, prints
//! the re-seal report and the parsed `SuperBlob` structure — the exact T2
//! golden shape, without any tool invocation.
//!
//! Run: `cargo run -p hbr-sign --example reseal_demo`

use std::path::Path;

use hbr_bundle::{BundlePlan, assemble};
use hbr_fixtures::macho_object;
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};
use hbr_sign::{CSSLOT_CODEDIRECTORY, CodeDirectory, SuperBlob, reseal};

/// The demo target: one application target, two nested resources, the
/// §7 bundle identifier.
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
        settings: [(
            "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
            "dev.elcoosp.hello".to_owned(),
        )]
        .into_iter()
        .collect(),
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-sign-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let target = hello_target();

    // Deterministic inputs: a fixture executable and two resources.
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    std::fs::write(
        &executable,
        macho_object(b"demo __TEXT").expect("fixture fits"),
    )
    .expect("exe written");
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, format!("demo payload of {resource}\n")).expect("resource written");
    }

    // Assemble (HM-11) and re-seal (HM-13) — zero tool invocations.
    let plan =
        BundlePlan::for_target(&target, "build/bin/HelloApp".to_owned()).expect("plan lowers");
    let output = assemble(&plan, &root, &FileCopy::new()).expect("bundle assembles");
    let report = reseal(&output.app_dir).expect("the bundle re-seals");

    println!("app:       {}", output.app_dir.display());
    println!("identity:  {}", report.identifier);
    println!("mechanism: {:?}", report.mechanism);
    println!("blob:      {}", report.blob_sha256);
    println!(
        "CodeResources: {} ({} code slots, {} special slots)",
        report.code_resources_sha256, report.code_slots, report.special_slots
    );

    // Parse the sealed blob back: the golden structure, printed.
    let exe = std::fs::read(output.app_dir.join("Contents/MacOS/HelloApp")).expect("exe readable");
    let mut blob_at = None;
    for candidate in (8..=exe.len()).step_by(4) {
        let offset = exe.len() - candidate;
        if u32::from_be_bytes(exe[offset..offset + 4].try_into().expect("4 bytes")) == 0xFADE_0B0B {
            blob_at = Some(offset);
            break;
        }
    }
    let blob_at = blob_at.expect("the sealed blob is trailing");
    let superblob = SuperBlob::parse(&exe[blob_at..]).expect("the sealed blob parses");
    let directory = CodeDirectory::parse(
        superblob
            .slot(CSSLOT_CODEDIRECTORY)
            .expect("code directory slot"),
    )
    .expect("the code directory parses");
    println!("code slots: {}", directory.code_slots.len());
    for (slot, hash) in &directory.special {
        use std::fmt::Write as _;
        let mut hex = String::with_capacity(16);
        for byte in hash.iter().take(8) {
            let _ = write!(hex, "{byte:02x}");
        }
        println!("special slot -{}: {}…", slot.slot(), hex);
    }
    println!(
        "CodeResources:\n{}",
        std::fs::read_to_string(
            Path::new(&output.app_dir).join("Contents/_CodeSignature/CodeResources")
        )
        .expect("CodeResources readable")
    );

    // Idempotency: sealing again reproduces byte-identical output.
    let again = reseal(&output.app_dir).expect("re-seal is idempotent");
    assert_eq!(
        report, again,
        "re-sealing an already-sealed tree is a no-op"
    );
    let _ = std::fs::remove_dir_all(&root);
}
