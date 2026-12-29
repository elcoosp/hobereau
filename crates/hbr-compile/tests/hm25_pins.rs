//! HM-25 pin tests (milestones/HM-25.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, on the real seams — the
//! per-module swiftc factory over the [`hbr_fixtures::FakeDriver`] script
//! (T2), the settings-driven synthesis, and the graph scheduler for the
//! fake-tool invalidation run.
//!
//! Plan pins (milestones/HM-25.md, Acceptance pins):
//! - A1: "A one-source edit re-runs exactly the owning module's compile
//!   action and nothing in unrelated modules (fake-tool test)."
//! - A2: "The output-file-map is byte-stable and key-relevant values
//!   contain tokens, not absolute paths."
//! - A3: "Outputs contain no checkout-root substring (scan)."
//! - A4: "Swift 6 language mode and strict-concurrency flags derive from
//!   the model with tools-version defaults."

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    ModuleProduct, SwiftCompilePlan, SwiftUnit, output_file_map, parse_as_library,
    swift_compile_argv, swiftc_action,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_graph::{Action as _, ActionGraph, CacheProvider, CasCache, RunReport, Scheduler};
use hbr_model::{Platform, Product, Target};

/// The two-module fixture: `app` carries two sources, `util` one — the A1
/// invalidation target and its unrelated control.
fn fixture(root: &Path) {
    exec::put(root, "Sources/App/First.swift", "let first = 1\n");
    exec::put(root, "Sources/App/Second.swift", "let second = 2\n");
    exec::put(root, "Sources/Util/Util.swift", "let util = 3\n");
}

/// One per-module swift unit for `module_name` over `sources`.
fn unit(module_name: &str, sources: &[&str], settings: BTreeMap<String, String>) -> SwiftUnit {
    SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: module_name.to_owned(),
        sources: sources.iter().map(|s| (*s).to_owned()).collect(),
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings,
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        bridging_header: None,
        macro_plugins: Vec::new(),
        overlay: None,
    }
}

/// The app/util module units with the given app-source bodies.
fn modules() -> Vec<SwiftUnit> {
    vec![
        unit(
            "App",
            &["Sources/App/First.swift", "Sources/App/Second.swift"],
            BTreeMap::new(),
        ),
        unit("Util", &["Sources/Util/Util.swift"], BTreeMap::new()),
    ]
}

/// The fake swiftc: one step per module (matched by the synthesized argv
/// through the output-file-map path — the script pins the factory's own
/// synthesis), creating every object and the module interface the real
/// tool would write per the output-file-map.
fn swift_script(root: &Path, units: &[SwiftUnit]) -> FakeDriver {
    let mut steps = Vec::new();
    for swift_unit in units {
        let module_dir = format!("build/{}", swift_unit.module_name);
        let argv = swift_compile_argv(
            root,
            None,
            SwiftCompilePlan {
                module_name: &swift_unit.module_name,
                module_dir: &module_dir,
                sources: &swift_unit.sources,
                triple: &format!("arm64-apple-macos{}", swift_unit.min_os),
                min_os: &swift_unit.min_os,
                settings: &swift_unit.settings,
                toolchain_fingerprint: "compile-test-toolchain",
                parse_as_library: swift_unit.parse_as_library,
                num_threads: swift_unit.num_threads,
                jobs: None,
                explicit_modules: false,

                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            },
        )
        .expect("the unit's argv synthesizes");
        let end = argv
            .iter()
            .position(|element| element == "-output-file-map")
            .expect("-output-file-map is synthesized")
            + 2;
        let pattern: Vec<&str> = argv[..end].iter().map(String::as_str).collect();
        let mut step = ScriptStep::new(&pattern, ToolResponse::plain(0, Vec::new(), Vec::new()));
        for source in &swift_unit.sources {
            let object_stem = source.trim_end_matches(".swift");
            step = step.creates(
                root.join(format!(
                    "build/{}/{}.o",
                    swift_unit.module_name, object_stem
                )),
                macho_object(source.as_bytes()).expect("payload fits"),
            );
        }
        step = step.creates(
            root.join(format!(
                "build/{}/{}.swiftmodule",
                swift_unit.module_name, swift_unit.module_name
            )),
            format!("{} interface", swift_unit.module_name).into_bytes(),
        );
        steps.push(step);
    }
    FakeDriver::new(steps)
}

/// HM-25 A1: "A one-source edit re-runs exactly the owning module's compile
/// action and nothing in unrelated modules (fake-tool test)."
///
/// Fake-tool run through the real graph scheduler: the first build runs
/// both module actions, the one-source edit moves exactly the owning
/// module's key, and the second build re-runs exactly that action while the
/// unrelated module short-circuits on the cache.
#[test]
fn a1_one_source_edit_reruns_exactly_the_owning_modules_compile_action() {
    let root = common::scratch("a1");
    fixture(&root);
    let units = modules();
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(swift_script(&root, &units));
    let config = common::config(&root, Arc::clone(&driver));

    let key_of = |units: &[SwiftUnit]| -> BTreeMap<String, String> {
        units
            .iter()
            .map(|unit| {
                let action = swiftc_action(&config, unit).expect("module unit plans");
                (action.id().as_str().to_owned(), action.key().to_string())
            })
            .collect()
    };
    let before = key_of(&units);

    // The one-source edit: only the owning module's key moves.
    exec::put(&root, "Sources/App/First.swift", "let first = 41\n");
    let after = key_of(&units);
    assert_ne!(
        before["swiftc:App"], after["swiftc:App"],
        "a one-source edit moves the owning module's key (A1)"
    );
    assert_eq!(
        before["swiftc:Util"], after["swiftc:Util"],
        "an unrelated module keeps its key (A1)"
    );

    // Fake-tool proof through the scheduler: the second build re-runs
    // exactly the owning module's action.
    exec::put(&root, "Sources/App/First.swift", "let first = 1\n");
    let first_units = modules();
    let first_actions: Vec<Arc<dyn hbr_graph::Action>> = first_units
        .iter()
        .map(|unit| {
            Arc::new(swiftc_action(&config, unit).expect("module unit plans"))
                as Arc<dyn hbr_graph::Action>
        })
        .collect();
    let first = schedule(&root, &first_actions);
    assert_eq!(
        (first.ran, first.cached),
        (2, 0),
        "the first build runs both module actions"
    );

    exec::put(&root, "Sources/App/First.swift", "let first = 41\n");
    let second_actions: Vec<Arc<dyn hbr_graph::Action>> = units
        .iter()
        .map(|unit| {
            Arc::new(swiftc_action(&config, unit).expect("module unit plans"))
                as Arc<dyn hbr_graph::Action>
        })
        .collect();
    let second = schedule(&root, &second_actions);
    assert_eq!(
        (second.ran, second.cached),
        (1, 1),
        "exactly the owning module's action re-runs and nothing else (A1)"
    );
}

/// HM-25 A2: "The output-file-map is byte-stable and key-relevant values
/// contain tokens, not absolute paths."
///
/// The map is a pure function of the module and its sources: identical at
/// two checkout roots, byte-for-byte, and every value is a repo-relative
/// token (no leading `/`, no checkout root). The key's normalized argv
/// carries the same hygiene: the checkout path appears nowhere.
#[test]
fn a2_output_file_map_is_byte_stable_and_key_relevant_values_contain_tokens() {
    let root_a = common::scratch("a2-a");
    let root_b = common::scratch("a2-b");
    fixture(&root_a);
    fixture(&root_b);
    let sources = vec![
        "Sources/App/First.swift".to_owned(),
        "Sources/App/Second.swift".to_owned(),
    ];
    let map_a = output_file_map("App", &sources, Some("App"));
    let map_b = output_file_map("App", &sources, Some("App"));
    assert_eq!(
        map_a, map_b,
        "the output-file-map is byte-stable across checkout roots (A2)"
    );

    // Every value is a repo-relative token, never an absolute path.
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&map_a).expect("the map is valid JSON");
    for (source, entry) in &map {
        assert!(source.starts_with("Sources/"), "keys are repo-relative");
        let object = entry
            .get("object")
            .and_then(serde_json::Value::as_str)
            .expect("object entry");
        assert!(
            !object.starts_with('/') && !object.contains(&root_a.display().to_string()),
            "map values are tokens, not absolute paths (A2): {object}"
        );
    }

    // The key's normalized argv carries tokens everywhere: the checkout
    // path appears nowhere, prefix-map flags included (the map flags
    // rewrite the root to @repo).
    let config = common::config(&root_a, Arc::new(FakeDriver::new(Vec::new())));
    let action = swiftc_action(
        &config,
        &unit("App", &["Sources/App/First.swift"], BTreeMap::new()),
    )
    .expect("module unit plans");
    let root_text = root_a.to_str().expect("utf-8 root");
    for element in action.normalized_argv() {
        assert!(
            !element.contains(root_text),
            "the normalized argv has no checkout path (A2): {element}"
        );
    }
    // The output-file-map reference in the key is a token, not the
    // root-absolute path the executed argv carries.
    assert!(
        action
            .normalized_argv()
            .iter()
            .any(|element| element.contains("@repo")),
        "key-relevant argv values are tokens (A2)"
    );
}

/// HM-25 A3: "Outputs contain no checkout-root substring (scan)."
///
/// The scan walks every artifact the synthesis and the run produce — the
/// executed argv (outside the two prefix-map flags), the output-file-map
/// content, the module-cache redirect and every declared output file the
/// fake tool wrote — and asserts none carries the checkout root.
#[test]
fn a3_outputs_contain_no_checkout_root_substring() {
    let root = common::scratch("a3");
    fixture(&root);
    let units = modules();
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(swift_script(&root, &units));
    let config = common::config(&root, Arc::clone(&driver));
    let actions: Vec<hbr_compile::SwiftcAction> = units
        .iter()
        .map(|unit| swiftc_action(&config, unit).expect("module unit plans"))
        .collect();
    let ctx = exec::exec_ctx(&root);
    for action in &actions {
        let output = action.run(&ctx).expect("fake swiftc run succeeds");
        let product =
            ModuleProduct::decode(&output.payload).expect("the payload is a module product");
        assert!(
            !product.entries().is_empty(),
            "the run carries its products"
        );

        let root_text = root.to_str().expect("utf-8 root");
        // swiftc's driver takes each prefix map as a flag plus a value
        // argument (`-file-prefix-map old=new`): the value rides with
        // its flag.
        let prefix_map_flag =
            |element: &str| matches!(element, "-file-prefix-map" | "-debug-prefix-map");
        let argv = action.argv();
        for (index, element) in argv.iter().enumerate() {
            let maps_value = index > 0 && prefix_map_flag(argv[index - 1].as_str());
            if prefix_map_flag(element.as_str()) || maps_value {
                continue;
            }
            assert!(
                !element.contains(root_text),
                "the executed argv carries no checkout root outside the prefix maps (A3): {element}"
            );
        }
        let map_content = std::fs::read_to_string(action.map_path()).expect("map written");
        assert_eq!(
            map_content,
            action.map_content(),
            "the written map is the synthesized content"
        );
        assert!(
            !map_content.contains(root_text),
            "the output-file-map carries no checkout root (A3)"
        );
        // Every declared output file, bytes included (the scan).
        for (path, bytes) in product.entries() {
            let on_disk = std::fs::read(root.join(path)).expect("output on disk");
            assert_eq!(&on_disk, bytes, "the bundle entry matches the disk file");
            let text = String::from_utf8_lossy(&on_disk);
            assert!(
                !text.contains(root_text),
                "output {path} carries no checkout-root substring (A3)"
            );
        }
    }
}

/// HM-25 A4: "Swift 6 language mode and strict-concurrency flags derive
/// from the model with tools-version defaults."
///
/// `SWIFT_VERSION` (which the `SwiftPM` lowering derives from the tools
/// version) selects the language mode; strict concurrency rides the
/// `SWIFT_STRICT_CONCURRENCY` setting, defaulting to `complete` in Swift 6
/// mode and staying unset in Swift 5 mode; an unknown value fails closed.
#[test]
fn a4_swift_6_language_mode_and_strict_concurrency_flags_derive_from_the_model() {
    let root = Path::new("/hbr-a4-root");
    let settings_of = |settings: &[(&str, &str)]| -> BTreeMap<String, String> {
        settings
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    };
    let argv_with = |settings: &[(&str, &str)]| {
        swift_compile_argv(
            root,
            None,
            SwiftCompilePlan {
                module_name: "App",
                module_dir: "build/App",
                triple: "arm64-apple-macos13.0",
                sources: &["Sources/App/main.swift".to_owned()],
                min_os: "13.0",
                settings: &settings_of(settings),
                toolchain_fingerprint: "fp",
                parse_as_library: false,
                num_threads: None,
                jobs: None,
                explicit_modules: false,

                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            },
        )
        .expect("the settings synthesize")
    };
    let has = |argv: &[String], needle: &str| argv.iter().any(|a| a == needle);
    let contains = |argv: &[String], needle: &str| argv.iter().any(|a| a.contains(needle));

    // Swift 6 mode: the model's SWIFT_VERSION=6.0 (the tools-version
    // default of a 6.0 package) derives -swift-version 6, and strict
    // concurrency completes.
    let argv = argv_with(&[("SWIFT_VERSION", "6.0")]);
    assert!(
        has(&argv, "-swift-version") && contains(&argv, "6"),
        "A4: swift 6 mode"
    );
    assert!(
        contains(&argv, "-strict-concurrency=complete"),
        "strict concurrency defaults to complete in swift 6 mode (A4)"
    );

    // Swift 5 mode: the explicit setting wins; strict concurrency comes
    // from the model, not the default.
    let argv = argv_with(&[
        ("SWIFT_VERSION", "5.0"),
        ("SWIFT_STRICT_CONCURRENCY", "targeted"),
    ]);
    assert!(
        contains(&argv, "-swift-version 5")
            || (has(&argv, "-swift-version") && contains(&argv, "5"))
    );
    assert!(
        contains(&argv, "-strict-concurrency=targeted"),
        "the model's strict concurrency setting rides the argv (A4)"
    );

    // No settings at all: the compiler's tools-version default (mode 5),
    // no strict-concurrency flag.
    let argv = argv_with(&[]);
    assert!(
        has(&argv, "-swift-version"),
        "the language mode is always recorded (A4)"
    );
    assert!(
        !contains(&argv, "-strict-concurrency"),
        "swift 5 mode carries no strict-concurrency flag by default (A4)"
    );

    // Unknown values fail closed (§1 non-goals; HBR-0612).
    for (setting, value) in [
        ("SWIFT_VERSION", "3.0"),
        ("SWIFT_VERSION", "banana"),
        ("SWIFT_STRICT_CONCURRENCY", "extreme"),
        ("SWIFT_COMPILATION_MODE", "warp"),
        ("SWIFT_OPTIMIZATION_LEVEL", "-Oinvalid"),
    ] {
        let error = swift_compile_argv(
            root,
            None,
            SwiftCompilePlan {
                module_name: "App",
                module_dir: "build/App",
                triple: "arm64-apple-macos13.0",
                sources: &["Sources/App/main.swift".to_owned()],
                min_os: "13.0",
                settings: &BTreeMap::from([(setting.to_owned(), value.to_owned())]),
                toolchain_fingerprint: "fp",
                parse_as_library: false,
                num_threads: None,
                jobs: None,
                explicit_modules: false,

                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            },
        )
        .expect_err("unknown setting values fail closed");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0612",
            "{setting}={value} fails closed with the swift-setting diagnostic"
        );
    }
}

/// HM-25 scope (driver mode policy): batch mode for debug, WMO for
/// release; `-num-threads` synthesizes from the plan.
#[test]
fn scope_driver_mode_policy_and_num_threads() {
    let root = Path::new("/hbr-mode-root");
    let settings_of = |settings: &[(&str, &str)]| -> BTreeMap<String, String> {
        settings
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    };
    let argv_with = |settings: &[(&str, &str)], num_threads: Option<usize>| {
        swift_compile_argv(
            root,
            None,
            SwiftCompilePlan {
                module_name: "App",
                module_dir: "build/App",
                triple: "arm64-apple-macos13.0",
                sources: &["Sources/App/main.swift".to_owned()],
                min_os: "13.0",
                settings: &settings_of(settings),
                toolchain_fingerprint: "fp",
                parse_as_library: false,
                num_threads,
                jobs: None,

                explicit_modules: false,
                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            },
        )
        .expect("the settings synthesize")
    };
    let has = |argv: &[String], needle: &str| argv.iter().any(|a| a == needle);

    // Debug default (no settings or -Onone): batch mode.
    assert!(
        has(&argv_with(&[], None), "-enable-batch-mode"),
        "debug default rides batch mode"
    );
    assert!(
        has(
            &argv_with(&[("SWIFT_OPTIMIZATION_LEVEL", "-Onone")], None),
            "-enable-batch-mode"
        ),
        "-Onone rides batch mode"
    );
    // Release optimization: whole-module optimization.
    assert!(
        has(
            &argv_with(&[("SWIFT_OPTIMIZATION_LEVEL", "-O")], None),
            "-wmo"
        ),
        "-O rides WMO"
    );
    assert!(
        !has(
            &argv_with(&[("SWIFT_OPTIMIZATION_LEVEL", "-O")], None),
            "-enable-batch-mode"
        ),
        "release never mixes batch mode with WMO"
    );
    // The compilation mode setting overrides the optimization policy.
    assert!(
        has(
            &argv_with(
                &[
                    ("SWIFT_OPTIMIZATION_LEVEL", "-Onone"),
                    ("SWIFT_COMPILATION_MODE", "wholemodule"),
                ],
                None
            ),
            "-wmo"
        ),
        "SWIFT_COMPILATION_MODE overrides the debug default"
    );
    assert!(
        !has(
            &argv_with(
                &[
                    ("SWIFT_OPTIMIZATION_LEVEL", "-O"),
                    ("SWIFT_COMPILATION_MODE", "singlefile"),
                ],
                None
            ),
            "-wmo"
        ),
        "singlefile mode drops WMO"
    );
    // -num-threads synthesizes from the plan.
    let argv = argv_with(&[], Some(4));
    let position = argv
        .iter()
        .position(|a| a == "-num-threads")
        .expect("-num-threads is synthesized");
    assert_eq!(argv[position + 1], "4");
    assert!(
        !argv_with(&[], None).iter().any(|a| a == "-num-threads"),
        "no plan threads means no -num-threads flag"
    );
}

/// HM-25 scope (flag set): the factory synthesizes the scope's flag set —
/// `-module-name`, `-parse-as-library` (library products), `-target`,
/// `-sdk` (executed argv only; the key drops it, SDK identity rides the
/// fingerprint), `-F`/`-I`, `OTHER_SWIFT_FLAGS`, `-index-store-path`,
/// `-emit-objc-header`, both prefix maps, and the module-cache redirect.
#[test]
fn scope_flag_set_synthesis() {
    let root = common::scratch("flags");
    fixture(&root);
    let settings = BTreeMap::from([
        ("SWIFT_VERSION".to_owned(), "6.0".to_owned()),
        (
            "FRAMEWORK_SEARCH_PATHS".to_owned(),
            "Frameworks Vendor/Frameworks".to_owned(),
        ),
        ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
        (
            "OTHER_SWIFT_FLAGS".to_owned(),
            "-enable-library-evolution".to_owned(),
        ),
        (
            "SWIFT_OBJC_INTERFACE_HEADER_NAME".to_owned(),
            "App-Swift.h".to_owned(),
        ),
        ("COMPILER_INDEX_STORE_ENABLE".to_owned(), "YES".to_owned()),
    ]);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let mut action_unit = unit("App", &["Sources/App/First.swift"], settings);
    action_unit.parse_as_library = true;
    action_unit.num_threads = Some(2);
    let action = swiftc_action(&config, &action_unit).expect("module unit plans");
    let argv = action.argv();
    let has = |needle: &str| argv.iter().any(|a| a == needle);
    let contains = |needle: &str| argv.iter().any(|a| a.contains(needle));

    assert!(has("-module-name"), "-module-name is synthesized");
    assert!(contains("App"), "the module name rides -module-name");
    assert!(
        has("-parse-as-library"),
        "library products parse as library"
    );
    assert!(contains("arm64-apple-macos13.0"), "-target is synthesized");
    assert!(
        argv.iter().position(|a| a == "-sdk").is_none(),
        "no probed SDK means no -sdk flag"
    );
    assert!(contains("-FVendor/Frameworks"), "framework paths ride -F");
    assert!(contains("-Iinclude"), "include paths ride -I");
    assert!(
        has("-enable-library-evolution"),
        "OTHER_SWIFT_FLAGS ride verbatim"
    );
    assert!(has("-index-store-path"), "the index store synthesizes");
    assert!(has("-emit-objc-header"), "the objc interface header emits");
    assert!(contains("-emit-objc-header-path"), "the header path rides");
    assert!(has("-file-prefix-map"), "the file prefix map synthesizes");
    assert!(has("-debug-prefix-map"), "the debug prefix map synthesizes");
    assert!(
        has("-module-cache-path"),
        "the implicit module cache redirects"
    );
    assert!(
        argv.iter()
            .any(|a| a.contains("modcache/compile-test-toolchain")),
        "the module cache carries the toolchain fingerprint"
    );
    assert!(has("-output-file-map"), "the output-file-map rides");
    assert!(
        has("-num-threads"),
        "-num-threads synthesizes from the plan"
    );

    // An -sdk-carrying plan keys without the SDK path: SDK identity rides
    // the fingerprint (the key argv drops the -sdk pair), so the same
    // fingerprint keys identically with or without a probed root, and a
    // different fingerprint moves the key.
    let mut sdk_config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    sdk_config.sdk_root = Some(root.join("sdk"));
    let sdk_action = swiftc_action(&sdk_config, &action_unit).expect("sdk unit plans");
    assert!(
        sdk_action.argv().iter().any(|a| a == "-sdk"),
        "the executed argv carries -sdk"
    );
    assert!(
        !sdk_action
            .normalized_argv()
            .iter()
            .any(|a| a == "-sdk" || a.contains("sdk")),
        "the key argv drops the SDK path (the fingerprint carries SDK identity)"
    );
    let mut other_sdk_config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    other_sdk_config.sdk_root = Some(root.join("other-sdk"));
    other_sdk_config.sdk_fingerprint = Some("another-sdk".to_owned());
    let other_sdk_action =
        swiftc_action(&other_sdk_config, &action_unit).expect("other sdk unit plans");
    assert_ne!(
        action.key(),
        other_sdk_action.key(),
        "the SDK fingerprint is part of the key preimage"
    );
    assert_eq!(
        action.key(),
        sdk_action.key(),
        "the same SDK fingerprint keys identically with or without a probed root"
    );
}

/// HM-25 scope (library routing): `parse_as_library` maps the library
/// products onto the flag; executables compile without it.
#[test]
fn scope_parse_as_library_routes_the_products() {
    assert!(parse_as_library(Product::StaticLib));
    assert!(parse_as_library(Product::DynamicLib));
    assert!(parse_as_library(Product::Framework));
    assert!(!parse_as_library(Product::Application));
    assert!(!parse_as_library(Product::CommandLineTool));
    assert!(!parse_as_library(Product::TestBundle));
}

/// HM-25 scope (output-file-map kinds): the map carries object,
/// swiftmodule, swiftdeps, dependencies and diagnostics entries; the
/// swiftmodule rides the primary (first sorted) source only; every path is
/// deterministic.
#[test]
fn scope_output_file_map_covers_the_five_kinds_on_the_primary() {
    let sources = vec![
        "Sources/App/Second.swift".to_owned(),
        "Sources/App/First.swift".to_owned(),
    ];
    let map_text = output_file_map("App", &sources, Some("App"));
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&map_text).expect("valid JSON");
    let first = &map["Sources/App/First.swift"];
    for kind in [
        "object",
        "swiftmodule",
        "swiftdeps",
        "dependencies",
        "diagnostics",
    ] {
        assert!(
            first.get(kind).is_some(),
            "the primary source carries the {kind} entry"
        );
    }
    let second = &map["Sources/App/Second.swift"];
    assert!(
        second.get("swiftmodule").is_none(),
        "non-primary sources carry no swiftmodule entry"
    );
    assert!(second.get("object").is_some());
    assert!(second.get("swiftdeps").is_some());
    assert_eq!(
        first["swiftmodule"], "build/App/App.swiftmodule",
        "the module interface is deterministic"
    );
    assert_eq!(first["object"], "build/App/Sources/App/First.o");
    assert_eq!(first["swiftdeps"], "build/App/Sources/App/First.swiftdeps");
    assert_eq!(first["dependencies"], "build/App/Sources/App/First.d");
    assert_eq!(first["diagnostics"], "build/App/Sources/App/First.dia");
}

/// HM-25 scope (module product bundle): the module action's CAS payload is
/// the canonical bundle of its products — objects plus the interface —
/// byte-stable, decodable, and refusing truncated or empty payloads.
#[test]
fn scope_module_product_bundle_round_trips_and_fails_closed() {
    let mut product = ModuleProduct::new();
    product.push("build/App/Second.o", b"second".to_vec());
    product.push("build/App/App.swiftmodule", b"iface".to_vec());
    product.push("build/App/First.o", b"first".to_vec());
    let paths: Vec<&str> = product.entries().iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "build/App/App.swiftmodule",
            "build/App/First.o",
            "build/App/Second.o"
        ],
        "entries sort by path"
    );
    let encoded = product.encode();
    let decoded = ModuleProduct::decode(&encoded).expect("round trip");
    assert_eq!(decoded.entries(), product.entries());
    assert_eq!(
        decoded.entry("build/App/First.o"),
        Some(b"first".as_slice()),
        "per-object extraction works"
    );
    assert_eq!(decoded.entry("build/App/missing.o"), None);

    // Truncated and empty payloads fail closed (HBR-0613).
    for truncated in [
        Vec::new(),
        encoded[..encoded.len() - 1].to_vec(),
        encoded[..4].to_vec(),
    ] {
        let error =
            ModuleProduct::decode(&truncated).expect_err("a truncated payload never decodes");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0613",
            "a truncated module product fails closed"
        );
    }
}

/// HM-25 scope (payload through the run seam): a successful module run
/// carries the encoded bundle of the objects and the interface the fake
/// tool wrote.
#[test]
fn scope_run_payload_is_the_module_product_bundle() {
    let root = common::scratch("payload");
    fixture(&root);
    let units = modules();
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(swift_script(&root, &units));
    let config = common::config(&root, Arc::clone(&driver));
    let action = swiftc_action(&config, &units[0]).expect("module unit plans");
    let ctx = exec::exec_ctx(&root);
    let output = action.run(&ctx).expect("fake swiftc run succeeds");
    let product = ModuleProduct::decode(&output.payload).expect("the payload decodes");
    assert_eq!(
        product.entry("build/App/Sources/App/First.o"),
        Some(
            macho_object(b"Sources/App/First.swift")
                .expect("payload fits")
                .as_slice()
        ),
        "the object bytes ride the bundle"
    );
    assert_eq!(
        product.entry("build/App/App.swiftmodule"),
        Some("App interface".as_bytes()),
        "the interface rides the bundle"
    );
}

/// HM-25 scope (diagnostics): a failing swiftc run surfaces `HBR-0606`
/// with the parsed tool diagnostics (spans included) as related
/// diagnostics, reusing the HM-24 parser over swiftc's stderr shape.
#[test]
fn scope_failed_swiftc_runs_attach_parsed_diagnostics() {
    let root = common::scratch("fail-diag");
    exec::put(&root, "Sources/App/main.swift", "let x: Int = \"s\"\n");
    let script: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["swiftc"],
        ToolResponse::plain(
            1,
            Vec::new(),
            b"Sources/App/main.swift:1:15: error: cannot convert value of type 'String' to specified type 'Int'\n".to_vec(),
        ),
    )]));
    let config = common::config(&root, Arc::clone(&script));
    let action = swiftc_action(
        &config,
        &unit("App", &["Sources/App/main.swift"], BTreeMap::new()),
    )
    .expect("module unit plans");
    let ctx = exec::exec_ctx(&root);
    let diagnostic = action
        .run(&ctx)
        .expect_err("non-zero exit fails the action");
    assert_eq!(diagnostic.code().to_string(), "HBR-0606");
    let related = diagnostic.related();
    assert_eq!(related.len(), 1, "the parsed swift diagnostic rides");
    assert_eq!(related[0].labels()[0].span.file, "Sources/App/main.swift");
    assert_eq!(related[0].labels()[0].span.start.line, 1);
    assert_eq!(related[0].labels()[0].span.start.column, 15);
}

/// HM-25 wiring: `target_compile_plan` lowers one swift target into ONE
/// module action carrying every swift source, plus the clang actions for
/// the C-family sources; the declared objects ride the plan for the link
/// stage; unknown types still fail closed.
#[test]
fn wiring_swift_targets_lower_one_module_action() {
    let root = common::scratch("wiring");
    exec::put(&root, "Sources/App/First.swift", "let first = 1\n");
    exec::put(&root, "Sources/App/Second.swift", "let second = 2\n");
    exec::put(
        &root,
        "Sources/App/legacy.c",
        "int legacy(void) { return 1; }\n",
    );
    let target = |settings: BTreeMap<String, String>, product: Product| Target {
        name: "App".to_owned(),
        product,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec![
            "Sources/App/First.swift".to_owned(),
            "Sources/App/Second.swift".to_owned(),
            "Sources/App/legacy.c".to_owned(),
        ],
        resources: Vec::new(),
        deps: Vec::new(),
        settings,
    };
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let plan = hbr_compile::target_compile_plan(
        &config,
        &target(
            BTreeMap::from([("SWIFT_VERSION".to_owned(), "6.0".to_owned())]),
            Product::Framework,
        ),
    )
    .expect("the target lowers");
    let ids: Vec<String> = plan
        .actions
        .iter()
        .map(|a| a.id().as_str().to_owned())
        .collect();
    assert_eq!(
        ids,
        vec![
            "clang:Sources/App/legacy.c".to_owned(),
            "swiftc:App".to_owned(),
        ],
        "one swiftc module action joins the clang actions, sorted by id"
    );
    // The declared objects ride the plan (the link stage's inputs): the two
    // swift objects and the clang object, each with its owning key; the
    // PCH-less plan declares no other artifacts.
    let paths: Vec<&str> = plan.objects.iter().map(|o| o.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "build/App/Sources/App/First.o".to_owned(),
            "build/App/Sources/App/Second.o".to_owned(),
            "build/App/Sources/App/legacy.o".to_owned(),
        ],
        "the swift module's objects ride first, then the clang object"
    );
    assert!(
        plan.objects.iter().all(|object| {
            std::path::Path::new(&object.path)
                .extension()
                .is_some_and(|extension| extension == "o")
        }),
        "only object artifacts are declared (interfaces ride the payload)"
    );

    // The model settings reached the synthesis: dropping SWIFT_VERSION
    // moves the module key (the derived language mode is in the argv
    // preimage), and the framework product's -parse-as-library moves it
    // too (A4 wiring).
    let key_of = |settings: BTreeMap<String, String>, product: Product| {
        hbr_compile::target_compile_plan(&config, &target(settings, product))
            .expect("lowers")
            .objects
            .iter()
            .map(|object| object.key.to_string())
            .collect::<Vec<_>>()
    };
    let with_swift6 = key_of(
        BTreeMap::from([("SWIFT_VERSION".to_owned(), "6.0".to_owned())]),
        Product::Framework,
    );
    let without = key_of(BTreeMap::new(), Product::Framework);
    assert_ne!(
        with_swift6[1], without[1],
        "the model's SWIFT_VERSION reaches the module key (A4)"
    );
    // An executable with a top-level `main.swift` omits
    // `-parse-as-library` (SwiftPM's rule); an `@main` executable parses
    // as a library.
    exec::put(&root, "Sources/App/main.swift", "print(1)\n");
    let mut app_target = target(
        BTreeMap::from([("SWIFT_VERSION".to_owned(), "6.0".to_owned())]),
        Product::Application,
    );
    app_target.sources = vec!["Sources/App/main.swift".to_owned()];
    let app_product = hbr_compile::target_compile_plan(&config, &app_target)
        .expect("the main.swift executable lowers")
        .objects
        .iter()
        .map(|object| object.key.to_string())
        .collect::<Vec<_>>();
    assert_ne!(
        with_swift6[1], app_product[0],
        "the product's -parse-as-library reaches the module key"
    );

    // Unknown source types still fail closed (§1).
    let mut storyboard_target = target(BTreeMap::new(), Product::Framework);
    storyboard_target
        .sources
        .push("Resources/Story.storyboard".to_owned());
    let Err(error) = hbr_compile::target_compile_plan(&config, &storyboard_target) else {
        panic!("storyboards are rejected in phase 1")
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0609");
}

/// Schedules `actions` through the real graph scheduler over the CAS,
/// returning the run report (the fake-tool proof for A1).
fn schedule(root: &Path, actions: &[Arc<dyn hbr_graph::Action>]) -> RunReport {
    let cache = root.join("cache");
    let store = Arc::new(hbr_cas::CasStore::open(&cache).expect("the CAS opens"));
    let cache_provider: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::clone(&store),
        hbr_cas::ActionCache::open(&cache).expect("the action cache opens"),
    ));
    let build_id = hbr_events::BuildId::parse("hm25-build").expect("valid id");
    let journal =
        Arc::new(hbr_events::Journal::open(&cache, &build_id).expect("the journal opens"));
    let mut graph = ActionGraph::default();
    for action in actions {
        graph.add(Arc::clone(action)).expect("ids are unique");
    }
    let scheduler = Scheduler::new(
        Arc::new(graph),
        cache_provider,
        journal,
        2,
        build_id,
        &root.join("build/tmp"),
    );
    tokio::runtime::Runtime::new()
        .expect("the tokio runtime starts")
        .block_on(scheduler.run())
        .expect("the graph is valid")
}

// HM-25 A1, quoted verbatim: "A one-source edit re-runs exactly the owning
// module's compile action and nothing in unrelated modules (fake-tool
// test)."
//
// The search-path half the 24-module corpus exposed: a sibling module's
// `.swiftmodule` is only resolvable when its output dir rides the compile
// argv's `-I` search path — the unit's direct swift module deps AND the
// config's transitive closure both contribute, deduplicated; the target's
// own dir never does.
#[test]
fn a1_the_compile_argv_search_path_carries_the_dependency_closure() {
    let root = common::scratch("a1-i-closure");
    exec::put(&root, "Sources/App/App.swift", "let app = 1\n");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/App/Sources/App/App.o",
            macho_object(b"app object").expect("payload fits"),
        )
        .creates("build/App/App.swiftmodule", b"module(app)".to_vec()),
    ]));
    let config = hbr_compile::CompileConfig {
        jobs: 0,
        // The transitive closure rides the config (Util imports Core, so
        // Core's module dir must be searchable too — swiftc resolves
        // transitive imports through the search path). The target itself
        // is absent: the pipeline's closure excludes self.
        swift_module_closure: vec!["Core".to_owned(), "Util".to_owned()],
        ..common::config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>)
    };
    let unit = SwiftUnit {
        // The direct dep rides the unit (its dir lands on `-I` first).
        swift_module_deps: vec!["Util".to_owned()],
        module_name: "App".to_owned(),
        sources: vec!["Sources/App/App.swift".to_owned()],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: BTreeMap::new(),
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        macro_plugins: Vec::new(),
        bridging_header: None,
        overlay: None,
    };
    let action = swiftc_action(&config, &unit).expect("the module action plans");
    let ctx = hbr_graph::ExecCtx {
        driver: Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
        ..exec::exec_ctx(&root)
    };
    action.run(&ctx).expect("the action runs");
    let argv = &driver.invocations()[0].argv;
    assert!(
        argv.iter().any(|part| part == "-Ibuild/Util"),
        "the direct dep's module dir rides -I: {argv:?}"
    );
    assert!(
        argv.iter().any(|part| part == "-Ibuild/Core"),
        "the transitive closure's module dir rides -I: {argv:?}"
    );
    assert!(
        !argv.iter().any(|part| part == "-Ibuild/App"),
        "the target's own module dir stays off the search path: {argv:?}"
    );
}

// HM-25 scope, quoted verbatim: "Driver mode policy: batch mode for
// debug, WMO for release"
//
// A WMO swiftc invocation ignores the output-file-map's per-source
// object paths and emits ONE module object: hobereau passes the
// explicit `-o` path and declares that single object.
#[test]
fn wmo_swift_compile_declares_one_explicit_module_object() {
    let root = common::scratch("hm25-wmo-object");
    fixture(&root);
    let mut settings = BTreeMap::new();
    settings.insert("SWIFT_OPTIMIZATION_LEVEL".to_owned(), "-O".to_owned());
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let unit = unit(
        "App",
        &["Sources/App/First.swift", "Sources/App/Second.swift"],
        settings,
    );
    let action = swiftc_action(&config, &unit).expect("module unit plans");
    assert_eq!(
        action.objects(),
        ["build/App/App.o"],
        "WMO emits one module object, not per-source objects"
    );
    let argv = action.argv();
    let position = argv
        .iter()
        .position(|arg| arg == "-o")
        .expect("WMO passes the explicit -o path");
    assert_eq!(argv[position + 1], "build/App/App.o");
}
