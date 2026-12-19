//! HM-01 A2 demo (docs/ARCHITECTURE.md §12): "Every diagnostic renders to
//! both human text and a golden-stable JSON object containing code, message,
//! remediation."
//!
//! Run with: `cargo run -p hbr-diag --example diag_render`

use std::str::FromStr;

use hbr_diag::{Code, Diagnostic, Report};

fn main() {
    let invalid_code = Diagnostic::new(
        Code::from_str("HBR-0002").unwrap(),
        "diagnostic code is invalid: HBR-0023",
        "use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml",
    )
    .with_context("detail", "HBR-0023 is outside the registered range")
    .with_context("origin", "hbr-diag");

    let registry_error = hbr_diag::DiagError::Registry("duplicate code HBR-0009".to_owned());
    let diag_from_error = registry_error.diagnostic();

    let mut report = Report::new();
    report.push(invalid_code);
    report.push(diag_from_error);

    println!("{}", hbr_diag::render_report_human(&report));
    println!("---");
    println!("{}", hbr_diag::render_report_json(&report));
}
