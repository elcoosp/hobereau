//! HM-72 pin tests (milestones/HM-72.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! native plist/strings/string-catalog compilers, the `ResourceRule`
//! registry, the `.lproj` development-region audit and the cached-action
//! consult over the HM-10 [`hbr_cas::ActionCache`] / [`hbr_cas::CasStore`]
//! (T1 for the pure logic, T2 for the file-writing seams — zero tool
//! invocations).
//!
//! Plan pins (milestones/HM-72.md, Acceptance pins):
//! - A1: "An .xcstrings catalog compiles to per-locale .strings/.stringsdict
//!   equal to Xcode's output for the fixture catalogs (oracle goldens)."
//! - A2: "Binary plist output is byte-identical across runs and roots."
//! - A3: "Missing development-region strings yield a diagnostic listing
//!   every missing key."
//! - A4: "Native resource actions spawn no tool and run on Linux."

#![deny(missing_docs)]

#[path = "common/mod.rs"]
mod common;
#[path = "common/fixtures.rs"]
mod fixtures;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use common::{scratch, write_file};
use fixtures::{LOCALIZABLE_STRINGS, PLIST_XML, PRIVACY_XML};
use hbr_cas::{ActionCache, CasStore};
use hbr_fixtures::golden_check_str;
use hbr_resources::{
    CatalogCompileOptions, Engine, NativeEngine, PlistValue, ResourceError, ResourceKeyInput,
    ResourceOutputPlan, ResourceRule, ResourceRuleSet, ToolEngine, audit_development_region,
    compile_catalog, compile_plist, compile_resources, compile_resources_cached,
    parse_binary_plist, resource_state_key,
};

/// The complete string catalog fixture (A1's "fixture catalogs"): the
/// development language `en`, simple strings, plural variations
/// (`en`, `ru`), device variations (`iphone`, `mac`), a `needs_review`
/// state, a `new` state (no translation yet) and a source-only key.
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

/// A catalog whose `de` localization carries a key the development
/// language `en` lacks — the A3 fixture.
const CATALOG_ORPHAN_JSON: &str = r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "app.title" : {
      "localizations" : {
        "en" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } },
        "de" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } }
      }
    },
    "orphan.key" : {
      "localizations" : {
        "de" : { "stringUnit" : { "state" : "translated", "value" : "verwaist" } },
        "fr" : { "stringUnit" : { "state" : "translated", "value" : "orphelin" } }
      }
    }
  },
  "version" : "1.0"
}
"#;

/// An `.lproj` resource set: `en` is the development region but `de`
/// carries one key the development table lacks (A3's second path).
const EN_LOCALIZABLE: &str = r#""app.title" = "Hobereau";
"#;

const DE_LOCALIZABLE: &str = r#""app.title" = "Hobereau";
"orphan.key" = "verwaist";
"#;

/// The second scratch root (A2/A4's across-roots identity inputs).
fn other_scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hbr-resources-{label}-other-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The rule set the pins run over: one native rule per compiled family.
fn native_rule_set() -> ResourceRuleSet {
    ResourceRuleSet::new(vec![
        ResourceRule::new(
            ".xcstrings",
            Engine::Native(NativeEngine::Catalog),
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
        ResourceRule::new(
            ".stringsdict",
            Engine::Native(NativeEngine::Stringsdict),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
        ResourceRule::new(
            ".plist",
            Engine::Native(NativeEngine::Plist),
            vec![ResourceOutputPlan {
                output: "compiled".to_owned(),
                binary: true,
            }],
        )
        .expect("rule"),
        ResourceRule::new(
            ".xcprivacy",
            Engine::Native(NativeEngine::Privacy),
            vec![ResourceOutputPlan {
                output: "validated".to_owned(),
                binary: false,
            }],
        )
        .expect("rule"),
    ])
    .expect("rule set")
}

/// Renders the compiled catalog as the golden text: per file, the decoded
/// key/value pairs (or, for the stringsdict, the decoded plural table) and
/// the BLAKE3 hex of the exact bytes — content and determinism pinned in
/// one human-auditable file.
fn catalog_golden(output: &hbr_resources::CatalogOutput) -> String {
    let mut rendered = String::new();
    let _ = writeln!(rendered, "locales: {}", output.locales.join(", "));
    for (path, bytes) in &output.files {
        let _ = writeln!(
            rendered,
            "== {path} (blake3 {})",
            blake3::hash(bytes).to_hex()
        );
        let value = parse_binary_plist(bytes, Path::new(path)).expect("compiled bytes parse");
        let PlistValue::Dictionary(table) = value else {
            panic!("every compiled output is a plist dictionary");
        };
        for (key, entry) in &table {
            let _ = writeln!(rendered, "  {key} = {}", plist_inline(entry));
        }
    }
    rendered
}

/// One-line inline rendering of a plist value for the golden listings.
fn plist_inline(value: &PlistValue) -> String {
    match value {
        PlistValue::Array(items) => {
            let items = items
                .iter()
                .map(plist_inline)
                .collect::<Vec<_>>()
                .join(", ");
            format!("({items})")
        }
        PlistValue::Bool(inner) => inner.to_string(),
        PlistValue::Data(inner) => format!("data<{} bytes>", inner.len()),
        PlistValue::Date(inner) => format!("date<{inner}>"),
        PlistValue::Dictionary(table) => {
            let entries = table
                .iter()
                .map(|(key, value)| format!("{key}: {}", plist_inline(value)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{entries}}}")
        }
        PlistValue::Integer(inner) => format!("{inner}"),
        PlistValue::Real(inner) => format!("{inner}"),
        PlistValue::String(inner) => format!("\"{inner}\""),
    }
}

/// A1 (T2): the complete fixture catalog compiles to per-locale
/// `.strings`/`.stringsdict` outputs whose decoded tables and exact bytes
/// are golden-pinned. The oracle half — equality against recorded Xcode
/// bytes — is the `corpus`-feature test in the integration suite (T3,
/// macOS CI): this test pins the deterministic native compiler's own
/// goldens on Linux.
#[test]
fn a1_catalog_compiles_per_locale_strings_and_stringsdict() {
    let root = scratch("a1");
    let catalog = root.join("Resources/Catalog.xcstrings");
    write_file(&catalog, CATALOG_JSON.as_bytes());

    let output = compile_catalog(CATALOG_JSON, &catalog, &CatalogCompileOptions::default())
        .expect("the complete catalog compiles");

    // The per-locale layout: <locale>.lproj/<stem>.strings|stringsdict
    // next to the catalog file; a locale with no entries is absent; the
    // `new`-state fr localization produced no file; the source-only key
    // compiled only into the development language.
    let paths: Vec<&str> = output.files.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "de.lproj/Catalog.strings",
            "en.lproj/Catalog.strings",
            "en.lproj/Catalog.stringsdict",
            "ru.lproj/Catalog.stringsdict",
        ],
        "exactly the locales with entries, sorted"
    );

    // The development language carries the source-only key; `fr` (state
    // `new`) is not in the locale set at all.
    assert_eq!(output.locales, vec!["de", "en", "ru"]);

    golden_check_str(
        &PathBuf::from("tests/goldens/hm72_catalog_listing_v1.txt"),
        &catalog_golden(&output),
    )
    .expect("the catalog golden matches");
}

/// A2: binary plist output is byte-identical across runs and roots — the
/// same fixture compiled twice on one root and once on a second root
/// whose path differs yields equal bytes.
#[test]
fn a2_binary_plist_byte_identical_across_runs_and_roots() {
    let first = scratch("a2");
    let second = other_scratch("a2");
    let in_a = first.join("src/Info.plist");
    let in_b = second.join("src/Info.plist");
    write_file(&in_a, PLIST_XML.as_bytes());
    write_file(&in_b, PLIST_XML.as_bytes());

    let compiled_a_run1 = compile_plist(PLIST_XML, &in_a).expect("compiles");
    let compiled_a_run2 = compile_plist(PLIST_XML, &in_a).expect("compiles");
    let compiled_b = compile_plist(PLIST_XML, &in_b).expect("compiles");

    assert_eq!(
        compiled_a_run1, compiled_a_run2,
        "two runs on one root are byte-identical"
    );
    assert_eq!(
        compiled_a_run1, compiled_b,
        "two different checkout roots produce byte-identical output"
    );
    // The compiled bytes are a binary plist the in-crate reader parses
    // back to the same value tree.
    let round = parse_binary_plist(&compiled_a_run1, &in_a).expect("round-trip");
    assert_eq!(round, parse_plist_fixture(), "round-trip");
    // And it carries the bplist00 magic.
    assert_eq!(&compiled_a_run1[..8], b"bplist00", "bplist00 magic");
}

/// Parses the fixture plist (through the XML reader) for the round-trip
/// comparison.
fn parse_plist_fixture() -> PlistValue {
    hbr_resources::parse_xml_plist(PLIST_XML, Path::new("Info.plist")).expect("fixture parses")
}

/// A3 (T2): a catalog whose development language lacks keys another
/// locale carries refuses with ONE diagnostic listing every missing key;
/// the same audit over an `.lproj` table set reports the missing key.
#[test]
fn a3_missing_development_region_strings_yield_one_listing_diagnostic() {
    let root = scratch("a3");
    let catalog = root.join("Resources/Orphan.xcstrings");
    write_file(&catalog, CATALOG_ORPHAN_JSON.as_bytes());

    let error = compile_catalog(
        CATALOG_ORPHAN_JSON,
        &catalog,
        &CatalogCompileOptions::default(),
    )
    .expect_err("the orphan catalog refuses");
    let ResourceError::DevelopmentRegionStringsMissing {
        development_region,
        missing_keys,
    } = &error
    else {
        panic!("expected DevelopmentRegionStringsMissing, got {error:?}");
    };
    assert_eq!(development_region, "en");
    assert_eq!(
        missing_keys,
        &["orphan.key".to_owned()],
        "every missing key is listed, sorted"
    );
    // One diagnostic, carrying the full listing.
    let rendered = error.diagnostic().message().to_owned();
    assert!(
        rendered.contains("orphan.key"),
        "the diagnostic lists the missing key: {rendered}"
    );

    // The .lproj path: the de table carries a key the en table lacks.
    let error = audit_development_region("en", &[("en", EN_LOCALIZABLE), ("de", DE_LOCALIZABLE)])
        .expect_err("the en table is missing orphan.key");
    let ResourceError::DevelopmentRegionStringsMissing { missing_keys, .. } = &error else {
        panic!("expected DevelopmentRegionStringsMissing, got {error:?}");
    };
    assert_eq!(missing_keys, &["orphan.key".to_owned()]);
}

/// A4's first leg: the rule consult compiles real inputs in-process on
/// Linux (the native paths write every declared output).
fn a4_rule_consult_compiles_native() {
    let root = scratch("a4");
    let strings = root.join("Resources/Localizable.strings");
    let plist = root.join("Resources/Info.plist");
    let privacy = root.join("Resources/PrivacyInfo.xcprivacy");
    write_file(&strings, LOCALIZABLE_STRINGS.as_bytes());
    write_file(&plist, PLIST_XML.as_bytes());
    write_file(&privacy, PRIVACY_XML.as_bytes());

    let out = root.join("build/resources");
    let rules = native_rule_set();
    let output = compile_resources(
        &rules,
        &root,
        &[
            "Resources/Localizable.strings".to_owned(),
            "Resources/Info.plist".to_owned(),
            "Resources/PrivacyInfo.xcprivacy".to_owned(),
        ],
        &out,
    )
    .expect("the native compile runs (this host is Linux)");

    // Every output was written through the real rule consult.
    assert_eq!(
        output.files,
        vec![
            "Resources/Info.plist.compiled".to_owned(),
            "Resources/Localizable.strings.compiled".to_owned(),
            "Resources/PrivacyInfo.xcprivacy.validated".to_owned(),
        ],
        "the rule consult wrote one output per input"
    );
    assert!(
        out.join("Resources/Localizable.strings.compiled").exists(),
        "the compiled .strings landed"
    );
}

/// A4's second leg: a delegated rule asked to compile refuses typed —
/// never fakes a tool run (the FENCE: no actool/ibtool before HM-73).
fn a4_tool_rule_refuses() {
    let root = scratch("a4-tool");
    let tool_rules = ResourceRuleSet::new(vec![
        ResourceRule::new(
            ".storyboard",
            Engine::Tool(ToolEngine {
                tool: "ibtool".to_owned(),
                argv: vec!["--compile".to_owned()],
            }),
            vec![ResourceOutputPlan {
                output: "compiled.storyboardc".to_owned(),
                binary: true,
            }],
        )
        .expect("tool rule"),
    ])
    .expect("tool rule set");
    let storyboard = root.join("Resources/Base.storyboard");
    write_file(&storyboard, b"<stub/>");
    let error = compile_resources(
        &tool_rules,
        &root,
        &["Resources/Base.storyboard".to_owned()],
        &root.join("build/tools"),
    )
    .expect_err("a tool-engine rule refuses");
    assert!(
        matches!(error, ResourceError::EngineUnsupported { .. }),
        "typed refusal, got {error:?}"
    );
}

/// A4's third leg: the cached consult keys the compile in the CAS
/// `resource` domain and replays identically on a hit — still with zero
/// spawns; the key is root-independent (A2/R0).
fn a4_cached_consult_hits_and_keys_across_roots() {
    let root = scratch("a4-cache");
    write_file(
        &root.join("Resources/Localizable.strings"),
        LOCALIZABLE_STRINGS.as_bytes(),
    );
    write_file(&root.join("Resources/Info.plist"), PLIST_XML.as_bytes());
    let cache_dir = root.join(".hbr/cache");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    let rules = native_rule_set();
    let inputs = &[
        "Resources/Localizable.strings".to_owned(),
        "Resources/Info.plist".to_owned(),
    ];
    let key_input = ResourceKeyInput::of_inputs(&rules, &root, inputs).expect("key input");
    let first = compile_resources_cached(
        &rules,
        &root,
        inputs,
        &root.join("build/cached"),
        &key_input,
        &cache,
        &store,
    )
    .expect("first consult compiles");
    assert!(!first.hit, "the first consult is a miss");
    let second = compile_resources_cached(
        &rules,
        &root,
        inputs,
        &root.join("build/cached"),
        &key_input,
        &cache,
        &store,
    )
    .expect("second consult hits");
    assert!(second.hit, "the identical inputs hit the cache");
    assert_eq!(
        first.output.tree_digest, second.output.tree_digest,
        "the replayed tree digests equal the compiled one"
    );
    // The key is root-independent: the same inputs at another root
    // produce the same state key.
    let other = other_scratch("a4-key");
    write_file(
        &other.join("Resources/Localizable.strings"),
        LOCALIZABLE_STRINGS.as_bytes(),
    );
    write_file(&other.join("Resources/Info.plist"), PLIST_XML.as_bytes());
    let other_rules = native_rule_set();
    let other_key = resource_state_key(
        &ResourceKeyInput::of_inputs(&other_rules, &other, inputs).expect("other key input"),
    )
    .expect("other key");
    assert_eq!(
        resource_state_key(&key_input).expect("key").digest_hex(),
        other_key.digest_hex(),
        "identical inputs from two roots produce equal keys"
    );
}

/// A4 (T2): "Native resource actions spawn no tool and run on Linux." —
/// the three legs together: the native rule consult, the typed refusal of
/// a delegated rule and the root-independent cached consult.
#[test]
fn a4_native_actions_spawn_no_tool_and_run_on_linux() {
    a4_rule_consult_compiles_native();
    a4_tool_rule_refuses();
    a4_cached_consult_hits_and_keys_across_roots();
}
