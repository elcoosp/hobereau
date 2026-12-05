//! HM-01 renderer contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-01 A2): "Every diagnostic renders to
//! both human text and a golden-stable JSON object containing code, message,
//! remediation."

use std::path::PathBuf;
use std::str::FromStr;

use hbr_diag::{Code, Diagnostic, Report};

fn fixture_diagnostic() -> Diagnostic {
    Diagnostic::new(
        Code::from_str("HBR-0002").unwrap(),
        "diagnostic code is invalid: HBR-0023",
        "use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml",
    )
    .with_context("detail", "HBR-0023 is outside the registered range")
    .with_context("origin", "hbr-diag")
}

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/diag_render.json")
}

#[test]
fn a2_human_render_contains_code_message_remediation() {
    let diag = fixture_diagnostic();
    let text = hbr_diag::render_human(&diag);
    assert!(
        text.starts_with("HBR-0002: "),
        "code leads human output: {text:?}"
    );
    assert!(
        text.contains("diagnostic code is invalid: HBR-0023"),
        "message is present: {text:?}"
    );
    assert!(
        text.contains("remediation: use an HBR-4-digit code"),
        "remediation is present: {text:?}"
    );
    assert!(
        text.contains("note: detail = HBR-0023 is outside the registered range"),
        "context is rendered as sorted notes: {text:?}"
    );
}

#[test]
fn a2_json_render_has_code_message_remediation() {
    let value: serde_json::Value =
        serde_json::from_str(&hbr_diag::render_json(&fixture_diagnostic()))
            .expect("JSON render is valid JSON");
    assert_eq!(value["code"], "HBR-0002");
    assert_eq!(value["message"], "diagnostic code is invalid: HBR-0023");
    assert_eq!(
        value["remediation"],
        "use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml"
    );
    assert_eq!(value["context"]["origin"], "hbr-diag");
}

#[test]
fn a2_json_render_is_golden_stable() {
    let rendered = format!("{}\n", hbr_diag::render_json(&fixture_diagnostic()));
    let path = golden_path();
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).expect("golden dir exists");
        std::fs::write(&path, &rendered).expect("golden file is writable");
        return;
    }
    let golden = std::fs::read_to_string(&path)
        .expect("golden file exists; refresh with HBR_UPDATE_GOLDENS=1");
    assert_eq!(rendered, golden, "JSON render must be golden-stable");
}

#[test]
fn a2_json_context_is_sorted_and_repeatable() {
    let diag = Diagnostic::new(
        Code::from_str("HBR-0001").unwrap(),
        "diagnostic registry is invalid: duplicate code",
        "fix crates/hbr-diag/registry.toml",
    )
    .with_context("zeta", "later")
    .with_context("alpha", "earlier");

    let json = hbr_diag::render_json(&diag);
    let (alpha, zeta) = (json.find("\"alpha\""), json.find("\"zeta\""));
    assert!(
        alpha.is_some() && zeta.is_some(),
        "both context keys render: {json:?}"
    );
    assert!(
        alpha < zeta,
        "context keys render in sorted order: {json:?}"
    );

    let again = hbr_diag::render_json(&diag);
    assert_eq!(json, again, "repeated renders are byte-identical");
}

#[test]
fn a2_report_renders_every_diagnostic() {
    let mut report = Report::new();
    report.push(fixture_diagnostic());
    report.push(Diagnostic::new(
        Code::from_str("HBR-0001").unwrap(),
        "diagnostic registry is invalid: duplicate code",
        "fix crates/hbr-diag/registry.toml",
    ));

    let text = hbr_diag::render_report_human(&report);
    assert!(
        text.contains("HBR-0002: "),
        "first diagnostic renders: {text:?}"
    );
    assert!(
        text.contains("HBR-0001: "),
        "second diagnostic renders: {text:?}"
    );

    let json = hbr_diag::render_report_json(&report);
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON array");
    assert_eq!(
        value.as_array().map(Vec::len),
        Some(2),
        "one entry per diagnostic"
    );
}
