//! HM-105 pins A2, A3 and A4 (milestones/HM-105.md), each quoted
//! verbatim in a comment above the test that encodes it, plus the
//! per-category `-Werror` policy test. Every input is a recorded
//! fixture; every render is deterministic, ASCII, escape-free.

use std::path::PathBuf;

use hbr_diag::{Diagnostic, parse_text_diagnostics, parse_undefined_symbols};
use hbr_tui::{
    Baseline, CountedDiagnostic, check_ratchet, dedupe, enforce_category_policy, parse_baseline,
    parse_tbd_index, render_baseline, render_counted, render_suggestions, warning_keys,
};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .expect("the recorded fixture reads")
}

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

fn parse(name: &str) -> Vec<Diagnostic> {
    parse_text_diagnostics(&fixture(name)).expect("the recorded output reads")
}

// HM-105 A2: "Duplicate diagnostics from shared headers across TUs are
// emitted once with an occurrence count."
#[test]
fn a2_duplicate_diagnostics_across_tus_are_emitted_once_with_a_count() {
    // Three recorded compilation units compile the same shared header;
    // the header warning carries the same location and message in all
    // three, the TU-local warnings differ.
    let streams: Vec<Vec<Diagnostic>> = ["hm105_tu1.txt", "hm105_tu2.txt", "hm105_tu3.txt"]
        .iter()
        .map(|name| parse(name))
        .collect();
    let counted: Vec<CountedDiagnostic> = dedupe(&streams);

    assert_eq!(counted.len(), 4, "one shared group + three TU-local groups");
    let shared = counted
        .iter()
        .find(|entry| entry.occurrences == 3)
        .expect("the shared-header warning");
    assert_eq!(shared.diagnostic.message(), "'deprecated' is deprecated");
    assert_eq!(
        shared.occurrences, 3,
        "A2: emitted once with the occurrence count"
    );

    // Deterministic: a second fold yields the same bytes.
    let text = render_counted(&counted);
    assert_eq!(
        text,
        render_counted(&dedupe(&streams)),
        "the fold is deterministic"
    );
    assert!(
        !text.bytes().any(|byte| byte == 0x1b),
        "the render carries no escape sequences: {text}"
    );
    assert!(text.contains("(x3)"), "the count renders: {text}");
    golden("hm105_deduped_v1.txt", &text);
}

// HM-105 A4: "The warnings baseline ratchet fails only on new warnings
// (fixture)."
#[test]
fn a4_the_warnings_baseline_ratchet_fails_only_on_new_warnings() {
    // The checked-in baseline carries the shared-header warning (plus a
    // retired one); the run records the shared warning three times and
    // three TU-local warnings.
    let baseline: Baseline = parse_baseline(&fixture("hm105_baseline_v1.ndjson"))
        .expect("the checked-in baseline reads");
    let streams: Vec<Vec<Diagnostic>> = ["hm105_tu1.txt", "hm105_tu2.txt", "hm105_tu3.txt"]
        .iter()
        .map(|name| parse(name))
        .collect();
    let current: Vec<String> = streams
        .iter()
        .flat_map(|stream| warning_keys(stream))
        .collect();

    let outcome = check_ratchet(&current, &baseline);
    assert!(
        !outcome.passes(),
        "the run carries new warnings, so it fails: {outcome:?}"
    );
    assert_eq!(outcome.total, 6, "three shared + three local warnings");
    assert_eq!(
        outcome.carried, 3,
        "A4: only the baseline-carried ones stay silent"
    );
    assert_eq!(
        outcome.new_warnings.len(),
        3,
        "A4: only NEW warnings fail the run"
    );
    assert!(
        outcome
            .new_warnings
            .iter()
            .all(|key| key.contains("unused variable 'i'")),
        "the new warnings are exactly the TU-local ones: {outcome:?}"
    );

    // The pass case: re-arming the baseline with the current keys makes
    // the same run green — and the rendered baseline round-trips.
    let next = render_baseline(&current);
    let rearmed: Baseline = parse_baseline(&next).expect("the rendered baseline reads");
    let outcome = check_ratchet(&current, &rearmed);
    assert!(
        outcome.passes(),
        "A4: the re-armed ratchet fails on nothing"
    );
    assert_eq!(outcome.carried, 6, "everything is carried now");

    // The refusal: a hand-edited baseline line refuses typed (HBR-2307).
    let error = parse_baseline("not json at all\n").expect_err("refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2307");
}

// HM-105 A3: "Undefined-symbol link errors suggest candidate frameworks
// and libraries from the SDK tbd index (golden)."
#[test]
fn a3_undefined_symbol_errors_suggest_candidate_frameworks() {
    // The recorded tbd stubs are the export index; the recorded ld block
    // is the link error.
    let coregraphics = fixture("hm105_tbd_coregraphics.txt");
    let foundation = fixture("hm105_tbd_foundation.txt");
    let index = parse_tbd_index(&[coregraphics.as_str(), foundation.as_str()])
        .expect("the recorded stubs read");

    let ld = ld_fixture();
    let parsed = parse_undefined_symbols(&ld).expect("the recorded ld block reads");
    let text = render_suggestions(&parsed.symbols, &index);

    assert!(
        text.contains("Foundation (near): NSDateFormatter"),
        "A3: the near class candidate is suggested: {text}"
    );
    assert!(
        text.contains("CoreGraphics (near): _CGColorSpaceCreateDeviceRGB"),
        "A3: the near symbol candidate is suggested: {text}"
    );
    assert!(
        !text.bytes().any(|byte| byte == 0x1b),
        "the suggestions carry no escape sequences: {text}"
    );
    golden("hm105_suggestions_v1.txt", &text);
}

fn ld_fixture() -> String {
    // The ld block is recorded in hbr-diag's fixture tree (the A3 input
    // the parsers own); the dashboard reads the same bytes.
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../hbr-diag/tests/fixtures/hm105_ld_undefined.txt"),
    )
    .expect("the recorded ld block reads")
}

// HM-105 scope: the per-category -Werror policy escalates only the
// categories in the policy set.
#[test]
fn per_category_werror_escalates_only_the_policy_set() {
    let stream = parse("hm105_tu1.txt");
    let policy: std::collections::BTreeSet<String> = ["-Wunused-variable".to_owned()].into();
    let escalated = enforce_category_policy(&stream, &policy);
    assert_eq!(escalated.len(), stream.len(), "no diagnostic is dropped");
    assert!(
        escalated
            .iter()
            .any(|d| d.severity() == hbr_diag::Severity::Error
                && d.message().contains("unused variable")),
        "the policy category escalates to error"
    );
    assert!(
        escalated
            .iter()
            .any(|d| d.severity() == hbr_diag::Severity::Warning
                && d.message().contains("'deprecated' is deprecated")),
        "warnings outside the policy stay warnings"
    );
}
