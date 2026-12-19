//! HM-118 A2 limits tests for the diagnostic registry loader.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_diag::Registry::load` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_diag::Registry;

#[test]
fn oversized_registry_refuses_typed() {
    let mut text = String::from("schema = 3\n");
    text.push_str(&"# pad\n".repeat(16 * 1024 * 1024 / 6 + 8));
    let error = Registry::load(&text).expect_err("the registry crosses the 16 MiB parse limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn malformed_toml_refuses_typed() {
    let error = Registry::load("not toml at all ===").expect_err("malformed registry TOML refuses");
    assert!(error.to_string().contains("parse") || error.to_string().contains("TOML"));
}
