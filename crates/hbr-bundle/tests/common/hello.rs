//! The canonical macOS demo target (shared by the bundle pins that
//! exercise the macOS `Contents` layout; opt in with
//! `#[path = "common/hello.rs"] mod hello;`).

use hbr_model::{Platform, Product, Target};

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
