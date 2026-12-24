//! HM-71 seam tests (milestones/HM-71.md), the compile half: the
//! multi-platform compile planner — one plan per supported platform
//! (`Target::multi_platform_set`, the `SUPPORTS_MACCATALYST` expansion),
//! each slice with its own destination-derived triple (`-macabi` for
//! Catalyst), its own `build/<platform>` output prefix (no output
//! collisions) and the typed `HBR-3102` refusal for a target that
//! declares no platform. The linker half of A1 rides
//! `crates/hbr-link/tests/hm71_pins.rs`, the model half
//! `crates/hbr-model/tests/hm71_pins.rs`, the bundle half
//! `crates/hbr-bundle/tests/hm71_pins.rs`.
//!
// Plan pins (milestones/HM-71.md, Acceptance pins):
// - A1: "A Catalyst build uses the macabi triple, the macOS SDK with
//   iOSSupport search paths and the Mac Catalyst linker platform (golden
//   argv)." (the compile/triple half)
// - A2: "A multi-platform target plans one product per supported
//   platform with distinct build dirs and no output collisions."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::config;
use hbr_compile::{
    CompileConfig, CompileError, SwiftUnit, multi_platform_compile_plans, swiftc_action,
};
use hbr_diag::{Code, registry};
use hbr_fixtures::FakeDriver;
use hbr_model::{Destination, Platform, Product, Target};

/// A minimal multi-platform canonical target: one swift source, the
/// `SUPPORTS_MACCATALYST` expansion riding the iOS product (the model
/// pins own the set derivation; the planner consults it).
fn multi_platform_target(platforms: Vec<Platform>, settings: &[(&str, &str)]) -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms,
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "14.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    }
}

/// A planning-only config over `root`: planning synthesizes argv and
/// declared outputs without invoking any tool, so a driver with no
/// scripted steps keeps the plan honest (any invocation would fail).
fn plan_config(root: &Path) -> CompileConfig {
    config(root, Arc::new(FakeDriver::new(Vec::new())))
}

/// Stages the target's sources under `root` (the plan synthesis reads
/// the files' metadata; their bytes are irrelevant to planning).
fn stage_sources(root: &Path) {
    let path = root.join("Sources/HelloApp/main.swift");
    std::fs::create_dir_all(path.parent().expect("source parent")).expect("source dir");
    std::fs::write(&path, "// main.swift\n").expect("source written");
}

/// The per-platform slice config the planner lowers (the same
/// `Destination::for_platform` consult, one destination per slice).
fn slice_config(root: &Path, platform: Platform) -> CompileConfig {
    let mut config = plan_config(root);
    config.destination = Some(Destination::for_platform(platform));
    platform.as_str().clone_into(&mut config.platform);
    config
}

/// The demo target's one swift unit for `platform` (the fields the
/// swift action synthesis consults).
fn swift_unit(platform: Platform) -> SwiftUnit {
    SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "HelloApp".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "14.0".to_owned(),
        platform: platform.as_str().to_owned(),
        settings: BTreeMap::new(),
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        bridging_header: None,
        macro_plugins: Vec::new(),
        overlay: None,
    }
}

/// The `-target` value of a swiftc argv.
fn target_triple(argv: &[String]) -> String {
    argv.iter()
        .position(|element| element == "-target")
        .and_then(|index| argv.get(index + 1))
        .cloned()
        .expect("the swiftc argv carries -target")
}

// A1 (compile half): "A Catalyst build uses the macabi triple, ..."
/// The Catalyst slice's triple derives through the slice's destination
/// (`Destination::for_platform(Catalyst)`, never a constant): the
/// `arm64-apple-ios14.0-macabi` spelling with the target's deployment
/// minimum, while the macOS and iOS slices of the same target spell
/// their own platforms. The consult rides the same per-slice config the
/// planner lowers (one `Destination::for_platform` destination per
/// supported platform).
#[test]
fn a1_the_catalyst_slice_derives_the_macabi_triple_through_the_destination() {
    let root = common::scratch("hm71-catalyst-triple");
    stage_sources(&root);
    for (platform, expected_suffix) in [
        (Platform::Ios, "-apple-ios14.0"),
        (Platform::MacOs, "-apple-macos14.0"),
        (Platform::Catalyst, "-apple-ios14.0-macabi"),
    ] {
        let config = slice_config(&root, platform);
        let action =
            swiftc_action(&config, &swift_unit(platform)).expect("the slice's swift unit plans");
        assert_eq!(
            target_triple(action.argv()),
            format!("arm64{expected_suffix}"),
            "the {} slice's triple derives through its destination",
            platform.as_str()
        );
    }
}

// A2: "A multi-platform target plans one product per supported platform
// with distinct build dirs and no output collisions."
/// The compile half of A2: three slices, each with its own
/// `build/<platform>` build dir, and the declared outputs of the three
/// slices are pairwise disjoint — no two platforms write the same path.
#[test]
fn a2_plans_carry_distinct_build_dirs_and_disjoint_outputs() {
    let root = common::scratch("hm71-compile-dirs");
    stage_sources(&root);
    let target = multi_platform_target(
        vec![Platform::Ios, Platform::MacOs],
        &[("SUPPORTS_MACCATALYST", "YES")],
    );
    let plans = multi_platform_compile_plans(&plan_config(&root), &target)
        .expect("the three-platform set plans");
    let build_dirs: Vec<&str> = plans.iter().map(|p| p.build_dir.as_str()).collect();
    assert_eq!(
        build_dirs,
        vec!["build/ios", "build/macos", "build/catalyst"],
        "one distinct build dir per supported platform"
    );
    let mut outputs: Vec<&str> = Vec::new();
    for slice in &plans {
        for object in &slice.plan.objects {
            assert!(
                object.path.starts_with(slice.build_dir.as_str()),
                "the slice's outputs live under its build dir (the phase-1 \
                 per-platform layout): {} under {}",
                object.path,
                slice.build_dir
            );
            outputs.push(object.path.as_str());
        }
    }
    outputs.sort_unstable();
    let distinct = outputs.len();
    outputs.dedup();
    assert_eq!(
        outputs.len(),
        distinct,
        "the slices' declared outputs share no path: {outputs:?}"
    );
}

// A2 (the typed refusal): the planner refuses a target that declares no
// platform with the registered `HBR-3102` diagnostic.
/// A target with an empty platform set refuses typed before any slice
/// plans — the `CompileError::MultiPlatformPlanInvalid` variant, its
/// diagnostic code `HBR-3102`, the detail naming the target.
#[test]
fn a2_the_planner_refuses_an_empty_platform_set_with_hbr_3102() {
    let root = common::scratch("hm71-empty-refusal");
    let target = multi_platform_target(Vec::new(), &[]);
    let error = multi_platform_compile_plans(&plan_config(&root), &target)
        .expect_err("a target with no platform refuses");
    assert!(
        matches!(error, CompileError::MultiPlatformPlanInvalid { .. }),
        "the typed multi-platform refusal: {error:?}"
    );
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-3102",
        "the refusal maps to the registered HBR-3102 diagnostic"
    );
    assert!(
        error.diagnostic().message().contains("HelloApp"),
        "the detail names the refusing target: {}",
        error.diagnostic().message()
    );
}

// A2 (the registry contract, C.3): the code the refusal mints is
// registered in `crates/hbr-diag/registry.toml` inside hbr-compile's
// block — the registry is the single source of truth the codegen reads.
/// The `HBR-3102` diagnostic is a registry entry owned by hbr-compile
/// (the C.3 append-only contract; the in-file constant and the registry
/// entry must agree).
#[test]
fn a2_the_multi_platform_refusal_code_is_registered_in_the_diag_registry() {
    let entry = registry()
        .entry(Code::new(3102))
        .expect("HBR-3102 is a registered diagnostic code");
    assert_eq!(
        entry.crate_name(),
        "hbr-compile",
        "the owning crate's block"
    );
    assert_eq!(
        entry.message(),
        "multi-platform compile plan is invalid: {detail}",
        "the registry message template is the diagnostic's canonical shape"
    );
}
