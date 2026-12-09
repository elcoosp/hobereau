//! Shared T2 fixtures for the `hbr-bundle` tests (§10): a scratch worktree
//! with a linked executable, resources and the §5.4
//! [`FakeDriver`](hbr_fixtures::FakeDriver) invocation log — zero real
//! tool invocations.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_model::{Platform, Product, Target};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-bundle-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The canonical demo target (`HelloApp`, an `.app` application with one
/// source, two resources and a framework dependency).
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
        deps: vec![hbr_model::Dependency::target("FruitKit")],
        settings: [
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
        ]
        .into_iter()
        .collect(),
    }
}

/// Writes the linked executable fixture (a tiny Mach-O object) plus the
/// target's resource files under `root`, with deterministic bytes.
pub fn write_inputs(root: &Path, target: &Target) -> PathBuf {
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
        std::fs::write(&path, resource_bytes(resource)).expect("resource written");
    }
    executable
}

/// Deterministic resource bytes derived from the path, so an edit to a
/// resource file is a one-line byte change.
pub fn resource_bytes(resource: &str) -> Vec<u8> {
    format!("{resource}: v1\n").into_bytes()
}

/// The §5.4 invocation log: a scripted (but intentionally unused) linker
/// step, so the A3 assertions can prove that bundle assembly never
/// re-links and never invokes any tool.
pub fn driver() -> Arc<FakeDriver> {
    let linked = macho_object(b"would-be link output").expect("fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["/fake/ld", "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(PathBuf::from("build/bin/HelloApp"), linked),
    ]))
}
