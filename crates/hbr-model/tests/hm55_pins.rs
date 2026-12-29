//! HM-55 corpus pins for the settings-expansion surface (the iina
//! `SWIFT_ACTIVE_COMPILATION_CONDITIONS = $AVAILABLE_$(SDK_VERSION_MAJOR)`
//! blocker from `Configs/Availability.xcconfig`).
//!
//! The parser semantics are pinned to the open-source Swift Build sources
//! (`Sources/SWBMacro/MacroExpressionParsing.swift`, commit
//! `d266bfc7940e3634e2411e308d5338aa885b0872`): the deprecated unbracketed
//! `$MACRO` form, with the adjacent `$(…)` subexpression swallowed into
//! the macro name; and `Sources/SWBCore/Settings/Settings.swift` for the
//! `SDK_VERSION*` encoding. The observed Xcode 26.4 oracle
//! (`xcodebuild -showBuildSettings` over the pinned iina checkout) printed
//! `SDK_VERSION = 26.4`, `SDK_VERSION_MAJOR = 260000`,
//! `SDK_VERSION_MINOR = 260400` and
//! `SWIFT_ACTIVE_COMPILATION_CONDITIONS = OS_X_10_11_AVAILABLE
//! MACOS_10_11_AVAILABLE MACOS_10_12_AVAILABLE MACOS_10_13_AVAILABLE
//! MACOS_10_14_AVAILABLE MACOS_10_15_AVAILABLE MACOS_11_AVAILABLE
//! MACOS_12_AVAILABLE MACOS_13_AVAILABLE MACOS_14_AVAILABLE
//! MACOS_15_AVAILABLE MACOS_26_AVAILABLE DEBUG`.

use std::collections::BTreeMap;

use hbr_model::{
    ModelError, Platform, Product, Project, SettingsContext, SettingsStack, Target, layer_names,
    target_settings_stack,
};

/// A settings layer body from `[(key, value)]` fixtures.
fn layer(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The canonical stack over the fixture target `iina`, with the
/// `availability_layer` settings on the target layer.
fn stack_with(settings: BTreeMap<String, String>, context: &SettingsContext) -> SettingsStack {
    let project = Project::new("iina");
    let mut target = Target::new("iina", Product::Application, vec!["main.swift".to_owned()]);
    target.settings = settings;
    target_settings_stack(&project, &target, context, &BTreeMap::new())
}

/// The iina `Configs/Availability.xcconfig` shape, verbatim.
fn availability_layer() -> BTreeMap<String, String> {
    layer(&[
        (
            "AVAILABLE_101100",
            "OS_X_10_11_AVAILABLE MACOS_10_11_AVAILABLE",
        ),
        (
            "AVAILABLE_101200",
            "$(AVAILABLE_101100) MACOS_10_12_AVAILABLE",
        ),
        (
            "AVAILABLE_101300",
            "$(AVAILABLE_101200) MACOS_10_13_AVAILABLE",
        ),
        (
            "AVAILABLE_101400",
            "$(AVAILABLE_101300) MACOS_10_14_AVAILABLE",
        ),
        (
            "AVAILABLE_101500",
            "$(AVAILABLE_101400) MACOS_10_15_AVAILABLE",
        ),
        ("AVAILABLE_110000", "$(AVAILABLE_101500) MACOS_11_AVAILABLE"),
        ("AVAILABLE_120000", "$(AVAILABLE_110000) MACOS_12_AVAILABLE"),
        ("AVAILABLE_130000", "$(AVAILABLE_120000) MACOS_13_AVAILABLE"),
        ("AVAILABLE_140000", "$(AVAILABLE_130000) MACOS_14_AVAILABLE"),
        ("AVAILABLE_150000", "$(AVAILABLE_140000) MACOS_15_AVAILABLE"),
        ("AVAILABLE_260000", "$(AVAILABLE_150000) MACOS_26_AVAILABLE"),
        ("AVAILABLE_270000", "$(AVAILABLE_260000) MACOS_27_AVAILABLE"),
        (
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
            "$AVAILABLE_$(SDK_VERSION_MAJOR)",
        ),
    ])
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The iina corpus entry's `SWIFT_ACTIVE_COMPILATION_CONDITIONS` value is
// the deprecated unbracketed macro form with an adjacent subexpression;
// the observed xcodebuild expansion is the full condition chain.
#[test]
fn iina_availability_condition_expands_through_sdk_version_major() {
    let context = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_sdk_version("26.4");
    let stack = stack_with(availability_layer(), &context);
    assert_eq!(
        stack
            .resolve_for("SWIFT_ACTIVE_COMPILATION_CONDITIONS", &context)
            .expect("the availability chain expands")
            .as_deref(),
        Some(
            "OS_X_10_11_AVAILABLE MACOS_10_11_AVAILABLE MACOS_10_12_AVAILABLE \
             MACOS_10_13_AVAILABLE MACOS_10_14_AVAILABLE MACOS_10_15_AVAILABLE \
             MACOS_11_AVAILABLE MACOS_12_AVAILABLE MACOS_13_AVAILABLE MACOS_14_AVAILABLE \
             MACOS_15_AVAILABLE MACOS_26_AVAILABLE"
        ),
        "the xcodebuild 26.4 oracle value (without Debug.xcconfig's DEBUG suffix)"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The `SDK_VERSION*` builtins follow Swift Build's `Settings.swift`
// encoding: `_ACTUAL` is `Mmmuu`, `_MAJOR` is the legacy macOS
// `MMmm00` spelling for 10.x and `M0000` otherwise, `_MINOR` mirrors the
// new `MMmm00` / legacy `mmuu`.
#[test]
fn sdk_version_builtins_follow_the_swift_build_encoding() {
    let modern = SettingsContext::new("P", "T", "Debug", Platform::MacOs).with_sdk_version("26.4");
    let stack = stack_with(BTreeMap::new(), &modern);
    assert_eq!(
        stack.resolve_for("SDK_VERSION", &modern).expect("expands"),
        Some("26.4".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_ACTUAL", &modern)
            .expect("expands"),
        Some("260400".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MAJOR", &modern)
            .expect("expands"),
        Some("260000".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MINOR", &modern)
            .expect("expands"),
        Some("260400".to_owned())
    );

    let legacy =
        SettingsContext::new("P", "T", "Debug", Platform::MacOs).with_sdk_version("10.15.4");
    let stack = stack_with(BTreeMap::new(), &legacy);
    assert_eq!(
        stack.resolve_for("SDK_VERSION", &legacy).expect("expands"),
        Some("10.15".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_ACTUAL", &legacy)
            .expect("expands"),
        Some("101504".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MAJOR", &legacy)
            .expect("expands"),
        Some("101500".to_owned())
    );
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MINOR", &legacy)
            .expect("expands"),
        Some("1504".to_owned())
    );

    // iOS 11.0 is not the legacy macOS spelling: `_MAJOR` is the full
    // major-rounded value like modern macOS.
    let ios = SettingsContext::new("P", "T", "Debug", Platform::Ios).with_sdk_version("11.0");
    let stack = stack_with(BTreeMap::new(), &ios);
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MAJOR", &ios)
            .expect("expands"),
        Some("110000".to_owned())
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// Unknown references fail closed (`HBR-0402`) — the unbracketed form is
// no exception, and an unresolved `SDK_VERSION_MAJOR` names the variable
// it could not find instead of leaking a literal `$AVAILABLE_`.
#[test]
fn unknown_references_fail_closed_including_the_unbracketed_form() {
    let no_sdk = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs);
    let stack = stack_with(availability_layer(), &no_sdk);
    let error = stack
        .resolve_for("SWIFT_ACTIVE_COMPILATION_CONDITIONS", &no_sdk)
        .expect_err("an unknown SDK_VERSION_MAJOR refuses");
    assert!(
        matches!(&error, ModelError::SettingsExpansion { detail } if detail.contains("SDK_VERSION_MAJOR")),
        "the diagnostic names the unknown variable: {error}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");

    let context =
        SettingsContext::new("iina", "iina", "Debug", Platform::MacOs).with_sdk_version("26.4");
    let stack = stack_with(availability_layer(), &context);
    let error = stack
        .expand_for("$MISSING_$(SDK_VERSION_MAJOR)", &context)
        .expect_err("an unknown macro name refuses");
    assert!(
        matches!(error, ModelError::SettingsExpansion { .. }),
        "{error}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");

    // A malformed SDK version contributes no version builtins: fail closed.
    let malformed =
        SettingsContext::new("P", "T", "Debug", Platform::MacOs).with_sdk_version("not-a-version");
    let stack = stack_with(BTreeMap::new(), &malformed);
    assert_eq!(
        stack
            .resolve_for("SDK_VERSION_MAJOR", &malformed)
            .expect("an undefined builtin resolves to None"),
        None,
        "a malformed SDK version contributes no version builtins"
    );
    let error = stack
        .expand_for("$SDK_VERSION_MAJOR", &malformed)
        .expect_err("a reference to the omitted builtin fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The unbracketed form's boundaries match the Swift Build parser: `$` not
// followed by a valid first-name character is literal (`$ `, `5$`), and
// `$NAME` resolves the plain macro (modifiers require the bracketed form).
#[test]
fn unbracketed_reference_boundaries_match_the_swift_build_parser() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        layer_names::TARGET,
        layer(&[
            ("PLAIN", "value"),
            ("A", "one"),
            ("B", "two"),
            ("PREFIX_one", "joined"),
            ("PREFIX_two", "suffix"),
        ]),
    );
    assert_eq!(stack.expand("$PLAIN").expect("resolves"), "value");
    assert_eq!(
        stack
            .expand("$PREFIX_$(SUFFIX)")
            .err()
            .map(|e| e.diagnostic().code().to_string()),
        Some("HBR-0402".to_owned()),
        "a nested name expands first; an unknown assembled name refuses"
    );
    assert_eq!(
        stack
            .expand("$PREFIX_$(A)-$PREFIX_$(B)")
            .expect("nested name expansion"),
        "joined-suffix"
    );
    assert_eq!(
        stack.expand("price $ 5").expect("dangling $ is literal"),
        "price $ 5"
    );
    assert_eq!(stack.expand("$5").expect("non-name $ is literal"), "$5");
    assert_eq!(stack.expand("$$PLAIN").expect("$$ escapes"), "$PLAIN");
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The iina corpus entry's `Configs/iina.xcconfig` carries
// `FRAMEWORK_SEARCH_PATHS = $(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks`
// and its `project.pbxproj` settings reference `$(PROJECT_DIR)/deps/lib`.
// xcodebuild provides the OS directory builtins (`SYSTEM_LIBRARY_DIR =
// /System/Library`, probed on Xcode 26.4); the builtin layer must seed
// the general system-directory table so the expansion resolves instead
// of failing `HBR-0402` on an unknown variable.
#[test]
fn iina_framework_search_paths_expand_through_the_system_library_dir_builtin() {
    let context = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_sdk_version("26.4");
    let stack = stack_with(
        layer(&[(
            "FRAMEWORK_SEARCH_PATHS",
            "$(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks",
        )]),
        &context,
    );
    let value = stack
        .resolve_for("FRAMEWORK_SEARCH_PATHS", &context)
        .expect("the system-library builtin expands")
        .expect("FRAMEWORK_SEARCH_PATHS is defined");
    assert_eq!(
        value.split_whitespace().collect::<Vec<_>>(),
        vec!["/System/Library/PrivateFrameworks"],
        "iina's xcconfig expands to the xcodebuild value"
    );
    assert_eq!(
        stack.resolve_for("PROJECT_DIR", &context).expect("expands"),
        Some(".".to_owned()),
        "PROJECT_DIR defaults to $(SRCROOT), which is the hermetic repo root"
    );
    for (name, expected) in [
        ("SYSTEM_LIBRARY_DIR", "/System/Library"),
        ("SYSTEM_APPS_DIR", "/Applications"),
        ("SYSTEM_ADMIN_APPS_DIR", "/Applications/Utilities"),
        ("SYSTEM_CORE_SERVICES_DIR", "/System/Library/CoreServices"),
        ("SYSTEM_DEMOS_DIR", "/Applications/Extras"),
        ("SYSTEM_DOCUMENTATION_DIR", "/Library/Documentation"),
        (
            "SYSTEM_DEXT_INSTALL_PATH",
            "/System/Library/DriverExtensions",
        ),
        ("SYSTEM_KEXT_INSTALL_PATH", "/System/Library/Extensions"),
        ("LOCAL_APPS_DIR", "/Applications"),
        ("LOCAL_ADMIN_APPS_DIR", "/Applications/Utilities"),
        ("LOCAL_DEVELOPER_DIR", "/Library/Developer"),
        ("LOCAL_LIBRARY_DIR", "/Library"),
    ] {
        assert_eq!(
            stack
                .resolve_for(name, &context)
                .expect("expands")
                .as_deref(),
            Some(expected),
            "{name} is a probed xcodebuild system-directory builtin"
        );
    }
}
