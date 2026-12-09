//! Shared T2 fixtures for the `hbr-sign` tests (§10): a scratch worktree
//! assembled into a real `HelloApp.app` bundle through the HM-29
//! pipeline, so every re-seal runs against the exact tree shape the
//! builder produces.

use std::path::{Path, PathBuf};

use hbr_bundle::{BundlePlan, assemble};
use hbr_fixtures::macho_object;
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-sign-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The canonical demo target (the HM-29 fixture set: one application
/// target, one nested resource, the §7 bundle identifier).
pub fn hello_target() -> Target {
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

/// Assembles the bundle under `root` and returns its `Contents`-rooted
/// app directory plus the executable source path, with deterministic
/// fixture bytes.
///
/// # Panics
///
/// Panics when the HM-29 assembly fails (the fixtures are known-good).
pub fn assemble_hello(root: &Path, target: &Target, text: &[u8]) -> PathBuf {
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    std::fs::write(&executable, macho_object(text).expect("fixture fits")).expect("exe written");
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, resource_bytes(resource)).expect("resource written");
    }
    let plan = BundlePlan::for_target(target, "build/bin/HelloApp".to_owned())
        .expect("the hello target lowers into a bundle plan");
    let copy = FileCopy::new();
    let output = assemble(&plan, root, &copy).expect("the hello bundle assembles");
    output.app_dir
}

/// Deterministic resource bytes per fixture resource.
pub fn resource_bytes(resource: &str) -> Vec<u8> {
    format!("resource payload of {resource}\n").into_bytes()
}

/// The sealed executable bytes of `app_dir`.
pub fn sealed_executable(app_dir: &Path) -> Vec<u8> {
    std::fs::read(app_dir.join("Contents/MacOS/HelloApp")).expect("sealed exe readable")
}

/// The sealed `CodeResources` bytes of `app_dir`.
pub fn sealed_code_resources(app_dir: &Path) -> Vec<u8> {
    std::fs::read(app_dir.join("Contents/_CodeSignature/CodeResources"))
        .expect("CodeResources readable")
}
