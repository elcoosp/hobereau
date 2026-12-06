//! HM-06 demo: severity levels, source labels with snippet rendering, the
//! append-only JSON schema v1, SARIF 2.1.0, LSP/BSP JSON, the data-driven
//! registry (`from_registry`) and generated code constants.
//!
//! Run with: `cargo run -p hbr-diag --example diag_snippets`

use std::str::FromStr;

use hbr_diag::{
    Code, Diagnostic, Report, Severity, SourceMap, Span, render_human_colored, render_json,
    render_lsp, render_sarif,
};

fn main() {
    let app_source = "func main() {\n    let app = App()\n    print(app)\n}\n";
    let sources = vec![("src/app.swift", SourceMap::new("src/app.swift", app_source))];

    // A labeled diagnostic: the primary span is underlined in the snippet.
    let collision = Diagnostic::new(
        Code::from_str("HBR-0012").unwrap(),
        "path token collides on a case-insensitive volume: @repo/src/App.swift vs \
         @repo/src/app.swift",
        "rename one of the two paths so they differ beyond case",
    )
    .with_severity(Severity::Warning)
    .with_label(
        Span::new("src/app.swift", 2, 9, 2, 12),
        "the second path differs only by case",
        true,
    )
    .with_label(
        Span::new("src/app.swift", 3, 10, 3, 13),
        "the first path registered here",
        false,
    )
    .with_note("the volume folds case; only one of the two can exist")
    .with_context("existing", "@repo/src/App.swift")
    .with_context("new", "@repo/src/app.swift")
    .with_context("origin", "hbr-fs");

    println!("=== human snippet (colored here; NO_COLOR disables it) ===");
    println!("{}", render_human_colored(&collision, &sources, true));

    println!("=== JSON schema v1 (append-only) ===");
    println!("{}", render_json(&collision));

    // A report renders as SARIF 2.1.0 — the primary span becomes a region.
    let mut report = Report::new();
    report.push(collision.clone());
    report.push(
        Diagnostic::from_registry(
            Code::from_str("HBR-0003").unwrap(),
            &[("token", "src/app/main.swift")],
        )
        .expect("registry template renders"),
    );
    println!("=== SARIF 2.1.0 ===");
    println!("{}", render_sarif(&report));

    println!("=== LSP/BSP diagnostic JSON (0-based range) ===");
    println!("{}", render_lsp(&collision));

    // The generated constants come straight from the registry.
    println!(
        "generated constants: FS_INVALID_TOKEN={}, FS_TOKEN_COLLISION={}, XTASK_GATE_FAILED={}",
        hbr_diag::codes::FS_INVALID_TOKEN,
        hbr_diag::codes::FS_TOKEN_COLLISION,
        hbr_diag::codes::XTASK_GATE_FAILED,
    );

    // Report exit codes: 0 clean, 1 errors, 2 usage.
    let mut usage = Report::new();
    usage.mark_usage();
    println!(
        "exit codes: clean={} errors={} usage={}",
        Report::new().exit_code(),
        report.exit_code(),
        usage.exit_code(),
    );
}
