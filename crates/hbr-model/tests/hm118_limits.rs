//! HM-118 A2 limits tests for the build-settings expansion (HM-55 bundle
//! settings path).
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_model::SettingsStack::resolve` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::collections::BTreeMap;

use hbr_model::SettingsStack;

#[test]
fn an_overdeep_expansion_chain_refuses_at_the_depth_limit() {
    let mut values = BTreeMap::new();
    for index in 0..100 {
        values.insert(format!("V{index}"), format!("$(V{})", index + 1));
    }
    values.insert("V100".to_owned(), "leaf".to_owned());
    let mut stack = SettingsStack::new();
    stack.push_layer("project", values);
    let error = stack
        .resolve("V0")
        .expect_err("the expansion chain crosses the depth limit");
    assert!(
        error.to_string().contains("depth"),
        "the refusal names the depth limit: {error}"
    );
}

#[test]
fn a_settings_cycle_refuses_typed() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("A".to_owned(), "$(B)".to_owned()),
            ("B".to_owned(), "$(A)".to_owned()),
        ]),
    );
    let error = stack.resolve("A").expect_err("A -> B -> A is a cycle");
    assert!(
        error.to_string().contains("cycle"),
        "the refusal names the cycle: {error}"
    );
}
