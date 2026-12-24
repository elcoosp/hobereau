//! HM-43 acceptance pins (milestones/HM-43.md): mixed `ObjC`/Swift framework
//! targets — the phase ordering with the generated `ObjC` interface header,
//! the bridging header, the framework VFS overlay and the C++ interop
//! argv — on the real seams: the plan-level mixed factory over the
//! [`hbr_fixtures::FakeDriver`] script (T2), the settings-driven swiftc
//! and clang argv synthesis, and the HM-42 scan graph the swift half
//! consumes.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_compile::{
    CompileConfig, ModuleScanGraph, SwiftHeaderInput, SwiftUnit, clang_action, mixed_target_plan,
    parse_scan_dependencies, sanitize_module_name, swiftc_action,
};
use hbr_fixtures::FakeDriver;
use hbr_graph::Action;
use hbr_model::{Product, Target};

/// The scan output the mixed framework's swift half consumes: the swift
/// module `MyKit` imports the clang module `MyKitCore` (the phase-1 noun
/// "clang modules for Swift first").
const SCAN_JSON: &str = r#"{
  "mainModuleName": "MyKit",
  "modules": [
    { "swift": "MyKit" },
    {
      "modulePath": "build/MyKit/MyKit.swiftmodule",
      "sourceFiles": ["Sources/MyKit/MyKit.swift"],
      "directDependencies": [{ "clang": "MyKitCore" }],
      "details": { "swift": {} }
    },
    { "clang": "MyKitCore" },
    {
      "modulePath": "",
      "sourceFiles": ["Sources/MyKitCore/Core.h"],
      "directDependencies": [],
      "details": {
        "clang": {
          "moduleMapPath": "Sources/MyKitCore/module.modulemap",
          "commandLine": [
            "clang", "-cc1", "-emit-pcm", "-fmodule-name=MyKitCore",
            "-fmodule-map-file=Sources/MyKitCore/module.modulemap"
          ]
        }
      }
    }
  ]
}"#;

/// The mixed framework fixture: one swift source, one `ObjC` source that
/// includes the generated `-Swift.h`, one `ObjC` source that does not, and
/// the framework headers (public, private, module map).
fn fixture(root: &std::path::Path) {
    exec::put(root, "Sources/MyKit/MyKit.swift", "public let kit = 1\n");
    exec::put(
        root,
        "Sources/MyKit/ObjcUser.m",
        "#import \"MyKit-Swift.h\"\nint user(void) { return 1; }\n",
    );
    exec::put(
        root,
        "Sources/MyKit/PlainObjc.m",
        "#import <Foundation/Foundation.h>\nint plain(void) { return 2; }\n",
    );
    exec::put(root, "Sources/MyKit/Headers/MyKit.h", "int kit_header;\n");
    exec::put(
        root,
        "Sources/MyKit/PrivateHeaders/Secret.h",
        "int secret_header;\n",
    );
    exec::put(
        root,
        "Sources/MyKit/Headers/module.modulemap",
        "framework module MyKit { umbrella header \"MyKit.h\" }\n",
    );
    exec::put(root, "Sources/MyKitCore/Core.h", "int core;\n");
    exec::put(
        root,
        "Sources/MyKitCore/module.modulemap",
        "module MyKitCore { header \"Core.h\" }\n",
    );
}

/// The mixed framework target (HM-43 A1's noun).
fn mixed_target() -> Target {
    Target::new(
        "MyKit",
        Product::Framework,
        vec![
            "Sources/MyKit/ObjcUser.m".to_owned(),
            "Sources/MyKit/PlainObjc.m".to_owned(),
            "Sources/MyKit/MyKit.swift".to_owned(),
        ],
    )
    .with_headers(vec![
        "Sources/MyKit/Headers/MyKit.h".to_owned(),
        "Sources/MyKit/PrivateHeaders/Secret.h".to_owned(),
        "Sources/MyKit/Headers/module.modulemap".to_owned(),
    ])
}

/// A1: "A mixed `ObjC`/Swift framework target is planned in the correct phase
/// order (Swift emits -Swift.h before dependent `ObjC` TUs compile)." — the
/// plan carries the three phases (clang modules for Swift first, the swift
/// module emitting the generated header, the `ObjC` TUs), the swift action
/// argv emits the `-Swift.h` at its deterministic path, every `ObjC` TU that
/// includes the header carries the swift action as a graph dep (so the
/// scheduler orders it first) and loads the header directory, and the
/// flattened action list reflects the phase order.
#[test]
fn a1_mixed_framework_target_is_planned_in_the_correct_phase_order() {
    let root = common::scratch("a1-phase-order");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let plan =
        mixed_target_plan(&config, &mixed_target(), Some(&graph)).expect("the mixed plan builds");

    // The three phases in order: modules, swift, ObjC.
    let kinds: Vec<String> = plan
        .phases
        .iter()
        .map(|p| p.kind.as_str().to_owned())
        .collect();
    assert_eq!(kinds, vec!["modules", "swift", "objc"], "the phase order");
    assert_eq!(plan.phases[0].actions.len(), 1, "the MyKitCore PCM action");
    assert_eq!(plan.phases[1].actions.len(), 1, "the swift module action");
    assert_eq!(plan.phases[2].actions.len(), 2, "the two ObjC TUs");

    // The swift action emits the generated ObjC interface header.
    let swift = plan.swift().expect("the swift module action");
    assert_eq!(swift.id().as_str(), "swiftc:MyKit");
    let argv = swift.argv().join("\u{1f}");
    assert!(
        swift.argv().iter().any(|a| a == "-emit-objc-header"),
        "the swift compile emits the interface header: {argv}"
    );
    assert!(
        swift
            .argv()
            .windows(2)
            .any(|w| w[0] == "-emit-objc-header-path" && w[1] == "build/MyKit/MyKit-Swift.h"),
        "the header rides its deterministic path: {argv}"
    );
    // The generated header is a DECLARED action output.
    assert_eq!(
        swift.objc_header_path(),
        Some("build/MyKit/MyKit-Swift.h"),
        "the -Swift.h is a declared swift action output"
    );
    assert_eq!(
        plan.objc_header.as_ref().map(|h| h.path.as_str()),
        Some("build/MyKit/MyKit-Swift.h"),
        "the plan carries the header artifact"
    );

    // Clang modules for Swift first: the swift action carries the PCM
    // action as a graph dep, and the PCM action sits in the phase before.
    let deps: Vec<&str> = swift
        .deps()
        .iter()
        .map(hbr_graph::ActionId::as_str)
        .collect();
    assert!(
        deps.contains(&"module:MyKitCore"),
        "the swift module depends on the clang PCM build: {deps:?}"
    );

    // The ObjC TU that includes the header depends on the swift action and
    // loads the header directory; the TU that does not include it carries
    // neither.
    assert_eq!(plan.clang_units().len(), 2, "the two ObjC TUs");
    for action in plan.clang_units() {
        let deps: Vec<&str> = action
            .deps()
            .iter()
            .map(hbr_graph::ActionId::as_str)
            .collect();
        let includes = action.id().as_str().contains("ObjcUser");
        let argv = action.argv().join("\u{1f}");
        assert_eq!(
            deps.contains(&"swiftc:MyKit"),
            includes,
            "only the including TU carries the swift dep: {deps:?}"
        );
        assert_eq!(
            action
                .argv()
                .windows(2)
                .any(|w| w[0] == "-I" && w[1] == "build/MyKit"),
            includes,
            "only the including TU loads the header dir: {argv}"
        );
    }

    // The flattened action list reflects the phase order.
    let flat = plan.actions();
    let swift_pos = flat
        .iter()
        .position(|a| a.id().as_str() == "swiftc:MyKit")
        .expect("swift action");
    let user_pos = flat
        .iter()
        .position(|a| a.id().as_str() == "clang:Sources/MyKit/ObjcUser.m")
        .expect("including TU");
    let core_pos = flat
        .iter()
        .position(|a| a.id().as_str() == "module:MyKitCore")
        .expect("PCM action");
    assert!(core_pos < swift_pos && swift_pos < user_pos, "phase order");
}

/// A3: "A -Swift.h change invalidates exactly the `ObjC` TUs that include
/// it." — the including TU's key carries the swift action's key (and the
/// regenerated header's digest rides the .d re-plan loop): a swift source
/// edit moves the swift action key, which moves exactly the including TU's
/// key; the non-including TU keeps its key. The unit-level mechanism is
/// [`SwiftHeaderInput`]: a different swift key under the same TU moves it,
/// and the same key under a TU without the input changes nothing.
#[test]
fn a3_a_swift_h_change_invalidates_exactly_the_objc_tus_that_include_it() {
    let root = common::scratch("a3-invalidate");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let target = mixed_target();
    let keys = |config: &CompileConfig| -> BTreeMap<String, String> {
        let plan = mixed_target_plan(config, &target, Some(&graph)).expect("the mixed plan builds");
        plan.actions()
            .iter()
            .map(|a| (a.id().as_str().to_owned(), a.key().to_string()))
            .collect()
    };

    let before = keys(&config);
    // A swift source edit regenerates the -Swift.h.
    exec::put(&root, "Sources/MyKit/MyKit.swift", "public let kit = 2\n");
    let after = keys(&config);
    assert_ne!(
        before["clang:Sources/MyKit/ObjcUser.m"], after["clang:Sources/MyKit/ObjcUser.m"],
        "the including TU's key moves with the regenerated header"
    );
    assert_eq!(
        before["clang:Sources/MyKit/PlainObjc.m"], after["clang:Sources/MyKit/PlainObjc.m"],
        "the non-including TU's key does not move"
    );
    assert_ne!(
        before["swiftc:MyKit"], after["swiftc:MyKit"],
        "the swift edit moves the swift module's own key"
    );

    // The unit-level mechanism: the header input's key rides the TU key.
    let unit_key = |text: &str| {
        ActionKey::of(
            &KeyBuilder::new(Domain::Swiftc)
                .args([ArgToken::lit(text)])
                .build(),
        )
    };
    let tu = |header_key: ActionKey| {
        clang_action(
            &config,
            &hbr_compile::ClangUnit {
                module_name: "MyKit".to_owned(),
                source: "Sources/MyKit/ObjcUser.m".to_owned(),
                headers: Vec::new(),
                settings: BTreeMap::new(),
                pch: None,
                out_object: "build/MyKit/ObjcUser.o".to_owned(),
                dep_file: "build/MyKit/ObjcUser.d".to_owned(),
                platform: "macos".to_owned(),
                min_os: "13.0".to_owned(),
                modules: Vec::new(),
                swift_header: Some(SwiftHeaderInput {
                    path: "build/MyKit/MyKit-Swift.h".to_owned(),
                    key: header_key,
                    module: "MyKit".to_owned(),
                }),
                overlay: None,
            },
        )
        .expect("the TU builds")
        .key()
        .to_string()
    };
    let with_a = tu(unit_key("swift-key-a"));
    let with_b = tu(unit_key("swift-key-b"));
    assert_ne!(with_a, with_b, "a changed -Swift.h action key moves the TU");
    let plain = |swift_header: Option<SwiftHeaderInput>| {
        clang_action(
            &config,
            &hbr_compile::ClangUnit {
                module_name: "MyKit".to_owned(),
                source: "Sources/MyKit/ObjcUser.m".to_owned(),
                headers: Vec::new(),
                settings: BTreeMap::new(),
                pch: None,
                out_object: "build/MyKit/ObjcUser.o".to_owned(),
                dep_file: "build/MyKit/ObjcUser.d".to_owned(),
                platform: "macos".to_owned(),
                min_os: "13.0".to_owned(),
                modules: Vec::new(),
                swift_header,
                overlay: None,
            },
        )
        .expect("the plain TU builds")
        .key()
        .to_string()
    };
    assert_ne!(
        plain(None),
        tu(unit_key("swift-key-a")),
        "the header input is part of the TU identity, not decoration"
    );
    assert_ne!(
        plain(None),
        with_b,
        "the mechanism moves exactly the TUs that carry the input"
    );
}

/// The bridging header (HM-43 Scope line 1): the swift compile loads it
/// through `-import-objc-header`, its digest rides the swift module's key
/// inputs (a bridging-header edit moves the swift key), and a target
/// without swift sources refuses the bridging header fail-closed
/// (`HBR-0619`), as does a non-`.h` bridging header (`HBR-0609`).
#[test]
fn the_bridging_header_is_a_swift_module_key_input_and_refuses_without_swift() {
    let root = common::scratch("a-bridging");
    fixture(&root);
    exec::put(
        &root,
        "Sources/MyKit/Bridging-Header.h",
        "#import <Foundation/Foundation.h>\n",
    );
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let unit = || SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "MyKit".to_owned(),
        sources: vec!["Sources/MyKit/MyKit.swift".to_owned()],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: BTreeMap::from([(
            "SWIFT_OBJC_BRIDGING_HEADER".to_owned(),
            "Sources/MyKit/Bridging-Header.h".to_owned(),
        )]),
        parse_as_library: true,
        num_threads: None,
        module_inputs: Vec::new(),
        bridging_header: Some("Sources/MyKit/Bridging-Header.h".to_owned()),
        overlay: None,
        macro_plugins: Vec::new(),
    };
    let action = swiftc_action(&config, &unit()).expect("the swift unit builds");
    let argv = action.argv().join("\u{1f}");
    assert!(
        action.argv().iter().any(|a| a == "-import-objc-header")
            && action
                .argv()
                .iter()
                .any(|a| a == "Sources/MyKit/Bridging-Header.h"),
        "the swift compile loads the bridging header: {argv}"
    );
    let before = action.key().to_string();
    exec::put(
        &root,
        "Sources/MyKit/Bridging-Header.h",
        "#import <UIKit/UIKit.h>\n",
    );
    let after = swiftc_action(&config, &unit())
        .expect("the swift unit rebuilds")
        .key()
        .to_string();
    assert_ne!(
        before, after,
        "the bridging header digest rides the swift module's key"
    );

    // Fail closed: a bridging header without swift sources, and a
    // non-.h bridging header.
    let objc_only = Target::new(
        "PlainKit",
        Product::Framework,
        vec!["Sources/MyKit/PlainObjc.m".to_owned()],
    )
    .with_settings(BTreeMap::from([(
        "SWIFT_OBJC_BRIDGING_HEADER".to_owned(),
        "Sources/MyKit/Bridging-Header.h".to_owned(),
    )]));
    let error = mixed_target_plan(&config, &objc_only, None).expect_err("no swift sources");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0619");

    let bad_extension = Target::new(
        "WeirdKit",
        Product::Framework,
        vec!["Sources/MyKit/MyKit.swift".to_owned()],
    )
    .with_settings(BTreeMap::from([(
        "SWIFT_OBJC_BRIDGING_HEADER".to_owned(),
        "Sources/MyKit/MyKit.swift".to_owned(),
    )]));
    let error = mixed_target_plan(&config, &bad_extension, None).expect_err("not a header");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0609");
}

/// T1: the identifier modifier sanitizes module names deterministically:
/// invalid characters become `_`, a leading digit is prefixed with `_`,
/// and a valid identifier passes through unchanged.
#[test]
fn module_names_sanitize_via_the_identifier_modifier() {
    assert_eq!(sanitize_module_name("MyKit"), "MyKit");
    assert_eq!(sanitize_module_name("My-Kit"), "My_Kit");
    assert_eq!(sanitize_module_name("10Percent"), "_10Percent");
    assert_eq!(sanitize_module_name("my kit.swift"), "my_kit_swift");
    assert_eq!(sanitize_module_name(""), "_");
}

/// A2: "Framework headers resolve through a VFS overlay without copying;
/// the overlay is deterministic and root-independent." — T1: the rendered
/// overlay is a pure function of the header list (identical bytes across
/// plans and across checkout ROOTS), carries no absolute path, classifies
/// `PrivateHeaders/` under `PrivateHeaders/`, maps the module map under
/// `Modules/`, and points every `external-contents` at the repo header
/// (no copy target exists anywhere in the plan). T2: the consuming compiles
/// load it (`-ivfsoverlay` / `-vfsoverlay` plus the framework search dir)
/// and the action writes the exact bytes before the tool runs.
#[test]
fn a2_framework_headers_resolve_through_a_deterministic_root_independent_vfs_overlay() {
    let root = common::scratch("b2-overlay");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let plan = mixed_target_plan(&config, &mixed_target(), None).expect("the mixed plan builds");
    let overlay = plan.overlay.as_ref().expect("the framework overlay");

    // Deterministic: a second plan over the same inputs renders the same
    // bytes; a DIFFERENT checkout root renders byte-identical bytes too.
    let second = mixed_target_plan(&config, &mixed_target(), None).expect("the plan rebuilds");
    assert_eq!(
        overlay.content,
        second.overlay.as_ref().expect("the overlay again").content,
        "the overlay is a pure function of its inputs"
    );
    let other_root = common::scratch("b2-overlay-other-root");
    fixture(&other_root);
    let other_config = common::config(&other_root, Arc::new(FakeDriver::new(Vec::new())));
    let other =
        mixed_target_plan(&other_config, &mixed_target(), None).expect("the plan at another root");
    assert_eq!(
        overlay.content,
        other.overlay.as_ref().expect("the other overlay").content,
        "the overlay is root-independent"
    );

    // Root-independence and honesty in the bytes: no absolute path, no
    // checkout root fragment, only relative external-contents.
    assert!(
        !overlay.content.contains("hbr-compile-"),
        "no scratch fragment"
    );
    assert!(
        !overlay
            .content
            .lines()
            .any(|line| line.contains("\": \"/") || line.contains(": /")),
        "no absolute path inside the overlay: {}",
        overlay.content
    );

    assert_overlay_shape_and_flags(&plan, &overlay.content);

    // The action writes the exact overlay bytes before the tool runs.
    drive_overlay_write(&root, &mixed_target(), overlay);
}

/// The overlay tree shape, the no-copy property and the real flags: the
/// T2 assertions over the plan and the overlay bytes.
fn assert_overlay_shape_and_flags(plan: &hbr_compile::MixedTargetPlan, content: &str) {
    let parsed: serde_json::Value =
        serde_json::from_str(content).expect("the overlay is valid JSON");
    let root_entry = &parsed["roots"][0];
    assert_eq!(root_entry["name"], "MyKit.framework");
    assert_eq!(root_entry["type"], "directory");
    let dirs = root_entry["contents"].as_array().expect("contents");
    let names: Vec<&str> = dirs
        .iter()
        .map(|d| d["name"].as_str().expect("dir name"))
        .collect();
    assert_eq!(
        names,
        vec!["Headers", "Modules", "PrivateHeaders"],
        "sorted dirs"
    );
    let public = &dirs
        .iter()
        .find(|d| d["name"] == "Headers")
        .expect("public")["contents"];
    assert_eq!(
        public[0]["external-contents"], "../../Sources/MyKit/Headers/MyKit.h",
        "the public header maps to its repo path"
    );
    assert_eq!(public[0]["use-external-name"], false);
    let private = &dirs
        .iter()
        .find(|d| d["name"] == "PrivateHeaders")
        .expect("private")["contents"];
    assert_eq!(
        private[0]["external-contents"], "../../Sources/MyKit/PrivateHeaders/Secret.h",
        "the private header maps to its repo path"
    );
    let modules = &dirs
        .iter()
        .find(|d| d["name"] == "Modules")
        .expect("modules")["contents"];
    assert_eq!(modules[0]["name"], "module.modulemap");
    assert_eq!(
        modules[0]["external-contents"], "../../Sources/MyKit/Headers/module.modulemap",
        "the module map maps to its repo path"
    );

    // No copy actions: the plan's outputs are objects and the interface
    // only — nothing writes under a Headers/ tree.
    for object in &plan.objects {
        assert!(
            !object.path.contains("Headers/"),
            "framework headers are never copied: {}",
            object.path
        );
    }

    // T2: the consuming compiles load the overlay through the real flags —
    // clang `-ivfsoverlay` + `-F`, swiftc `-vfsoverlay` + `-F`.
    for tu in plan.clang_units() {
        assert!(
            tu.argv()
                .windows(2)
                .any(|w| w[0] == "-ivfsoverlay" && w[1] == "build/MyKit/vfs.overlay.yaml"),
            "the TU loads the overlay: {:?}",
            tu.argv()
        );
        assert!(
            tu.argv().iter().any(|a| a == "-Fbuild/MyKit"),
            "the framework search dir rides -F: {:?}",
            tu.argv()
        );
    }
    let swift = plan.swift().expect("the swift action");
    assert!(
        swift
            .argv()
            .windows(2)
            .any(|w| w[0] == "-vfsoverlay" && w[1] == "build/MyKit/vfs.overlay.yaml"),
        "the swift compile loads the overlay: {:?}",
        swift.argv()
    );
}

/// The A2 run-half drive: the TU compile runs through the scripted fake
/// riding the config (the §5.4 seam the action carries), which produces
/// the object; the overlay file exists afterwards byte-for-byte.
fn drive_overlay_write(
    root: &std::path::Path,
    target: &Target,
    overlay: &hbr_compile::OverlayFile,
) {
    let scripted = Arc::new(FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(&["clang"], hbr_exec::ToolResponse::default())
            .creates("build/MyKit/Sources/MyKit/ObjcUser.o", "pretend object\n"),
    ]));
    let run_config = common::config(root, scripted);
    let run_plan = mixed_target_plan(&run_config, target, None).expect("the plan rebuilds");
    let tu = &run_plan.clang_units()[0];
    tu.run(&exec::exec_ctx(root)).expect("the TU runs");
    let written =
        std::fs::read_to_string(root.join(&overlay.path)).expect("the overlay file is written");
    assert_eq!(written, overlay.content, "the written overlay bytes");
}

/// A4: "C++ interop flags propagate across module boundaries per Swift's
/// rules (golden argv)." — `SWIFT_OBJC_INTEROP_MODE=objcxx` rides
/// `-cxx-interoperability-mode=default`, the target's
/// `CLANG_CXX_LANGUAGE_STANDARD` propagates through `-Xcc -std=` so the
/// swift importer parses C++ with the SAME standard the Objective-C++ TUs
/// compile with (`-std=gnu++20` on both sides of the boundary — the golden pins
/// both normalized argvs), `objc` (and absence) add no flag, and an
/// unknown mode fails closed with `HBR-0612`.
#[test]
fn a4_cxx_interop_flags_propagate_across_module_boundaries_per_swifts_rules() {
    let root = common::scratch("c4-interop");
    fixture(&root);
    exec::put(
        &root,
        "Sources/MyKit/ObjcxxUser.mm",
        "#import \"MyKit-Swift.h\"\nint cxx_user(void) { return 3; }\n",
    );
    let target = Target::new(
        "MyKit",
        Product::Framework,
        vec![
            "Sources/MyKit/ObjcUser.m".to_owned(),
            "Sources/MyKit/ObjcxxUser.mm".to_owned(),
            "Sources/MyKit/MyKit.swift".to_owned(),
        ],
    )
    .with_settings(BTreeMap::from([
        ("SWIFT_OBJC_INTEROP_MODE".to_owned(), "objcxx".to_owned()),
        (
            "CLANG_CXX_LANGUAGE_STANDARD".to_owned(),
            "gnu++20".to_owned(),
        ),
    ]));
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let plan = mixed_target_plan(&config, &target, None).expect("the mixed plan builds");

    let golden = |plan: &hbr_compile::MixedTargetPlan| {
        let swift = plan.swift().expect("the swift action");
        let cxx_tu = plan
            .clang_units()
            .iter()
            .find(|tu| tu.id().as_str().contains("ObjcxxUser"))
            .expect("the ObjC++ TU");
        serde_json::json!({
            "swiftc": swift.normalized_argv(),
            "objcxx_tu": cxx_tu.normalized_argv(),
        })
    };

    // The propagation itself, asserted on the executed argvs.
    let swift = plan.swift().expect("the swift action");
    let argv = swift.argv().join("\u{1f}");
    assert!(
        swift
            .argv()
            .iter()
            .any(|a| a == "-cxx-interoperability-mode=default"),
        "the C++ interop mode rides the swiftc argv: {argv}"
    );
    assert!(
        swift
            .argv()
            .windows(2)
            .any(|w| w[0] == "-Xcc" && w[1] == "-std=gnu++20"),
        "the clang standard propagates through -Xcc -std: {argv}"
    );
    let cxx_tu = plan
        .clang_units()
        .iter()
        .find(|tu| tu.id().as_str().contains("ObjcxxUser"))
        .expect("the ObjC++ TU");
    assert!(
        cxx_tu.argv().iter().any(|a| a == "-std=gnu++20"),
        "the ObjC++ TU compiles with the same standard: {:?}",
        cxx_tu.argv()
    );

    // The golden (root-erased normalized argvs; refresh with
    // HBR_UPDATE_GOLDENS=1).
    let rendered = format!("{}\n", golden(&plan));
    let golden_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm43_cxx_interop_argv.json");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden_path.parent().expect("golden dir parent"))
            .expect("golden dir");
        std::fs::write(&golden_path, &rendered).expect("golden file is writable");
        return;
    }
    let stored = std::fs::read_to_string(&golden_path)
        .expect("golden file exists; refresh with HBR_UPDATE_GOLDENS=1");
    assert_eq!(rendered, stored, "the interop argv must be golden-stable");
}

/// The `objc` mode (and absence) ride NO interop flag, and an unknown mode
/// fails closed with `HBR-0612` (§1 non-goals: never silently skip).
#[test]
fn cxx_interop_modes_fail_closed_and_default_to_silent_objc() {
    let root = common::scratch("c4-objc");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let target = |mode: Option<&str>| {
        let mut settings = BTreeMap::new();
        if let Some(mode) = mode {
            settings.insert("SWIFT_OBJC_INTEROP_MODE".to_owned(), mode.to_owned());
        }
        Target::new(
            "MyKit",
            Product::Framework,
            vec!["Sources/MyKit/MyKit.swift".to_owned()],
        )
        .with_settings(settings)
    };
    for mode in [None, Some("objc")] {
        let plan = mixed_target_plan(&config, &target(mode), None).expect("the plan builds");
        let swift = plan.swift().expect("the swift action");
        assert!(
            !swift
                .argv()
                .iter()
                .any(|a| a.starts_with("-cxx-interoperability-mode")),
            "mode {mode:?} carries no interop flag: {:?}",
            swift.argv()
        );
    }
    let error = mixed_target_plan(&config, &target(Some("objc99")), None)
        .expect_err("an unknown interop mode fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0612");
}
