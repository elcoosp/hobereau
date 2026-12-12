//! HM-07 canonical-IR contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-07 A3): "Unknown product types
//! produce a diagnostic, never a silent skip."

use std::collections::BTreeMap;
use std::str::FromStr;

use hbr_model::{Dependency, ModelError, Platform, Product, Target};

#[test]
fn section_5_6_product_set_parses_from_canonical_names() {
    let expected = [
        ("Application", Product::Application),
        ("Framework", Product::Framework),
        ("StaticLib", Product::StaticLib),
        ("DynamicLib", Product::DynamicLib),
        ("Bundle", Product::Bundle),
        ("AppExtension", Product::AppExtension),
        ("TestBundle", Product::TestBundle),
    ];
    for (name, product) in expected {
        assert_eq!(Product::from_name(name).expect("canonical name"), product);
        assert_eq!(Product::from_str(name).expect("FromStr"), product);
        assert_eq!(product.as_str(), name, "as_str round-trips");
    }
}

#[test]
fn a3_unknown_product_name_is_a_typed_diagnostic_not_a_silent_skip() {
    let error = Product::from_name("SharedLibrary").expect_err("unknown product fails");
    let diag = error.diagnostic();
    assert_eq!(diag.code().to_string(), "HBR-0403", "registered code");
    assert!(
        diag.message().contains("SharedLibrary"),
        "the offending name is quoted: {diag:?}"
    );
    assert!(
        diag.remediation().contains("Application"),
        "remediation names the supported set: {diag:?}"
    );
}

#[test]
fn platform_parses_the_set_and_fails_closed_outside_it() {
    // HM-66 widened the set; the canonical names still round-trip and
    // everything outside it fails closed with the registered code.
    assert_eq!(
        Platform::from_name("macos").expect("macos"),
        Platform::MacOs
    );
    assert_eq!(Platform::MacOs.as_str(), "macos");
    for (name, platform) in [
        ("ios", Platform::Ios),
        ("tvos", Platform::TvOs),
        ("watchos", Platform::WatchOs),
        ("visionos", Platform::VisionOs),
        ("catalyst", Platform::Catalyst),
    ] {
        assert_eq!(Platform::from_name(name), Ok(platform), "{name}");
        assert_eq!(Platform::from_str(name), Ok(platform), "{name}");
    }
    let error = Platform::from_name("iphoneos").expect_err("SDKROOT spelling is not a name");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
    let error = Platform::from_str("windowsce").expect_err("FromStr fails too");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
}

#[test]
fn target_is_a_plain_ir_record_with_public_fields() {
    let target = Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["src/app/main.swift".to_owned()],
        resources: vec!["src/app/Assets/x.txt".to_owned()],
        deps: vec![Dependency::target("HelloCore")],
        settings: BTreeMap::default(),
    };
    assert_eq!(target.name, "HelloApp");
    assert_eq!(target.product, Product::Application);
    assert_eq!(target.min_os, "13.0");
    assert_eq!(target.sources.len(), 1);
    assert_eq!(target.resources.len(), 1);
    assert_eq!(target.deps.len(), 1);
}

#[test]
fn model_errors_render_registered_diagnostics() {
    let cases = [
        ModelError::UnknownProduct {
            detail: "nope".to_owned(),
        },
        ModelError::UnknownPlatform {
            detail: "nope".to_owned(),
        },
        ModelError::SettingsExpansion {
            detail: "nope".to_owned(),
        },
        ModelError::Manifest {
            detail: "nope".to_owned(),
        },
    ];
    for error in cases {
        let diag = error.diagnostic();
        assert!(
            !diag.remediation().is_empty(),
            "every model error carries remediation: {diag:?}"
        );
        assert!(
            diag.context()
                .get("origin")
                .is_some_and(|origin| origin == "hbr-model"),
            "origin context names the owning crate: {diag:?}"
        );
    }
}
