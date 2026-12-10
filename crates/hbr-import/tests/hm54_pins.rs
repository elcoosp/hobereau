//! HM-54 pins: A2 and A3, quoted verbatim, exercised over the checked-in
//! `fixtures/import-report/` fixture set (the known-unsupported fixtures)
//! through the real importer seams. A1 (init) lives in the `hbr-cli` pin
//! tests — it is a CLI-surface pin.

use std::path::PathBuf;

use hbr_import::analyze;

/// HM-54 A2, quoted verbatim: "The import report enumerates each
/// unsupported feature with its HBR code, planned milestone and
/// workaround; every known-unsupported fixture is reported."
///
/// Every fixture under `fixtures/import-report/` is analyzed; the
/// expected (code, evidence-fragment) pairs must each appear, and no
/// unexpected finding may appear (P2: enumeration is exact, never padded).
#[test]
fn a2_every_known_unsupported_fixture_is_reported_with_code_milestone_and_workaround() {
    let expected: &[(&str, &[(&str, &str)])] = &[
        (
            "swiftpm-plugins",
            &[("HBR-2901", "Package.swift target GenPlugin")],
        ),
        (
            "swiftpm-platforms",
            &[
                ("HBR-2902", "Package.swift platform ios"),
                ("HBR-2902", "Package.swift platform tvos"),
            ],
        ),
        (
            "swiftpm-macro",
            &[("HBR-3101", "Package.swift target MyMacro")],
        ),
        (
            "swiftpm-resources",
            &[(
                "HBR-2903",
                "Package.swift target Shiny resource Assets/ShinyAssets.xcassets",
            )],
        ),
        ("swiftpm-clean", &[]),
        (
            "xcodeproj-signing",
            &[
                ("HBR-2904", "project setting CODE_SIGN_IDENTITY"),
                ("HBR-2904", "project setting DEVELOPMENT_TEAM"),
                ("HBR-2904", "target ProApp setting CODE_SIGN_ENTITLEMENTS"),
                (
                    "HBR-2801",
                    "target ProApp script phase \"Generate Sources\"",
                ),
                ("HBR-2903", "target ProApp resource @repo/Assets.xcassets"),
                (
                    "HBR-2907",
                    "target ProApp resource @repo/LaunchScreen.storyboard",
                ),
            ],
        ),
        ("xcodeproj-clean", &[]),
    ];

    let mut checked = 0_usize;
    for (fixture, expected_findings) in expected {
        let report = analyze(&fixtures_root().join(fixture), fixture)
            .unwrap_or_else(|error| panic!("fixture {fixture} must analyze: {error}"));
        let got: Vec<(&str, &str)> = report
            .findings
            .iter()
            .map(|finding| (finding.code.as_str(), finding.evidence.as_str()))
            .collect();
        assert_eq!(
            got.len(),
            expected_findings.len(),
            "fixture {fixture}: findings must match the expected set exactly, got {got:?}"
        );
        for (code, evidence_fragment) in *expected_findings {
            assert!(
                got.iter().any(|(got_code, got_evidence)| got_code == code
                    && got_evidence.contains(evidence_fragment)),
                "fixture {fixture}: expected {code} naming {evidence_fragment:?} in {got:?}"
            );
            checked += 1;
        }
        // A2's shape: every finding names its HBR code, its planned
        // milestone and a workaround; blocked findings carry a blocked
        // severity, gated ones a gated one.
        for finding in &report.findings {
            assert!(finding.code.starts_with("HBR-"));
            assert!(finding.milestone.starts_with("HM-"));
            assert_ne!(finding.workaround, "");
            assert!(
                finding.severity == "blocked" || finding.severity == "gated",
                "severity must be blocked|gated, got {}",
                finding.severity
            );
        }
    }
    assert_eq!(checked, 11, "every expected finding must have been checked");
}

/// HM-54 A3, quoted verbatim: "Report output is deterministic."
///
/// Two analyses of the same input produce byte-identical human and JSON
/// output; the findings array is sorted by (code, evidence).
#[test]
fn a3_report_output_is_deterministic() {
    for fixture in ["swiftpm-platforms", "xcodeproj-signing", "swiftpm-clean"] {
        let first = analyze(&fixtures_root().join(fixture), fixture).expect("first analysis");
        let second = analyze(&fixtures_root().join(fixture), fixture).expect("second analysis");
        assert_eq!(first, second, "fixture {fixture}: reports must be equal");

        let first_human = first.render_human();
        let second_human = second.render_human();
        assert_eq!(
            first_human, second_human,
            "fixture {fixture}: human output is deterministic"
        );

        let first_json = serde_json::to_string_pretty(&first.report_json()).expect("json");
        let second_json = serde_json::to_string_pretty(&second.report_json()).expect("json");
        assert_eq!(
            first_json, second_json,
            "fixture {fixture}: JSON output is deterministic"
        );

        let mut sorted: Vec<(String, String)> = first
            .findings
            .iter()
            .map(|finding| (finding.code.clone(), finding.evidence.clone()))
            .collect();
        sorted.sort();
        let unsorted: Vec<(String, String)> = first
            .findings
            .iter()
            .map(|finding| (finding.code.clone(), finding.evidence.clone()))
            .collect();
        assert_eq!(unsorted, sorted, "fixture {fixture}: findings are sorted");
    }
}

/// The readiness score: no findings readies 100, gated findings cost 5
/// (verdict `gated`), blocked findings cost 20 (verdict `blocked`), and
/// the score floors at 0.
#[test]
fn readiness_scores_follow_the_documented_formula() {
    let clean = analyze(&fixtures_root().join("swiftpm-clean"), "swiftpm-clean").expect("clean");
    assert_eq!(clean.readiness.score, 100);
    assert_eq!(clean.readiness.verdict, "ready");

    let gated = analyze(&fixtures_root().join("swiftpm-macro"), "swiftpm-macro").expect("gated");
    assert_eq!(gated.readiness.score, 95);
    assert_eq!(gated.readiness.verdict, "gated");

    let blocked =
        analyze(&fixtures_root().join("swiftpm-plugins"), "swiftpm-plugins").expect("blocked");
    assert_eq!(blocked.readiness.score, 80);
    assert_eq!(blocked.readiness.verdict, "blocked");
}

/// The report JSON: the schema label, the sorted detected inputs and the
/// fixed field set ride through the serialization (A3's machine surface).
#[test]
fn report_json_carries_the_schema_label_and_sorted_detected_list() {
    let report = analyze(&fixtures_root().join("xcodeproj-signing"), "demo").expect("analysis");
    let value = report.report_json();
    assert_eq!(value["schema"], "import-report-v1");
    assert_eq!(value["root"], "demo");
    let detected = value["detected"].as_array().expect("detected array");
    assert_eq!(detected.len(), 1);
    assert_eq!(detected[0]["kind"], "xcodeproj");
    let readiness = value["readiness"].as_object().expect("readiness object");
    assert!(readiness.contains_key("score"));
    assert!(readiness.contains_key("verdict"));
    // Deterministic serialization: two calls give the same bytes.
    let again = serde_json::to_string_pretty(&report.report_json()).expect("json");
    let twice = serde_json::to_string_pretty(&report.report_json()).expect("json");
    assert_eq!(again, twice);
}

/// The analysis root of the checked-in fixture set.
fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/import-report")
        .canonicalize()
        .expect("fixtures/import-report exists")
}
