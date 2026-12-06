//! HM-07 settings-stack contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-07 A2): "Settings expansion
//! supports $(VAR) and $(VAR:identifier); an unsupported modifier produces a
//! typed HBR diagnostic, never a panic."

use std::collections::BTreeMap;

use hbr_model::SettingsStack;

fn layer(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// project → target → config → CLI overrides, in ascending precedence (§5.6).
fn stack() -> SettingsStack {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        layer(&[
            ("PRODUCT_NAME", "HelloApp"),
            ("BUNDLE_ID", "dev.example.hello"),
        ]),
    );
    stack.push_layer("target", layer(&[("PRODUCT_NAME", "HelloApp-target")]));
    stack.push_layer("config", layer(&[("PRODUCT_NAME", "HelloApp-config")]));
    stack.push_layer("cli", layer(&[("SWIFT_VERSION", "5.9")]));
    stack
}

#[test]
fn a2_plain_reference_resolves_the_highest_precedence_layer() {
    let stack = stack();
    assert_eq!(
        stack.expand("$(PRODUCT_NAME)").expect("expands"),
        "HelloApp-config",
        "config layer overrides project and target layers"
    );
    assert_eq!(
        stack.expand("$(BUNDLE_ID)").expect("expands"),
        "dev.example.hello",
        "variables absent from higher layers fall through to lower ones"
    );
    assert_eq!(
        stack.expand("$(SWIFT_VERSION)").expect("expands"),
        "5.9",
        "CLI layer resolves"
    );
}

#[test]
fn a2_identifier_modifier_sanitizes_the_value() {
    let mut stack = SettingsStack::new();
    stack.push_layer("project", layer(&[("APP_NAME", "Hello App (macOS)")]));
    // $(VAR:identifier) turns the value into a C-style identifier.
    assert_eq!(
        stack
            .expand("prefix-$(APP_NAME:identifier).bin")
            .expect("expands"),
        "prefix-Hello_App__macOS_.bin",
        "non [A-Za-z0-9_] characters are replaced with '_'"
    );
}

#[test]
fn a2_unsupported_modifier_is_a_typed_diagnostic_not_a_panic() {
    let stack = stack();
    let error = stack
        .expand("$(PRODUCT_NAME:quote)")
        .expect_err("unsupported modifier must fail");
    let diag = error.diagnostic();
    assert_eq!(diag.code().to_string(), "HBR-0402", "registered code");
    assert!(
        diag.message().contains("PRODUCT_NAME:quote"),
        "the failing reference is named: {diag:?}"
    );
    assert!(
        !diag.remediation().is_empty(),
        "remediation is present: {diag:?}"
    );
}

#[test]
fn a2_unknown_variable_is_a_typed_diagnostic() {
    let stack = SettingsStack::new();
    let error = stack
        .expand("value=$(MISSING_VAR)")
        .expect_err("unknown variable must fail");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");
    assert!(
        error.diagnostic().message().contains("MISSING_VAR"),
        "the missing variable is named: {error}"
    );
}

#[test]
fn a2_unterminated_reference_is_a_typed_diagnostic() {
    let stack = stack();
    let error = stack
        .expand("prefix-$(PRODUCT_NAME")
        .expect_err("unterminated reference must fail");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");
}

#[test]
fn a2_substituted_values_are_not_re_expanded() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        layer(&[("OUTER", "$(INNER)"), ("INNER", "kept-literal")]),
    );
    assert_eq!(
        stack.expand("$(OUTER)").expect("expands"),
        "$(INNER)",
        "the flat subset expands one level; substituted text stays literal"
    );
}

#[test]
fn a2_literal_dollars_pass_through() {
    let stack = stack();
    // The subset introduces a reference only at `$(`; `$` followed by any
    // other character stays literal, and there is no escape syntax.
    assert_eq!(
        stack.expand("cost: $5 and $$ and $").expect("expands"),
        "cost: $5 and $$ and $",
        "a $ not followed by ( is literal"
    );
    let error = stack
        .expand("\\$(not-a-ref)")
        .expect_err("backslash is not an escape; the reference is looked up and unknown");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0402");
}

#[test]
fn lookup_reports_the_resolved_layer_value() {
    let stack = stack();
    assert_eq!(
        stack.lookup("PRODUCT_NAME").expect("resolved"),
        "HelloApp-config"
    );
    assert!(stack.lookup("NOPE").is_none());
}
