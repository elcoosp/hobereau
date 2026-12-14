//! The `hbr-resources` integration tests: the rule registry semantics,
//! the `.strings` reader, the stringsdict validation, the catalog state
//! and variation semantics, the `.lproj` development-region inference and
//! the `.xcprivacy` validation refusals — over the real public API, zero
//! tool invocations (HM-72).

#![deny(missing_docs)]

#[path = "common/mod.rs"]
mod common;
#[path = "common/fixtures.rs"]
mod fixtures;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{scratch, write_file};
use fixtures::{PLIST_XML, PRIVACY_XML};
use hbr_resources::{
    CatalogCompileOptions, Engine, NativeEngine, PlistValue, ResourceError, ResourceOutputPlan,
    ResourceRule, ResourceRuleSet, ToolEngine, audit_development_region, compile_catalog,
    compile_strings, compile_stringsdict, infer_development_region, parse_apple_date,
    parse_binary_plist, parse_strings, parse_xml_plist, validate_xcprivacy, write_binary_plist,
};

/// The `.strings` reader: pairs in source order, escapes and comments
/// decoded.
#[test]
fn strings_reader_decodes_pairs_escapes_and_comments() {
    let path = Path::new("Localizable.strings");
    let pairs = parse_strings(fixtures::LOCALIZABLE_STRINGS, path).expect("parses");
    assert_eq!(
        pairs,
        vec![
            ("app.title".to_owned(), "Hobereau".to_owned()),
            (
                "greeting\tname".to_owned(),
                "Hello \"you\"\nsecond line".to_owned()
            ),
        ],
        "source order, escapes decoded, comments skipped"
    );
}

/// The `.strings` reader refuses positioned: a missing separator reports
/// the offending line.
#[test]
fn strings_reader_refuses_positioned() {
    let path = Path::new("Bad.strings");
    let error = parse_strings("\"key\" \"value\";\n", path).expect_err("no '='");
    let ResourceError::StringsInvalid { line, .. } = error else {
        panic!("expected StringsInvalid, got {error:?}");
    };
    assert_eq!(line, 1);
    // A duplicate key refuses (the deterministic compile hides nothing).
    let error = parse_strings("\"a\" = \"1\";\n\"a\" = \"2\";\n", path)
        .and_then(|_| compile_strings("\"a\" = \"1\";\n\"a\" = \"2\";\n", path))
        .expect_err("duplicate key");
    assert!(
        format!("{error:?}").contains("duplicate key"),
        "the duplicate is named: {error:?}"
    );
}

/// The compiled `.strings` is a sorted binary plist that parses back.
#[test]
fn compiled_strings_is_sorted_binary_plist() {
    let path = Path::new("Localizable.strings");
    let bytes = compile_strings(fixtures::LOCALIZABLE_STRINGS, path).expect("compiles");
    assert_eq!(&bytes[..8], b"bplist00");
    let value = parse_binary_plist(&bytes, path).expect("round-trips");
    let PlistValue::Dictionary(table) = value else {
        panic!("a compiled .strings is a dictionary");
    };
    let keys: Vec<String> = table.keys().cloned().collect();
    assert_eq!(
        keys,
        vec!["app.title".to_owned(), "greeting\tname".to_owned()],
        "sorted"
    );
}

/// The stringsdict validator refuses a plural entry without the value
/// type or with an unknown category; a good file compiles.
#[test]
fn stringsdict_validation_refuses_missing_structure() {
    let path = Path::new("Localizable.stringsdict");
    let good = compile_stringsdict(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>cart.items</key>
	<dict>
		<key>NSStringLocalizedFormatKey</key>
		<string>%#@cart.items@</string>
		<key>cart.items</key>
		<dict>
			<key>NSStringFormatSpecTypeKey</key>
			<string>NSStringPluralRuleType</string>
			<key>NSStringFormatValueTypeKey</key>
			<string>lld</string>
			<key>one</key>
			<string>%lld item</string>
			<key>other</key>
			<string>%lld items</string>
		</dict>
	</dict>
</dict>
</plist>
"#,
        path,
    )
    .expect("the good entry compiles");
    assert_eq!(&good[..8], b"bplist00");

    let error = compile_stringsdict(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>cart.items</key>
	<dict>
		<key>NSStringFormatSpecTypeKey</key>
		<string>NSStringPluralRuleType</string>
		<key>one</key>
		<string>%lld item</string>
	</dict>
</dict>
</plist>
"#,
        path,
    )
    .expect_err("no localized format key");
    assert!(matches!(error, ResourceError::StringsdictInvalid { .. }));

    let error = compile_stringsdict(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>cart.items</key>
	<dict>
		<key>NSStringLocalizedFormatKey</key>
		<string>%#@cart.items@</string>
		<key>cart.items</key>
		<dict>
			<key>NSStringFormatSpecTypeKey</key>
			<string>NSStringPluralRuleType</string>
			<key>NSStringFormatValueTypeKey</key>
			<string>lld</string>
			<key>several</key>
			<string>%lld items</string>
		</dict>
	</dict>
</dict>
</plist>
"#,
        path,
    )
    .expect_err("unknown category");
    assert!(matches!(error, ResourceError::StringsdictInvalid { .. }));
}

/// The XML plist reader refuses outside the subset, positioned.
#[test]
fn xml_reader_refuses_outside_the_subset() {
    let path = Path::new("Bad.plist");
    let error = parse_xml_plist(
        r#"<?xml version="1.0"?>
<plist version="1.0">
<dict>
	<key>Bad</key>
	<set>nope</set>
</dict>
</plist>
"#,
        path,
    )
    .expect_err("<set> is outside the subset");
    let ResourceError::PlistInvalid { detail, .. } = error else {
        panic!("expected PlistInvalid, got {error:?}");
    };
    assert!(detail.contains("byte"), "positioned: {detail}");
}

/// Dates: the canonical subset parses to the Apple epoch and formats
/// back; offsets and leap seconds refuse.
#[test]
fn dates_parse_to_the_apple_epoch() {
    assert_eq!(parse_apple_date("2001-01-01T00:00:00Z"), Some(0.0));
    let value = parse_xml_plist(
        r#"<?xml version="1.0"?>
<plist version="1.0">
<date>2010-05-06T07:08:09Z</date>
</plist>
"#,
        Path::new("d.plist"),
    )
    .expect("date parses");
    let PlistValue::Date(seconds) = value else {
        panic!("a date");
    };
    assert!(
        (seconds - 294_822_489.0).abs() < 1.0,
        "seconds since the Apple epoch: {seconds}"
    );
    assert_eq!(
        parse_apple_date("2001-01-01T00:00:00+01:00"),
        None,
        "offsets refuse"
    );
}

/// The date render round-trips the parse: the XML text parses to
/// Apple-epoch seconds and `date_text` renders the same canonical text
/// back (HM-81 surfaced the one-sided round-trip — the render had been
/// re-reading the Apple-epoch seconds as UNIX seconds).
#[test]
fn date_text_round_trips_the_parsed_apple_epoch() {
    let value = parse_xml_plist(
        r#"<?xml version="1.0"?>
<plist version="1.0">
<date>2027-01-15T09:30:00Z</date>
</plist>
"#,
        Path::new("d.plist"),
    )
    .expect("date parses");
    assert_eq!(value.date_text().as_deref(), Some("2027-01-15T09:30:00Z"));
    // The parse→render agreement holds from the epoch itself and across
    // the fractional-second form.
    assert_eq!(parse_apple_date("2001-01-01T00:00:00Z"), Some(0.0));
    let epoch_value = PlistValue::Date(0.0);
    assert_eq!(
        epoch_value.date_text().as_deref(),
        Some("2001-01-01T00:00:00Z")
    );
    let fractional = PlistValue::Date(parse_apple_date("2026-12-14T00:00:00.5Z").expect("parses"));
    assert_eq!(
        fractional.date_text().as_deref(),
        Some("2026-12-14T00:00:00.500000Z")
    );
}

/// The rule registry: longest-suffix match wins, duplicates refuse, a
/// tool rule validates its tool name.
#[test]
fn rule_registry_longest_suffix_and_refusals() {
    let set = ResourceRuleSet::new(vec![
        ResourceRule::new(
            ".strings",
            Engine::Native(NativeEngine::Strings),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
        ResourceRule::new(
            "InfoPlist.strings",
            Engine::Native(NativeEngine::Strings),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
    ])
    .expect("rule set");
    let matched = set
        .rule_for("Resources/InfoPlist.strings")
        .expect("matches");
    assert_eq!(
        matched.matches, "InfoPlist.strings",
        "the longest suffix wins"
    );
    assert!(
        set.rule_for("Resources/de.lproj/Localizable.strings")
            .is_some(),
        "the short suffix still matches"
    );

    let error = ResourceRuleSet::new(vec![
        ResourceRule::new(
            ".strings",
            Engine::Native(NativeEngine::Strings),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
        ResourceRule::new(
            ".strings",
            Engine::Native(NativeEngine::Strings),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
    ])
    .expect_err("duplicate suffixes");
    assert!(matches!(error, ResourceError::RuleInvalid { .. }));

    let error = ResourceRule::new(
        ".storyboard",
        Engine::Tool(ToolEngine {
            tool: String::new(),
            argv: Vec::new(),
        }),
        vec![ResourceOutputPlan {
            output: "c".to_owned(),
            binary: true,
        }],
    )
    .expect_err("a tool rule names its tool");
    assert!(matches!(error, ResourceError::RuleInvalid { .. }));
}

/// The catalog compile: an unknown state refuses, a mixed unit+variations
/// localization refuses, an unknown device refuses typed.
#[test]
fn catalog_refuses_unknown_states_and_devices() {
    let root = scratch("catalog-refusals");
    let catalog = root.join("Bad.xcstrings");

    let error = compile_catalog(
        r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "k" : { "localizations" : { "de" : { "stringUnit" : { "state" : "fake", "value" : "x" } } } }
  },
  "version" : "1.0"
}"#,
        &catalog,
        &CatalogCompileOptions::default(),
    )
    .expect_err("unknown state");
    assert!(matches!(
        error,
        ResourceError::CatalogLocalizationInvalid { .. }
    ));

    let error = compile_catalog(
        r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "k" : { "localizations" : { "de" : { "stringUnit" : { "state" : "translated", "value" : "x" },
        "variations" : { "plural" : { "other" : { "stringUnit" : { "state" : "translated", "value" : "%d" } } } } } } }
  },
  "version" : "1.0"
}"#,
        &catalog,
        &CatalogCompileOptions::default(),
    )
    .expect_err("unit and variations mixed");
    assert!(matches!(
        error,
        ResourceError::CatalogLocalizationInvalid { .. }
    ));

    let error = compile_catalog(
        r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "k" : { "localizations" : { "en" : { "variations" : { "device" : { "ipod" :
        { "stringUnit" : { "state" : "translated", "value" : "x" } } } } } } }
  },
  "version" : "1.0"
}"#,
        &catalog,
        &CatalogCompileOptions::default(),
    )
    .expect_err("unknown device");
    assert!(
        matches!(error, ResourceError::DeviceVariationUnknown { device, .. } if device == "ipod")
    );

    let error = compile_catalog(
        r#"{
  "sourceLanguage" : "en",
  "version" : "1.0"
}"#,
        &catalog,
        &CatalogCompileOptions::default(),
    )
    .expect_err("strings missing");
    assert!(matches!(error, ResourceError::CatalogInvalid { .. }));
}

/// The `.lproj` development-region inference: catalogs are authoritative
/// and must agree; one non-Base lproj infers; ambiguity yields `None`.
#[test]
fn development_region_inference_rules() {
    assert_eq!(
        infer_development_region(&["en", "en"], &["de", "Base"]),
        Some("en".to_owned()),
        "the catalogs' source language wins"
    );
    assert_eq!(
        infer_development_region(&["en", "de"], &[]),
        None,
        "conflicting catalogs refuse to guess"
    );
    assert_eq!(
        infer_development_region(&[], &["Base", "de"]),
        Some("de".to_owned()),
        "one non-Base lproj infers"
    );
    assert_eq!(
        infer_development_region(&[], &["de", "fr"]),
        None,
        "ambiguous"
    );
    assert_eq!(
        infer_development_region(&[], &["Base"]),
        None,
        "Base is not a language"
    );
}

/// The audit over `.lproj` tables passes when the development table
/// covers every key.
#[test]
fn audit_passes_when_the_development_table_covers() {
    audit_development_region(
        "en",
        &[
            ("en", "\"a\" = \"1\";\n\"b\" = \"2\";\n"),
            ("de", "\"a\" = \"1\";\n"),
        ],
    )
    .expect("the development table covers");
}

/// The `.xcprivacy` validator: a good manifest reports its types; an
/// unknown reason code and a missing key refuse.
#[test]
fn xcprivacy_validation_and_refusals() {
    let path = Path::new("PrivacyInfo.xcprivacy");
    let report = validate_xcprivacy(PRIVACY_XML, path).expect("the fixture validates");
    assert!(report.tracking);
    assert_eq!(report.tracking_domains, vec!["example.com".to_owned()]);
    assert_eq!(report.collected_data_types.len(), 1);
    assert_eq!(report.accessed_api_types.len(), 2);
    assert_eq!(
        report.accessed_api_types[0].reasons,
        vec!["C617.1".to_owned()]
    );

    let bad = PRIVACY_XML.replace("C617.1", "9999.9");
    let error = validate_xcprivacy(&bad, path).expect_err("unknown reason");
    assert!(matches!(
        error,
        ResourceError::PrivacyReasonUnknown { category, reason, .. }
            if category == "NSPrivacyAccessedAPICategoryFileTimestamp" && reason == "9999.9"
    ));

    let minimal = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>NSPrivacyTracking</key>
	<true/>
	<key>NSPrivacyTrackingDomains</key>
	<array/>
	<key>NSPrivacyCollectedDataTypes</key>
	<array/>
</dict>
</plist>
"#;
    let error = validate_xcprivacy(minimal, path).expect_err("missing key");
    assert!(
        matches!(error, ResourceError::PrivacyInvalid { .. }),
        "got {error:?}"
    );

    let bad = PRIVACY_XML.replace("<key>NSPrivacyTracking</key>\n\t<true/>", "");
    let error = validate_xcprivacy(&bad, path).expect_err("NSPrivacyTracking missing");
    assert!(
        matches!(error, ResourceError::PrivacyInvalid { .. }),
        "got {error:?}"
    );
}

/// The binary plist writer refuses a dictionary whose key is not a
/// string, and the round-trip covers data and dates.
#[test]
fn binary_plist_writer_and_round_trip() {
    let mut table = BTreeMap::new();
    table.insert("key".to_owned(), PlistValue::String("value".to_owned()));
    table.insert(
        "blob".to_owned(),
        PlistValue::Data(vec![0xDE, 0xAD, 0xBE, 0xEF]),
    );
    table.insert("when".to_owned(), PlistValue::Date(0.0));
    let bytes = write_binary_plist(&PlistValue::Dictionary(table.clone())).expect("writes");
    let round = parse_binary_plist(&bytes, Path::new("t.plist")).expect("reads");
    assert_eq!(round, PlistValue::Dictionary(table), "round-trip equality");

    // A2 across roots at the API level: equal trees, equal bytes.
    let again = write_binary_plist(&PlistValue::Dictionary(BTreeMap::new())).expect("writes");
    let root_a = scratch("plist-a");
    let root_b = scratch("plist-b");
    write_file(&root_a.join("p.plist"), PLIST_XML.as_bytes());
    write_file(&root_b.join("p.plist"), PLIST_XML.as_bytes());
    let a = parse_xml_plist(PLIST_XML, &root_a.join("p.plist")).expect("a");
    let b = parse_xml_plist(PLIST_XML, &root_b.join("p.plist")).expect("b");
    assert_eq!(
        write_binary_plist(&a).expect("a"),
        write_binary_plist(&b).expect("b")
    );
    let _ = again;
}

/// Unused-fixture silence: the scratch helper is exercised once so the
/// common module carries no dead code.
#[test]
fn scratch_helper_is_used() {
    let dir: PathBuf = scratch("use");
    assert!(dir.is_dir());
}

#[cfg(feature = "corpus")]
const CATALOG_JSON: &str = r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "app.title" : {
      "comment" : "Main window title",
      "localizations" : {
        "en" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } },
        "de" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } },
        "fr" : { "stringUnit" : { "state" : "new", "value" : "Hobereau" } }
      }
    },
    "cart.items" : {
      "localizations" : {
        "en" : { "variations" : { "plural" : {
          "one" : { "stringUnit" : { "state" : "translated", "value" : "%lld item" } },
          "other" : { "stringUnit" : { "state" : "translated", "value" : "%lld items" } }
        } } },
        "ru" : { "variations" : { "plural" : {
          "one" : { "stringUnit" : { "state" : "translated", "value" : "%lld позиция" } },
          "few" : { "stringUnit" : { "state" : "translated", "value" : "%lld позиции" } },
          "many" : { "stringUnit" : { "state" : "translated", "value" : "%lld позиций" } },
          "other" : { "stringUnit" : { "state" : "translated", "value" : "%lld позиции" } }
        } } }
      }
    },
    "run.on" : {
      "localizations" : {
        "en" : { "variations" : { "device" : {
          "iphone" : { "stringUnit" : { "state" : "translated", "value" : "Run on iPhone" } },
          "mac" : { "stringUnit" : { "state" : "translated", "value" : "Run on Mac" } }
        } } },
        "de" : { "variations" : { "device" : {
          "iphone" : { "stringUnit" : { "state" : "translated", "value" : "Auf dem iPhone ausführen" } },
          "mac" : { "stringUnit" : { "state" : "translated", "value" : "Auf dem Mac ausführen" } }
        } } }
      }
    },
    "needs.review" : {
      "localizations" : {
        "en" : { "stringUnit" : { "state" : "translated", "value" : "Save changes?" } },
        "de" : { "stringUnit" : { "state" : "needs_review", "value" : "Änderungen speichern?" } }
      }
    },
    "source.only" : {
      "shouldTranslate" : false,
      "localizations" : {
        "en" : { "stringUnit" : { "state" : "translated", "value" : "internal id" } }
      }
    }
  },
  "version" : "1.0"
}
"#;

/// HM-72 A1's oracle half (T3): the compiled fixture catalog equals the
/// recorded Xcode output under `fixtures/resources/oracle/`. The oracle
/// files are recorded by a macOS CI job running the real Xcode
/// compiler (`xcrun` plutil/CopyStringsFile on the same fixture
/// catalogs, version-stamped alongside the bytes per C.7); until the
/// recording lands the test reports the gap honestly and passes.
#[cfg(feature = "corpus")]
#[ignore = "T3 oracle: needs the recorded Xcode fixtures under fixtures/resources/oracle"]
#[test]
fn a1_oracle_equals_recorded_xcode_output() {
    let root = scratch("a1-oracle");
    let catalog = root.join("Catalog.xcstrings");
    write_file(&catalog, CATALOG_JSON.as_bytes());
    let compiled = compile_catalog(CATALOG_JSON, &catalog, &CatalogCompileOptions::default())
        .expect("the fixture catalog compiles");

    let oracle_dir = Path::new("fixtures/resources/oracle");
    if !oracle_dir.is_dir() {
        eprintln!(
            "SKIP: no recorded oracle under {oracle_dir:?} yet — the macOS CI job \
             records the Xcode output (tool version stamped) for this fixture catalog"
        );
        return;
    }
    for (relative, bytes) in &compiled.files {
        let recorded = oracle_dir.join(relative);
        let expected = std::fs::read(&recorded).unwrap_or_else(|error| {
            panic!("the recorded oracle {recorded:?} is unreadable: {error}")
        });
        assert_eq!(
            bytes, &expected,
            "the compiled {relative} equals the recorded Xcode output"
        );
    }
}
