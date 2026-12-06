//! HM-08 `Package.resolved` pin contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-08 A2): "`Package.resolved` pins
//! are honored; an unpinned remote dependency fails closed with an HBR
//! diagnostic in phase 1."

use hbr_swiftpm::PackageResolved;

/// The v2 schema (`swift-tools-version` 5.6+).
const V2: &str = r#"{
  "pins" : [
    {
      "identity" : "swift-argument-parser",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/apple/swift-argument-parser.git",
      "state" : {
        "revision" : "c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6",
        "version" : "1.2.3"
      }
    }
  ],
  "version" : 2
}"#;

/// The legacy v1 schema.
const V1: &str = r#"{
  "object" : {
    "pins" : [
      {
        "package" : "swift-log",
        "repositoryURL" : "https://github.com/apple/swift-log.git",
        "state" : {
          "revision" : "532d8b529501fb73a2455b179e8aaa96b35ab308",
          "version" : "1.4.4"
        }
      }
    ]
  },
  "version" : 1
}"#;

#[test]
fn a2_v2_pins_parse_with_identity_location_and_state() {
    let resolved = PackageResolved::from_json(V2).expect("v2 parses");
    assert_eq!(resolved.pins.len(), 1);
    let pin = &resolved.pins[0];
    assert_eq!(pin.identity, "swift-argument-parser");
    assert!(pin.location.contains("swift-argument-parser"));
    assert_eq!(pin.version.as_deref(), Some("1.2.3"));
    assert_eq!(
        pin.revision.as_deref(),
        Some("c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6"),
        "the revision pin is honored"
    );
}

#[test]
fn a2_v1_pins_parse_through_the_legacy_schema() {
    let resolved = PackageResolved::from_json(V1).expect("v1 parses");
    assert_eq!(resolved.pins.len(), 1);
    assert_eq!(resolved.pins[0].identity, "swift-log");
    assert_eq!(resolved.pins[0].version.as_deref(), Some("1.4.4"));
}

#[test]
fn a2_pin_lookup_matches_identity_or_location() {
    let v2 = PackageResolved::from_json(V2).expect("v2 parses");
    assert!(
        v2.pin_for("swift-argument-parser").is_some(),
        "lookup by identity"
    );
    assert!(
        v2.pin_for("https://github.com/apple/swift-argument-parser.git")
            .is_some(),
        "lookup by location"
    );
    assert!(v2.pin_for("swift-log").is_none(), "absent pin is None");
}

#[test]
fn a2_broken_resolved_files_fail_with_hbr_0503() {
    for broken in [
        "",
        "not json",
        r#"{"version": 2}"#,
        r#"{"pins": "nope", "version": 2}"#,
    ] {
        let error = PackageResolved::from_json(broken).expect_err("broken resolved");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0503",
            "resolved violations are HBR-0503: {error}"
        );
    }
}

#[test]
fn a2_identity_derives_from_the_url_like_swiftpm_does() {
    assert_eq!(
        hbr_swiftpm::identity_for_url("https://github.com/apple/swift-argument-parser.git"),
        "swift-argument-parser"
    );
    assert_eq!(
        hbr_swiftpm::identity_for_url("https://github.com/apple/swift-log"),
        "swift-log"
    );
}
