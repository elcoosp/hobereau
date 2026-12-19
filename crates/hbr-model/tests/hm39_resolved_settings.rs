//! HM-39 — Differential oracle I: build settings parity with xcodebuild
//! (`milestones/HM-39.md`), the `hbr-model` half: the resolved-settings
//! seam the parity engine compares against the recorded oracle.
//!
//! The HM-39 goal is quoted verbatim in the pin below. The oracle compares
//! **resolved** settings — this file pins that "resolved values" exist as
//! a public model API: the canonical [`hbr_model::target_settings_stack`]
//! composed for one project/target/context and every requested key fully
//! expanded through it. The xtask half (the capture schema, the parity
//! engine, the ratchet and the `cargo xtask oracle` commands) is pinned
//! in `xtask/tests/oracle.rs`.

use std::collections::BTreeMap;

use hbr_model::{Platform, Product, Project, SettingsContext, Target, resolved_settings};

/// The HM-39 goal line this API serves, quoted verbatim:
/// "Keep the settings engine honest: compare resolved settings with \
/// xcodebuild -showBuildSettings -json captures, checked in as fixtures \
/// so Linux T2 enforces parity."
const PIN_GOAL: &str = "Keep the settings engine honest: compare resolved \
settings with xcodebuild -showBuildSettings -json captures, checked in as \
fixtures so Linux T2 enforces parity.";

/// A minimal target with one target-level setting and one conditional
/// (the layering the parity comparison rides).
fn sample_target() -> Target {
    let mut target = Target::new("HelloApp", Product::Application, Vec::new());
    target
        .settings
        .insert("PRODUCT_NAME".to_owned(), "$(TARGET_NAME)".to_owned());
    target.settings.insert(
        "OTHER_SWIFT_FLAGS[sdk=macosx]".to_owned(),
        "-enable-testing".to_owned(),
    );
    target
}

#[test]
fn resolved_settings_expand_every_requested_key_through_the_canonical_stack() {
    println!("pin: {PIN_GOAL}");

    let project = Project::new("HelloPackage");
    let target = sample_target();
    let context = SettingsContext::new("HelloPackage", "HelloApp", "Debug", Platform::MacOs);
    let keys = [
        "PRODUCT_NAME".to_owned(),
        "BUILT_PRODUCTS_DIR".to_owned(),
        "TARGET_NAME".to_owned(),
        "CONFIGURATION".to_owned(),
    ];

    let resolved = resolved_settings(&project, &target, &context, &BTreeMap::new(), &keys)
        .expect("every requested key resolves");

    // The target layer expands against the builtins layer ($(TARGET_NAME)
    // is a builtin value) — the resolution is the real canonical stack,
    // not a flat lookup.
    assert_eq!(
        resolved.get("PRODUCT_NAME").map(String::as_str),
        Some("HelloApp"),
        "the target value expands through the builtin TARGET_NAME"
    );
    // The hermetic directory chain (ADR-0016): BUILT_PRODUCTS_DIR =
    // $(CONFIGURATION_BUILD_DIR) = $(BUILD_DIR) under `.hobereau/build`.
    assert_eq!(
        resolved.get("BUILT_PRODUCTS_DIR").map(String::as_str),
        Some(".hobereau/build/Debug"),
        "the builtin chain fully expands"
    );
    assert_eq!(
        resolved.get("TARGET_NAME").map(String::as_str),
        Some("HelloApp")
    );
    assert_eq!(
        resolved.get("CONFIGURATION").map(String::as_str),
        Some("Debug")
    );
}

#[test]
fn resolved_settings_layers_resolve_in_canonical_precedence() {
    // The CLI layer outranks the target layer, which outranks the project
    // layer (HM-19's canonical order the parity comparison must honor).
    let mut project = Project::new("HelloPackage");
    project
        .settings
        .insert("GCC_OPTIMIZATION_LEVEL".to_owned(), "project".to_owned());
    let mut target = Target::new("HelloApp", Product::Application, Vec::new());
    target
        .settings
        .insert("GCC_OPTIMIZATION_LEVEL".to_owned(), "target".to_owned());
    let context = SettingsContext::new("HelloPackage", "HelloApp", "Debug", Platform::MacOs);
    let cli = BTreeMap::from([("GCC_OPTIMIZATION_LEVEL".to_owned(), "cli".to_owned())]);

    let resolved = resolved_settings(
        &project,
        &target,
        &context,
        &cli,
        &["GCC_OPTIMIZATION_LEVEL".to_owned()],
    )
    .expect("the key resolves");
    assert_eq!(
        resolved.get("GCC_OPTIMIZATION_LEVEL").map(String::as_str),
        Some("cli"),
        "the CLI layer wins the canonical order"
    );

    let without_cli = resolved_settings(
        &project,
        &target,
        &context,
        &BTreeMap::new(),
        &["GCC_OPTIMIZATION_LEVEL".to_owned()],
    )
    .expect("the key resolves");
    assert_eq!(
        without_cli
            .get("GCC_OPTIMIZATION_LEVEL")
            .map(String::as_str),
        Some("target"),
        "the target layer outranks the project layer"
    );
}

#[test]
fn resolved_settings_resolves_conditional_keys_against_the_context() {
    let project = Project::new("HelloPackage");
    let target = sample_target();
    let context = SettingsContext::new("HelloPackage", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx");
    let resolved = resolved_settings(
        &project,
        &target,
        &context,
        &BTreeMap::new(),
        &["OTHER_SWIFT_FLAGS".to_owned()],
    )
    .expect("the conditional key resolves");
    assert_eq!(
        resolved.get("OTHER_SWIFT_FLAGS").map(String::as_str),
        Some("-enable-testing"),
        "the [sdk=macosx] conditional matches the context's sdk"
    );
}

#[test]
fn resolved_settings_leaves_undefined_keys_absent_not_empty() {
    // The parity engine must distinguish "ours does not define the key"
    // (a mismatch state) from an empty value: an undefined key is absent
    // from the resolved map, never an empty string.
    let project = Project::new("HelloPackage");
    let target = sample_target();
    let context = SettingsContext::new("HelloPackage", "HelloApp", "Debug", Platform::MacOs);
    let resolved = resolved_settings(
        &project,
        &target,
        &context,
        &BTreeMap::new(),
        &[
            "PRODUCT_NAME".to_owned(),
            "NEVER_DEFINED_ANYWHERE".to_owned(),
        ],
    )
    .expect("defined keys resolve");
    assert!(resolved.contains_key("PRODUCT_NAME"));
    assert!(
        !resolved.contains_key("NEVER_DEFINED_ANYWHERE"),
        "an undefined key is absent, not empty"
    );
}
