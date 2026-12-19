//! HM-06 diagnostics-v2 contract tests.
//!
//! Plan pins (milestones/HM-06.md, quoted verbatim):
//! - A1: "Every registered code constant is generated from registry.toml;
//!   adding a code requires editing only the registry."
//! - A2: "A diagnostic with labels renders a source snippet with the
//!   primary span underlined in human output and as a SARIF region in SARIF
//!   output; both are golden-stable."
//! - A3: "Registry validation reads crate-to-block ownership from the
//!   registry itself; no crate name is hard-coded in hbr-diag."
//! - A4: "Diagnostic to JSON to Diagnostic round-trips losslessly."

use std::path::PathBuf;
use std::str::FromStr;

use hbr_diag::{Code, Diagnostic, Report, Severity, SourceMap, Span};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn write_or_compare(name: &str, rendered: &str) {
    let path = golden_dir().join(name);
    let rendered = format!("{rendered}\n");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden_dir()).expect("golden dir");
        std::fs::write(&path, rendered).expect("golden write");
        return;
    }
    let golden = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("golden {name} exists; refresh with HBR_UPDATE_GOLDENS=1"));
    assert_eq!(rendered, golden, "render must be golden-stable: {name}");
}

/// The labeled fixture for A2: two tokens colliding beyond case, the
/// primary label on the second occurrence, one note, one fix.
fn labeled_fixture() -> Diagnostic {
    Diagnostic::new(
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
        Span::new("src/App.swift", 6, 9, 6, 12),
        "the first path registered here",
        false,
    )
    .with_note("the volume folds case; only one of the two can exist")
    .with_context("existing", "@repo/src/App.swift")
    .with_context("new", "@repo/src/app.swift")
    .with_context("origin", "hbr-fs")
}

const SOURCE_APP: &str = "func main() {\n    let app = App()\n    let other = 1\n}\n";
const SOURCE_APP_UPPER: &str = "func main() {\n    let x = 1\n    let app2 = App()\n    let more = 2\n    let appX = App()\n}\n";

fn sources() -> Vec<(&'static str, &'static str)> {
    vec![
        ("src/app.swift", SOURCE_APP),
        ("src/App.swift", SOURCE_APP_UPPER),
    ]
}

/// A1: every registry code has a generated constant, and the checked-in
/// `codes.rs` is exactly what the codegen produces from registry.toml —
/// adding a code requires editing only the registry and regenerating.
#[test]
fn a1_generated_codes_match_the_registry() {
    // "Every registered code constant is generated from registry.toml;
    // adding a code requires editing only the registry."
    let registry_text =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/registry.toml"))
            .expect("registry.toml next to the manifest");
    let generated = hbr_diag::generate_codes(&registry_text).expect("embedded registry parses");
    let checked_in = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/codes.rs"))
        .expect("checked-in codes.rs");
    assert_eq!(
        generated, checked_in,
        "codes.rs is the registry codegen output"
    );

    // Every registered code appears as a constant pair (code + message).
    for entry in hbr_diag::registry().entries() {
        let raw = entry.code().raw();
        assert!(
            generated.contains(&format!(": u16 = {raw};")),
            "constant for {} exists in the generated file",
            entry.code()
        );
    }
}

/// A1 (consumer side): the generated constants are the ones crates use —
/// hbr-fs's error mapping reads its codes from `hbr_diag::codes`.
#[test]
fn a1_crates_consume_the_generated_constants() {
    // The hbr-fs seam is pinned in hbr-fs; here we pin the constants it
    // consumes are correct: FS_INVALID_TOKEN == 3 with the registry message.
    assert_eq!(hbr_diag::codes::FS_INVALID_TOKEN, 3);
    assert_eq!(
        hbr_diag::codes::FS_INVALID_TOKEN_MESSAGE,
        "path token is not repo-relative: {token}"
    );
    assert_eq!(hbr_diag::codes::DIAG_REGISTRY_INVALID, 1);
    assert_eq!(hbr_diag::codes::XTASK_GATE_FAILED, 1004);
}

/// A3: ownership comes from the registry's own [[block]] tables — an
/// unknown crate is rejected, a code outside its crate's declared block is
/// rejected, and no crate name is hard-coded in the Rust sources.
#[test]
fn a3_block_ownership_is_read_from_the_registry() {
    // "Registry validation reads crate-to-block ownership from the registry
    // itself; no crate name is hard-coded in hbr-diag."
    let registry_text =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/registry.toml"))
            .expect("registry.toml next to the manifest");

    // A code outside every declared block: unknown crate row.
    let bad_owner = registry_text.replacen(
        "code = \"HBR-0003\"\nname = \"invalid_token\"\ncrate = \"hbr-fs\"",
        "code = \"HBR-0003\"\nname = \"invalid_token\"\ncrate = \"hbr-nope\"",
        1,
    );
    let error = hbr_diag::Registry::load(&bad_owner).expect_err("unknown crate rejected");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");

    // A code inside the registry but outside its crate's declared block.
    let out_of_block = registry_text.replacen("code = \"HBR-0003\"", "code = \"HBR-0500\"", 1);
    let error = hbr_diag::Registry::load(&out_of_block).expect_err("out-of-block code rejected");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");

    // Structural: no crate name literal survives in the registry module's
    // production code (the #[cfg(test)] tail may use crate names as data).
    let registry_source =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/registry.rs"))
            .expect("registry.rs");
    let production = registry_source
        .split("#[cfg(test)]")
        .next()
        .unwrap_or_default();
    for hard_coded in ["\"hbr-fs\"", "\"hbr-cas\"", "\"hbr-graph\"", "\"xtask\""] {
        assert!(
            !production.contains(hard_coded),
            "no crate name may be hard-coded in hbr-diag production code: {hard_coded}"
        );
    }
}

/// A2: the labeled fixture renders a snippet with the primary span
/// underlined, golden-stable (pinned colorless so the golden is stable
/// across CI environments).
#[test]
fn a2_human_snippet_render_is_golden_stable() {
    // "A diagnostic with labels renders a source snippet with the primary
    // span underlined in human output"
    let maps: Vec<(&str, SourceMap)> = sources()
        .into_iter()
        .map(|(file, text)| (file, SourceMap::new(file, text)))
        .collect();
    let rendered = hbr_diag::render_human_colored(&labeled_fixture(), &maps, false);
    assert!(
        rendered.contains("let app = App()"),
        "the primary span's source line is in the snippet: {rendered}"
    );
    assert!(
        rendered.contains("^^^"),
        "the primary span is underlined with carets: {rendered}"
    );
    write_or_compare("diag_snippet.txt", &rendered);
}

/// A2: the same fixture renders a SARIF 2.1.0 log with a region for the
/// primary span, golden-stable.
#[test]
fn a2_sarif_render_is_golden_stable() {
    // "...and as a SARIF region in SARIF output; both are golden-stable."
    let mut report = Report::new();
    report.push(labeled_fixture());
    let sarif = hbr_diag::render_sarif(&report);
    let value: serde_json::Value = serde_json::from_str(&sarif).expect("valid JSON");
    assert_eq!(value["version"], "2.1.0");
    let result = &value["runs"][0]["results"][0];
    assert_eq!(result["ruleId"], "HBR-0012");
    assert_eq!(result["level"], "warning");
    let region = &result["locations"][0]["physicalLocation"]["region"];
    assert_eq!(region["startLine"], 2);
    assert_eq!(region["startColumn"], 9);
    assert_eq!(region["endLine"], 2);
    assert_eq!(region["endColumn"], 12);
    write_or_compare("diag_sarif.json", &sarif);
}

/// A4: a fully-populated diagnostic round-trips through serde JSON
/// losslessly (severity, labels, notes, fix, related, context).
#[test]
fn a4_diagnostic_round_trips_losslessly() {
    // "Diagnostic to JSON to Diagnostic round-trips losslessly."
    let mut related = Report::new();
    related.push(Diagnostic::new(
        Code::from_str("HBR-0003").unwrap(),
        "path token is not repo-relative: /abs",
        "use paths that are relative to the worktree root",
    ));
    let diagnostic = labeled_fixture()
        .with_fix(
            "rename src/app.swift to src/App2.swift",
            Span::new("src/app.swift", 2, 9, 2, 12),
            "App2",
        )
        .with_related(related.diagnostics()[0].clone())
        .with_context("span", "primary");
    let json = serde_json::to_string(&diagnostic).expect("serialize");
    let back: Diagnostic = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(diagnostic, back, "round-trip preserves every field");

    // The rendered JSON keeps the v1 shape: sorted context, severity first.
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(value["severity"], "warning");
    assert_eq!(value["labels"][0]["primary"], true);
    assert_eq!(
        value["fix"]["title"],
        "rename src/app.swift to src/App2.swift"
    );
}

/// `from_registry` renders a diagnostic from the registry's own templates:
/// only the registry carries the text.
#[test]
fn from_registry_renders_the_registered_templates() {
    let code = Code::from_str("HBR-0003").unwrap();
    let diagnostic = hbr_diag::Diagnostic::from_registry(code, &[("token", "src/app/main.swift")])
        .expect("all placeholders satisfied");
    assert_eq!(
        diagnostic.message(),
        "path token is not repo-relative: src/app/main.swift"
    );
    assert_eq!(
        diagnostic.remediation(),
        "use paths that are relative to the worktree root with no '..' or absolute components"
    );
    assert_eq!(
        diagnostic.context().get("token").map(String::as_str),
        Some("src/app/main.swift")
    );

    // A missing placeholder argument is an error, never a silent {} leak.
    let error = hbr_diag::Diagnostic::from_registry(code, &[]).expect_err("missing arg");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");
}

/// Report severity counts, dedup, stable sort and the 0/1/2 exit-code
/// helper.
#[test]
fn report_counts_dedup_sorts_and_maps_exit_codes() {
    let mut report = Report::new();
    let warning = labeled_fixture();
    let error = Diagnostic::new(
        Code::from_str("HBR-0003").unwrap(),
        "path token is not repo-relative: /abs",
        "use paths that are relative to the worktree root",
    );
    report.push(warning.clone());
    report.push(error.clone());
    report.push(warning.clone());
    report.push(error.clone());
    assert_eq!(report.len(), 4);
    let counts = report.counts();
    assert_eq!(
        counts.get(&Severity::Warning),
        Some(&1),
        "dedup removes the repeat"
    );
    assert_eq!(counts.get(&Severity::Error), Some(&1));
    assert!(report.has_errors());
    assert_eq!(report.exit_code(), 1, "errors map to exit code 1");

    report.sort_stable();
    assert!(
        report.diagnostics()[0].code() <= report.diagnostics()[1].code(),
        "sorted by code"
    );

    let clean = Report::new();
    assert_eq!(clean.exit_code(), 0, "no diagnostics, no errors");

    let mut usage = Report::new();
    usage.mark_usage();
    usage.push(warning);
    assert_eq!(usage.exit_code(), 2, "usage errors map to exit code 2");
}

/// Severity maps to the SARIF levels and LSP numbers 1:1.
#[test]
fn severity_maps_to_sarif_and_lsp() {
    assert_eq!(Severity::Error.sarif_level(), "error");
    assert_eq!(Severity::Warning.sarif_level(), "warning");
    assert_eq!(Severity::Note.sarif_level(), "note");
    assert_eq!(
        Severity::Help.sarif_level(),
        "note",
        "SARIF has no help level"
    );
    assert_eq!(Severity::Error.lsp_severity(), 1);
    assert_eq!(Severity::Warning.lsp_severity(), 2);
    assert_eq!(Severity::Note.lsp_severity(), 3);
    assert_eq!(Severity::Help.lsp_severity(), 4);
}

/// `SourceMap` converts byte offsets to 1-based line/col lazily.
#[test]
fn source_map_maps_offsets_to_positions() {
    let map = SourceMap::new("src/app.swift", SOURCE_APP);
    let offset_of_app = SOURCE_APP.find("app").expect("needle");
    let (line, col) = map.line_col(offset_of_app);
    assert_eq!(line, 2, "second line is 1-based 2");
    assert_eq!(
        col, 9,
        "four spaces + 'let ' — the 'app' sits at column 9 (1-based)"
    );
}

/// The LSP/BSP rendering: 0-based range, numeric severity, stable order.
#[test]
fn lsp_render_uses_zero_based_ranges() {
    let json = hbr_diag::render_lsp(&labeled_fixture());
    let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(value["range"]["start"]["line"], 1, "LSP lines are 0-based");
    assert_eq!(
        value["range"]["start"]["character"], 8,
        "LSP columns are 0-based"
    );
    assert_eq!(value["severity"], 2, "warning maps to LSP 2");
    assert_eq!(value["code"], "HBR-0012");
}
