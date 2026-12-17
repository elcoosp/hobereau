//! HM-105 A1 pin (milestones/HM-105.md), quoted verbatim in a comment
//! above its test, plus the ld-block parse the A3 suggestions ride.

use std::path::PathBuf;

use hbr_diag::{Report, parse_text_diagnostics, render_report_json};

fn golden(name: &str, text: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name);
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("golden dir creatable");
        }
        std::fs::write(&path, text).expect("golden dir writable");
    } else {
        let stored = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("the {name} golden exists; refresh with HBR_UPDATE_GOLDENS=1: {error}")
        });
        assert_eq!(text, stored, "the {name} golden must be stable");
    }
}

// HM-105 A1: "Recorded swiftc and clang outputs parse into Diagnostics
// with exact spans, notes and fix-its (goldens)."
#[test]
fn a1_recorded_swiftc_and_clang_outputs_parse_into_diagnostics() {
    // The recorded captures (the classic human grammar the tools emit on
    // the macOS lane) parse into registry-shaped Diagnostics: exact
    // spans, attached notes, the recorded fix-it and the [-W...]
    // category. The goldens pin the whole report through the schema-
    // versioned JSON renderer.
    let clang = parse_text_diagnostics(include_str!("fixtures/hm105_clang_recorded.txt"))
        .expect("the recorded clang output reads");
    let swiftc = parse_text_diagnostics(include_str!("fixtures/hm105_swiftc_recorded.txt"))
        .expect("the recorded swiftc output reads");

    let mut report = Report::new();
    for diagnostic in clang.iter().cloned().chain(swiftc.iter().cloned()) {
        report.push(diagnostic);
    }
    let json = render_report_json(&report);

    // Deterministic: the same recorded bytes render the same JSON.
    let mut again = Report::new();
    for diagnostic in clang.iter().cloned().chain(swiftc.iter().cloned()) {
        again.push(diagnostic);
    }
    assert_eq!(
        json,
        render_report_json(&again),
        "the render is deterministic"
    );

    golden("hm105_diag_json_v1.txt", &json);

    // The substance the pin names is present in the parse.
    assert!(
        json.contains("did you mean 'tintColor'?"),
        "notes render: {json}"
    );
    assert!(
        json.contains("tintColor"),
        "the recorded fix-it renders: {json}"
    );
    assert!(
        json.contains("-Wunused-variable"),
        "categories render: {json}"
    );

}

// HM-105 scope: the ld undefined-symbol block parses for the A3
// suggestions.
#[test]
fn the_ld_undefined_symbol_block_parses() {
    let parsed = hbr_diag::parse_undefined_symbols(include_str!("fixtures/hm105_ld_undefined.txt"))
        .expect("the recorded ld block reads");
    assert_eq!(parsed.arch, "arm64");
    assert_eq!(parsed.symbols.len(), 2);
    assert_eq!(
        parsed.symbols[0].symbol, "_OBJC_CLASS_$_DateFormatter",
        "the mangled ObjC class symbol rides as printed"
    );
}
