//! HM-71 pins (`milestones/HM-71.md`), the model half: the
//! multi-platform target set (the `SUPPORTS_MACCATALYST` expansion), the
//! Designed-for-iPad detection consult, the SDK-supplied Catalyst
//! version map (A3) and the `PLATFORM_NAME`-conditional settings
//! (`KEY[platform=…]`) the scope names.

use std::collections::BTreeMap;

use hbr_model::{CatalystVersionMap, Platform, Project, SettingsContext, Target};

/// A minimal canonical target with `platforms` and the given settings.
fn target(platforms: Vec<Platform>, settings: &[(&str, &str)]) -> Target {
    Target {
        name: "Hello".to_owned(),
        product: hbr_model::Product::Application,
        platforms,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/Hello/main.swift".to_owned()],
        resources: Vec::new(),
        headers: Vec::new(),
        deps: Vec::new(),
        settings: settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
    }
}

// Plan pin (milestones/HM-71.md, Acceptance pins):
// - A2: "A multi-platform target plans one product per supported
//   platform with distinct build dirs and no output collisions."
/// The supported-platform set of a multi-platform target: the canonical
/// declared platforms in order, deduplicated, plus the Catalyst
/// expansion when `SUPPORTS_MACCATALYST` rides an iOS target — one
/// product per supported platform (the planner consults exactly this
/// set).
#[test]
fn a2_the_multi_platform_set_expands_supports_maccatalyst() {
    let plain = target(vec![Platform::Ios, Platform::MacOs], &[]);
    assert_eq!(
        plain.multi_platform_set(),
        vec![Platform::Ios, Platform::MacOs],
        "no Catalyst support flag, no expansion"
    );
    let catalyst = target(
        vec![Platform::Ios, Platform::MacOs],
        &[("SUPPORTS_MACCATALYST", "YES")],
    );
    assert_eq!(
        catalyst.multi_platform_set(),
        vec![Platform::Ios, Platform::MacOs, Platform::Catalyst],
        "SUPPORTS_MACCATALYST=YES on an iOS target appends the Catalyst product"
    );
    let duplicates = target(vec![Platform::Ios, Platform::Ios, Platform::MacOs], &[]);
    assert_eq!(
        duplicates.multi_platform_set(),
        vec![Platform::Ios, Platform::MacOs],
        "duplicate declarations collapse in order"
    );
    let catalyzed = target(vec![Platform::MacOs], &[("SUPPORTS_MACCATALYST", "YES")]);
    assert_eq!(
        catalyzed.multi_platform_set(),
        vec![Platform::MacOs],
        "Catalyst expands only off an iOS product"
    );
}

/// The Designed-for-iPad detection consult (HM-71 scope): an iOS target
/// that carries no Catalyst expansion ships the iOS product macOS can
/// run — the iOS product doubles as the macOS product.
#[test]
fn the_designed_for_ipad_consult_reads_the_expansion() {
    let ios_only = target(vec![Platform::Ios], &[]);
    assert!(
        ios_only.designed_for_ipad(),
        "iOS-only: the iPad app runs on macOS"
    );
    let catalyzed = target(vec![Platform::Ios], &[("SUPPORTS_MACCATALYST", "YES")]);
    assert!(
        !catalyzed.designed_for_ipad(),
        "the Catalyst expansion ships a dedicated macOS product instead"
    );
    let macos = target(vec![Platform::MacOs], &[]);
    assert!(
        !macos.designed_for_ipad(),
        "a macOS target is not an iPad app"
    );
}

// Plan pin (milestones/HM-71.md, Acceptance pins):
// - A3: "iOS-to-macOS version mapping comes from SDK data, not
//   constants."
/// The Catalyst version map is SUPPLIED data — the pairs the SDK probe
/// recorded — and the consult reads it; the map carries no built-in
/// rows, so an unknown iOS version refuses (typed at the consults that
/// need the value) instead of a hard-coded guess.
#[test]
fn a3_the_version_map_is_sdk_data_not_constants() {
    let empty = CatalystVersionMap::from_pairs(Vec::new());
    assert_eq!(
        empty.ios_to_macos("14.0"),
        None,
        "no built-in rows: empty map, no answer"
    );
    let map = CatalystVersionMap::from_pairs(vec![
        ("11.0".to_owned(), "14.0".to_owned()),
        ("13.1".to_owned(), "17.1".to_owned()),
    ]);
    assert_eq!(
        map.ios_to_macos("14.0"),
        Some("11.0"),
        "the recorded macOS row"
    );
    assert_eq!(map.ios_to_macos("17.1"), Some("13.1"));
    assert_eq!(
        map.ios_to_macos("18.0"),
        None,
        "an unrecorded row is absent, not guessed"
    );
    assert_eq!(
        map.macos_to_ios("11.0"),
        Some("14.0"),
        "the reverse consult reads the same recorded pairs"
    );
}

/// The `PLATFORM_NAME`-conditional settings (HM-71 scope): a
/// `KEY[platform=<name>]` assignment matches the context's canonical
/// platform name and refuses on the others.
#[test]
fn platform_conditional_settings_match_the_context_platform() {
    let project = Project {
        name: "Hello".to_owned(),
        targets: Vec::new(),
        settings: BTreeMap::new(),
        provenance: None,
    };
    let conditional = target(
        vec![Platform::Ios, Platform::MacOs],
        &[("OTHER_SWIFT_FLAGS[platform=ios]", "-DIOS")],
    );
    let keys = ["OTHER_SWIFT_FLAGS".to_owned()];
    let ios_context = SettingsContext::new("Hello", "Hello", "Debug", Platform::Ios);
    let resolved = hbr_model::resolved_settings(
        &project,
        &conditional,
        &ios_context,
        &BTreeMap::new(),
        &keys,
    )
    .expect("resolves");
    assert_eq!(
        resolved.get("OTHER_SWIFT_FLAGS").map(String::as_str),
        Some("-DIOS"),
        "the iOS context matches the platform condition"
    );
    let macos_context = SettingsContext::new("Hello", "Hello", "Debug", Platform::MacOs);
    let resolved = hbr_model::resolved_settings(
        &project,
        &conditional,
        &macos_context,
        &BTreeMap::new(),
        &keys,
    )
    .expect("resolves");
    assert!(
        !resolved.contains_key("OTHER_SWIFT_FLAGS"),
        "the macOS context does not match the ios condition"
    );
}
