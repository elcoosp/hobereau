//! Settings-stack contract tests.
//!
//! The v1 HM-07 A2 subset (flat `$(VAR)` / `$(VAR:identifier)` expansion,
//! no recursion) was refactored by HM-19 into the full build-settings
//! stack — semantics verified against the open-source Swift Build sources
//! (docs/adr/0016). The pins that survive the refactor are kept; the ones
//! it supersedes (one-level expansion, `$$` as two literal dollars) are
//! replaced here and in `tests/hm19_pins.rs`.

use std::collections::BTreeMap;

use hbr_diag::Code;
use hbr_model::SettingsStack;

fn layer(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// project → target → config → CLI overrides, in ascending precedence.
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
fn a_plain_reference_resolves_the_highest_precedence_layer() {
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
fn the_identifier_modifier_sanitizes_the_value() {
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
fn an_unknown_modifier_is_a_typed_diagnostic_not_a_panic() {
    let stack = stack();
    // `quote` is supported since HM-19; a genuinely unknown modifier fails
    // closed with the dedicated code (HM-19 A2).
    let error = stack
        .expand("$(PRODUCT_NAME:awkward)")
        .expect_err("unsupported modifier must fail");
    let diag = error.diagnostic();
    assert_eq!(diag.code(), Code::new(413), "registered HBR-0413");
    assert!(
        diag.message().contains("PRODUCT_NAME:awkward"),
        "the failing reference is named: {diag:?}"
    );
    assert!(
        !diag.remediation().is_empty(),
        "remediation is present: {diag:?}"
    );
}

#[test]
fn an_unknown_variable_is_a_typed_diagnostic() {
    let stack = SettingsStack::new();
    let error = stack
        .expand("value=$(MISSING_VAR)")
        .expect_err("unknown variable must fail");
    assert_eq!(error.diagnostic().code(), Code::new(402), "HBR-0402");
    assert!(
        error.diagnostic().message().contains("MISSING_VAR"),
        "the missing variable is named: {error}"
    );
}

#[test]
fn an_unterminated_reference_is_a_typed_diagnostic() {
    let stack = stack();
    let error = stack
        .expand("prefix-$(PRODUCT_NAME")
        .expect_err("unterminated reference must fail");
    assert_eq!(error.diagnostic().code(), Code::new(402));
    let error = stack
        .expand("$()")
        .expect_err("an empty macro name is a parse error");
    assert_eq!(error.diagnostic().code(), Code::new(402));
}

#[test]
fn substituted_values_expand_recursively() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        layer(&[("OUTER", "$(INNER)"), ("INNER", "kept")]),
    );
    assert_eq!(
        stack.expand("$(OUTER)").expect("expands"),
        "kept",
        "HM-19 replaces the v1 one-level subset with recursive expansion guarded by cycle detection"
    );
}

#[test]
fn literal_dollars_pass_through_and_double_dollar_escapes() {
    let stack = stack();
    // Swift Build: "$$" is an escape for "$"; a $ followed by anything
    // other than `(`, `{` or another `$` is literal.
    assert_eq!(
        stack.expand("cost: $5 and $$ and $").expect("expands"),
        "cost: $5 and $ and $",
        "$$ escapes to a single literal $"
    );
    let error = stack
        .expand("\\$(not-a-ref)")
        .expect_err("backslash is not an escape; the reference is looked up and unknown");
    assert_eq!(error.diagnostic().code(), Code::new(402));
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
