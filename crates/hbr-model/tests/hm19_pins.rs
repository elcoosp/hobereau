//! HM-19 acceptance pins (`milestones/HM-19.md`, each quoted verbatim per
//! C.10 above the test that encodes it; semantics verified against the
//! open-source Swift Build sources, docs/adr/0016):
//!
//! - **A1** "$(VAR) and $(VAR:identifier) expansions equal documented Xcode behavior on fixtures."
//! - **A2** "An unsupported modifier yields a typed HBR diagnostic, never a panic."
//! - **A3** "Conditional settings resolve by specificity with a deterministic tie-break."
//! - **A4** "`BUILT_PRODUCTS_DIR` and related values contain no absolute checkout path in any key-relevant value."
//! - **A5** "An expansion cycle is detected with the cycle named."

use std::collections::BTreeMap;

use hbr_diag::Code;
use hbr_fixtures::golden_check_str;
use hbr_model::{
    CANONICAL_LAYERS, Platform, Product, Project, SettingType, SettingsContext, SettingsStack,
    Target, layer_names, target_settings_stack,
};

/// A settings layer body from `[(key, value)]` fixtures.
fn layer(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The phase-1 macOS context used by the fixtures.
fn context() -> SettingsContext {
    SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64")
}

// ---------------------------------------------------------------------------
// A1 — "$(VAR) and $(VAR:identifier) expansions equal documented Xcode
// behavior on fixtures."
// ---------------------------------------------------------------------------

#[test]
fn a1_plain_and_braced_references_expand_to_the_same_value() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("PRODUCT_NAME", "HelloApp")]));
    assert_eq!(
        stack.expand("$(PRODUCT_NAME)").expect("paren form expands"),
        "HelloApp"
    );
    assert_eq!(
        stack.expand("${PRODUCT_NAME}").expect("brace form expands"),
        "HelloApp",
        "$(VAR) and ${{VAR}} are synonyms (Swift Build parser)"
    );
    assert_eq!(
        stack
            .expand("-$(PRODUCT_NAME)-${PRODUCT_NAME}-")
            .expect("mixed"),
        "-HelloApp-HelloApp-"
    );
}

#[test]
fn a1_identifier_modifier_follows_the_c_identifier_rules() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[
            ("APP_NAME", "Hello App (macOS)"),
            ("DIGIT_NAME", "9th Street"),
        ]),
    );
    // Swift Build `asLegalCIdentifier`: non [A-Za-z0-9_] → '_', and a
    // leading digit is replaced (identifiers cannot start with a digit).
    assert_eq!(
        stack
            .expand("$(APP_NAME:identifier)")
            .expect("identifier expands"),
        "Hello_App__macOS_"
    );
    assert_eq!(
        stack
            .expand("$(DIGIT_NAME:identifier)")
            .expect("leading digit mangled"),
        "_th_Street"
    );
}

#[test]
fn a1_c99extidentifier_and_rfc1034identifier_follow_the_source_rules() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[
            ("NAME", "Hello App"),
            ("MODULE", "9th Street"),
            ("BUNDLE", "dev.example.Hello_App"),
        ]),
    );
    // c99extidentifier (SwiftPM mangling): digits are legal anywhere, so
    // the leading 9 survives; spaces do not.
    assert_eq!(
        stack
            .expand("$(MODULE:c99extidentifier)")
            .expect("c99extidentifier expands"),
        "9th_Street"
    );
    // rfc1034identifier: Swift Build's RFC 1034 mangling keeps only
    // letters, dashes and non-leading digits — periods and underscores
    // both become dashes.
    assert_eq!(
        stack
            .expand("$(BUNDLE:rfc1034identifier)")
            .expect("rfc1034 expands"),
        "dev-example-Hello-App"
    );
    assert_eq!(
        stack.expand("$(NAME:rfc1034identifier)").expect("spaces"),
        "Hello-App"
    );
}

#[test]
fn a1_path_modifiers_match_the_swift_build_path_semantics() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("PRODUCT_PATH", "Products/Hello.app")]));
    // dir keeps the trailing slash (Swift Build Path.dirname + "/").
    assert_eq!(
        stack.expand("$(PRODUCT_PATH:dir)").expect("dir"),
        "Products/"
    );
    assert_eq!(
        stack.expand("$(PRODUCT_PATH:file)").expect("file"),
        "Hello.app"
    );
    assert_eq!(stack.expand("$(PRODUCT_PATH:base)").expect("base"), "Hello");
    // suffix is the extension WITH the leading dot.
    assert_eq!(
        stack.expand("$(PRODUCT_PATH:suffix)").expect("suffix"),
        ".app"
    );
}

#[test]
fn a1_lower_upper_quote_and_standardizepath_match_the_source() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[("NAME", "Hello App"), ("SLOPPY", "a//b/./c/")]),
    );
    assert_eq!(stack.expand("$(NAME:lower)").expect("lower"), "hello app");
    assert_eq!(stack.expand("$(NAME:upper)").expect("upper"), "HELLO APP");
    // quote is backslash-escaping (Swift Build writeQuotedStringListRepresentation),
    // NOT quote-wrapping.
    assert_eq!(stack.expand("$(NAME:quote)").expect("quote"), "Hello\\ App");
    assert_eq!(
        stack
            .expand("$(SLOPPY:standardizepath)")
            .expect("standardizepath"),
        "a/b/c"
    );
}

#[test]
fn a1_default_replacement_fires_only_for_undefined_variables() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("DEFINED", "real")]));
    assert_eq!(
        stack
            .expand("$(MISSING:default=5.9)")
            .expect("default substitutes"),
        "5.9"
    );
    assert_eq!(
        stack
            .expand("$(DEFINED:default=5.9)")
            .expect("defined value wins"),
        "real"
    );
}

#[test]
fn a1_inherited_pulls_the_lower_layer_value() {
    let mut stack = SettingsStack::new();
    stack.push_layer("project", layer(&[("FLAGS", "-O0")]));
    stack.push_layer("target", layer(&[("FLAGS", "$(inherited) -O2")]));
    assert_eq!(
        stack.resolve("FLAGS").expect("resolves").expect("defined"),
        "-O0 -O2",
        "$(inherited) resolves to the same variable's lower-layer value"
    );
    // No lower-layer value: $(inherited) contributes the empty string
    // and the surrounding template text is preserved (Swift Build string
    // semantics).
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("FLAGS", "$(inherited) -O2")]));
    assert_eq!(
        stack.resolve("FLAGS").expect("resolves").expect("defined"),
        " -O2"
    );
}

#[test]
fn a1_nested_references_expand_innermost_first() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[("VARIANT", "Debug"), ("PREFIX_Debug", "deep")]),
    );
    assert_eq!(
        stack
            .expand("$(PREFIX_$(VARIANT))")
            .expect("nested name expands"),
        "deep",
        "the macro NAME may itself contain references (Swift Build parser)"
    );
}

#[test]
fn a1_modifier_chains_apply_left_to_right() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("NAME", "Hello App")]));
    assert_eq!(
        stack
            .expand("$(NAME:identifier:lower)")
            .expect("chained modifiers"),
        "hello_app"
    );
}

#[test]
fn a1_double_dollar_escapes_a_literal_dollar() {
    let stack = SettingsStack::new();
    // Swift Build: "$$" is an escape for "$".
    assert_eq!(stack.expand("cost $$5").expect("escapes"), "cost $5");
    assert_eq!(stack.expand("trailing $").expect("literal"), "trailing $");
}

#[test]
fn a1_substituted_values_expand_recursively() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[("OUTER", "$(INNER)!"), ("INNER", "kept")]),
    );
    assert_eq!(
        stack.expand("$(OUTER)").expect("expands"),
        "kept!",
        "values are expanded recursively (HM-19 supersedes the v1 one-level subset)"
    );
}

// ---------------------------------------------------------------------------
// A2 — "An unsupported modifier yields a typed HBR diagnostic, never a
// panic."
// ---------------------------------------------------------------------------

#[test]
fn a2_unsupported_modifier_is_a_typed_hbr_diagnostic() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("NAME", "HelloApp")]));
    let error = stack
        .expand("$(NAME:awkward)")
        .expect_err("unknown modifier must fail closed");
    let diag = error.diagnostic();
    assert_eq!(diag.code(), Code::new(413), "registered HBR-0413");
    assert!(
        diag.message().contains("awkward"),
        "the unsupported modifier is named: {diag:?}"
    );
    assert!(
        !diag.remediation().is_empty(),
        "remediation is present: {diag:?}"
    );
}

#[test]
fn a2_unsupported_replacement_operator_fails_closed() {
    let stack = SettingsStack::new();
    // relativeto= requires absolute paths, which hermetic settings forbid
    // (ADR-0016 decision 4): it is not part of the phase-1 modifier set.
    let error = stack
        .expand("$(NAME:relativeto=/tmp)")
        .expect_err("non-phase-1 operator must fail closed");
    assert_eq!(error.diagnostic().code(), Code::new(413));
}

// ---------------------------------------------------------------------------
// A3 — "Conditional settings resolve by specificity with a deterministic
// tie-break."
// ---------------------------------------------------------------------------

#[test]
fn a3_more_specific_conditions_win() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[
            ("OTHER_LDFLAGS[sdk=macosx]", "-general"),
            ("OTHER_LDFLAGS[sdk=macosx][arch=arm64]", "-specific"),
        ]),
    );
    let value = stack
        .resolve_for("OTHER_LDFLAGS", &context())
        .expect("resolves")
        .expect("defined");
    assert_eq!(
        value, "-specific",
        "the two-condition match is more specific"
    );
}

#[test]
fn a3_equal_specificity_is_broken_lexicographically() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[
            ("OTHER_LDFLAGS[sdk=m*][arch=arm64]", "-first-written"),
            ("OTHER_LDFLAGS[sdk=macosx][arch=a*]", "-tie-break-wins"),
        ]),
    );
    // Both assignments match (sdk=macosx, arch=arm64) with two conditions
    // each. Canonical forms sort to "[arch=a*][sdk=macosx]" <
    // "[arch=arm64][sdk=m*]", so the tie-break is deterministic and
    // independent of map iteration order.
    let value = stack
        .resolve_for("OTHER_LDFLAGS", &context())
        .expect("resolves")
        .expect("defined");
    assert_eq!(value, "-tie-break-wins");
}

#[test]
fn a3_matching_conditionals_beat_the_plain_value_within_a_layer() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[("FLAGS", "plain"), ("FLAGS[sdk=macosx]", "conditional")]),
    );
    let value = stack
        .resolve_for("FLAGS", &context())
        .expect("resolves")
        .expect("defined");
    assert_eq!(value, "conditional");
}

#[test]
fn a3_layer_precedence_dominates_conditionals() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        layer(&[("FLAGS[sdk=macosx]", "project-conditional")]),
    );
    stack.push_layer("target", layer(&[("FLAGS", "target-plain")]));
    let value = stack
        .resolve_for("FLAGS", &context())
        .expect("resolves")
        .expect("defined");
    assert_eq!(
        value, "target-plain",
        "a higher layer's plain value beats a lower layer's matching conditional"
    );
}

#[test]
fn a3_non_matching_conditions_fall_through_to_the_plain_value() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[("FLAGS", "plain"), ("FLAGS[sdk=iphoneos]", "ios-only")]),
    );
    let value = stack
        .resolve_for("FLAGS", &context())
        .expect("resolves")
        .expect("defined");
    assert_eq!(value, "plain", "iphoneos does not match the macosx context");
}

#[test]
fn a3_wildcards_and_missing_params_match_like_swift_build() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "target",
        layer(&[
            ("A[sdk=*]", "star-matches-absent"),
            ("B[sdk=macosx]", "requires-present"),
            ("C[arch=arm6?]", "question-mark-glob"),
        ]),
    );
    let no_context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
    assert_eq!(
        stack
            .resolve_for("A", &no_context)
            .expect("resolves")
            .expect("defined"),
        "star-matches-absent",
        "a missing parameter value matches only the * pattern (Swift Build)"
    );
    assert!(
        stack
            .resolve_for("B", &no_context)
            .expect("resolves")
            .is_none(),
        "a concrete pattern does not match a missing parameter"
    );
    assert_eq!(
        stack
            .resolve_for("C", &context())
            .expect("resolves")
            .expect("defined"),
        "question-mark-glob",
        "? matches exactly one character"
    );
}

#[test]
fn a3_invalid_condition_keys_fail_closed_with_a_typed_diagnostic() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("FLAGS[bogus=x]", "nope")]));
    let error = stack
        .resolve_for("FLAGS", &context())
        .expect_err("unknown condition parameter must fail closed");
    assert_eq!(error.diagnostic().code(), Code::new(415), "HBR-0415");
    assert!(
        error.diagnostic().message().contains("bogus"),
        "the offending parameter is named: {error}"
    );

    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("FLAGS[sdk=macosx", "nope")]));
    let error = stack
        .resolve_for("FLAGS", &context())
        .expect_err("an unclosed bracket is invalid");
    assert_eq!(error.diagnostic().code(), Code::new(415));
}

// ---------------------------------------------------------------------------
// A4 — "BUILT_PRODUCTS_DIR and related values contain no absolute checkout
// path in any key-relevant value."
// ---------------------------------------------------------------------------

/// Composes the canonical stack for the fixture target.
fn composed() -> SettingsStack {
    let project = Project::new("HelloApp");
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["main.swift".to_owned()],
    );
    target_settings_stack(&project, &target, &context(), &BTreeMap::new())
}

#[test]
fn a4_builtin_product_dirs_are_hermetic_and_macro_chained() {
    let stack = composed();
    for var in [
        "SRCROOT",
        "SYMROOT",
        "BUILD_DIR",
        "CONFIGURATION_BUILD_DIR",
        "BUILT_PRODUCTS_DIR",
        "OBJROOT",
        "TEMP_DIR",
        "DERIVED_FILE_DIR",
    ] {
        let value = stack
            .resolve(var)
            .expect("resolves")
            .unwrap_or_else(|| panic!("{var} resolves from the builtins layer"));
        assert!(!value.starts_with('/'), "{var}={value} is absolute");
        assert!(
            !value.contains("hobereau-repo-checkout"),
            "{var}={value} leaks a checkout path"
        );
        assert!(
            value.starts_with(".hobereau/") || value == ".",
            "{var}={value} is not hermetic under .hobereau/"
        );
    }
    assert_eq!(
        stack
            .resolve("BUILT_PRODUCTS_DIR")
            .expect("resolves")
            .expect("defined"),
        ".hobereau/build/Debug",
        "the xcspec macro chain CONFIGURATION_BUILD_DIR → BUILD_DIR resolves"
    );
}

#[test]
fn a4_the_canonical_layer_order_is_pinned() {
    assert_eq!(
        CANONICAL_LAYERS,
        [
            layer_names::PLATFORM_DEFAULTS,
            layer_names::BUILTINS,
            layer_names::PROJECT,
            layer_names::PROJECT_XCCONFIG,
            layer_names::TARGET,
            layer_names::TARGET_XCCONFIG,
            layer_names::CLI,
        ],
        "platform defaults < builtins < project < project xcconfig < target < target xcconfig < CLI"
    );
    let stack = composed();
    let names: Vec<&str> = stack
        .layers()
        .iter()
        .map(hbr_model::SettingsLayer::name)
        .collect();
    assert_eq!(
        names,
        vec![
            layer_names::PLATFORM_DEFAULTS,
            layer_names::BUILTINS,
            layer_names::PROJECT,
            layer_names::TARGET,
            layer_names::CLI,
        ],
        "target_settings_stack seeds platform defaults + builtins and takes project/target/CLI from the IR"
    );
}

#[test]
fn a4_cli_layer_overrides_everything() {
    let project = Project::new("HelloApp");
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["main.swift".to_owned()],
    )
    .with_settings(layer(&[("SWIFT_VERSION", "5.9")]));
    let mut cli = BTreeMap::new();
    cli.insert("SWIFT_VERSION".to_owned(), "6.0".to_owned());
    let stack = target_settings_stack(&project, &target, &context(), &cli);
    assert_eq!(
        stack
            .resolve("SWIFT_VERSION")
            .expect("resolves")
            .expect("defined"),
        "6.0",
        "the CLI layer wins over the target layer"
    );
}

#[test]
fn a4_catalog_entries_are_attributed_and_wellformed() {
    let catalog = hbr_model::SettingsCatalog::load();
    assert!(
        catalog.entries().count() >= 10,
        "the catalog carries the phase-1 known keys"
    );
    for spec in catalog.entries() {
        assert!(
            spec.name()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase()),
            "setting names are uppercase: {}",
            spec.name()
        );
        assert!(
            spec.name()
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
            "setting names are SCREAMING_SNAKE: {}",
            spec.name()
        );
        assert!(
            !spec.attribution().is_empty(),
            "every row names its source: {}",
            spec.name()
        );
    }
    let module = catalog
        .spec("PRODUCT_MODULE_NAME")
        .expect("the module-name setting is catalogued");
    assert_eq!(module.setting_type(), &SettingType::String);
    assert_eq!(
        module.default(),
        Some("$(PRODUCT_NAME:c99extidentifier)"),
        "the c99extidentifier modifier is part of the documented default"
    );
    for builtin in ["SRCROOT", "BUILT_PRODUCTS_DIR", "OBJROOT", "TARGET_NAME"] {
        let spec = catalog
            .spec(builtin)
            .unwrap_or_else(|| panic!("{builtin} is catalogued"));
        assert!(spec.builtin(), "{builtin} is marked builtin");
    }
}

#[test]
fn a4_catalog_defaults_expand_over_the_composed_stack() {
    let catalog = hbr_model::SettingsCatalog::load();
    let stack = composed();
    for spec in catalog.entries() {
        let Some(default) = spec.default() else {
            continue;
        };
        let value = stack
            .expand(default)
            .unwrap_or_else(|error| panic!("{} default {default:?} expands: {error}", spec.name()));
        assert!(
            !value.starts_with('/'),
            "{} default expands hermetically: {value}",
            spec.name()
        );
    }
}

// ---------------------------------------------------------------------------
// A5 — "An expansion cycle is detected with the cycle named."
// ---------------------------------------------------------------------------

#[test]
fn a5_two_variable_cycle_is_detected_with_the_cycle_named() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("A", "$(B)"), ("B", "$(A)")]));
    let error = stack.resolve("A").expect_err("A -> B -> A is a cycle");
    let diag = error.diagnostic();
    assert_eq!(diag.code(), Code::new(414), "HBR-0414");
    assert!(
        diag.message().contains("A -> B -> A"),
        "the cycle path is named: {diag:?}"
    );
}

#[test]
fn a5_self_reference_without_inherited_is_a_cycle() {
    let mut stack = SettingsStack::new();
    stack.push_layer("target", layer(&[("FLAGS", "$(FLAGS) -O2")]));
    let error = stack
        .resolve("FLAGS")
        .expect_err("self-reference is a cycle");
    assert_eq!(error.diagnostic().code(), Code::new(414));
    assert!(
        error.diagnostic().message().contains("FLAGS -> FLAGS"),
        "the self-cycle is named: {error}"
    );
}

#[test]
fn a5_inherited_is_the_sanctioned_way_to_extend_a_value() {
    let mut stack = SettingsStack::new();
    stack.push_layer("project", layer(&[("FLAGS", "-O0")]));
    stack.push_layer("target", layer(&[("FLAGS", "$(inherited) -O2")]));
    assert_eq!(
        stack.resolve("FLAGS").expect("resolves").expect("defined"),
        "-O0 -O2",
        "$(inherited) resolves instead of reporting a cycle"
    );
}

// ---------------------------------------------------------------------------
// T2 — the resolved-settings render is golden-stable across runs and
// checkout roots (the settings analog of the HM-18 dump golden): a fixed
// fixture workspace, fully resolved, rendered as deterministic JSON.
// ---------------------------------------------------------------------------

/// The composed demo stack of the T2 fixture (the example's shape).
fn demo_fixture() -> (SettingsStack, SettingsContext) {
    let project = Project::new("HelloApp").with_settings(layer(&[
        ("PRODUCT_NAME", "HelloApp"),
        (
            "PRODUCT_BUNDLE_IDENTIFIER",
            "dev.example.$(PRODUCT_NAME:rfc1034identifier)",
        ),
        ("OTHER_LDFLAGS", "-framework AppKit"),
    ]));
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["Sources/HelloApp/Hello.swift".to_owned()],
    )
    .with_settings(layer(&[
        ("OTHER_LDFLAGS", "$(inherited) -lobjc"),
        (
            "OTHER_LDFLAGS[sdk=macosx][arch=arm64]",
            "$(inherited) -lPeregrineSupport",
        ),
        ("PRODUCT_MODULE_NAME", "$(PRODUCT_NAME:c99extidentifier)"),
    ]));
    let mut cli = BTreeMap::new();
    cli.insert("SWIFT_VERSION".to_owned(), "6.0".to_owned());
    let context = SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64");
    (
        target_settings_stack(&project, &target, &context, &cli),
        context,
    )
}

#[test]
fn t2_resolved_settings_render_is_golden_stable() {
    let (stack, context) = demo_fixture();
    let mut resolved = BTreeMap::new();
    for var in [
        "PRODUCT_NAME",
        "PRODUCT_MODULE_NAME",
        "PRODUCT_BUNDLE_IDENTIFIER",
        "OTHER_LDFLAGS",
        "SWIFT_VERSION",
        "MACOSX_DEPLOYMENT_TARGET",
        "SRCROOT",
        "BUILT_PRODUCTS_DIR",
        "CONFIGURATION_BUILD_DIR",
        "OBJROOT",
        "TEMP_DIR",
        "DERIVED_FILE_DIR",
    ] {
        let value = stack
            .resolve_for(var, &context)
            .expect("every fixture setting resolves")
            .unwrap_or_else(|| panic!("{var} resolves in the fixture"));
        assert!(!value.starts_with('/'), "{var}={value} stays relative (A4)");
        resolved.insert(var.to_owned(), value);
    }
    let value = serde_json::json!({ "resolved": resolved });
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/settings_expand_v1.json");
    golden_check_str(
        &golden,
        &serde_json::to_string_pretty(&value).expect("serializes"),
    )
    .expect("T2: the resolved settings match the golden");
}
