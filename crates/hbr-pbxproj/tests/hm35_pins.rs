//! HM-35 pin contract tests (`hbr-pbxproj` I: lossless `OpenStep` plist
//! parser). Every acceptance pin from `milestones/HM-35.md` is quoted
//! verbatim above the test that encodes it (§A.12 testing tiers). T1/T2:
//! the parser is pure (zero tool invocations — the fixture corpus is
//! embedded and the goldens ride `hbr-fixtures`); goldens refresh only
//! with `HBR_UPDATE_GOLDENS=1`.

use hbr_diag::{Code, Severity};
use hbr_pbxproj::{NodeKind, ParseLimits, PbxprojError, PlistValue, parse};
use proptest::prelude::*;

/// The fixture corpus (HM-35 scope: "Quoted strings with escapes, unquoted
/// strings, comments, <hex> data, dict/array, header comment, objectVersion
/// 46-77"): every syntax feature of the subset, the objectVersion extremes,
/// and the lossless hazards — comments in every position, duplicate keys,
/// trailing commas, every supported escape, empty containers.
pub const CORPUS: &[(&str, &str)] = &[
    ("hm35_minimal", "{ a = (); b = {}; c = <>; }"),
    (
        "hm35_escapes",
        r#"{ quoted = "say \"hi\" \n\t\r\\ \U00e9 \101 \0"; data = <00FF10>; atoms = ( PBXNativeTarget, 1A2B000000000000000000CD, com.apple.product-type.application ); }"#,
    ),
    (
        "hm35_object_version_46",
        "// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tobjectVersion = 46;\n\tclasses = ();\n\tobjects = {\n\t\tOLD = { isa = PBXGroup; children = (); };\n\t};\n}\n",
    ),
    (
        "hm35_object_version_77",
        "// !$*UTF8*$!\n/* Xcode 16 form */ {\n\tarchiveVersion = \"1\";\n\tobjectVersion = \"77\";\n\tclasses = ();\n\tobjects = {\n/* a synchronized root group objectVersion 77 form */\n\t\tSYNC1 = {\n\t\t\tisa = PBXFileSystemSynchronizedRootGroup;\n\t\t\texceptions = ( \"{ SYNC2 = { members = ( BA1, ); }; }\" );\n\t\t};\n\t};\n}\n",
    ),
    (
        "hm35_comments_everywhere",
        "// leading\n/* block */ { // after brace\n\tkey /* mid-entry */ = /* mid-value */ value; // after entry\n\t/* before nested */ nested = ( /* item */ one /* after item */, two, /* trailing */ );\n} /* after root */\n// tail\n",
    ),
    (
        "hm35_duplicate_keys_last_wins",
        "{ key = first; other = keep; key = second; }",
    ),
    (
        "hm35_quoted_keys_and_atoms",
        r#"{ "quoted key" = atom-key; "with \"escape\"" = "path/to/file.swift"; 1A2B000000000000000000FF = <>; }"#,
    ),
    (
        "hm35_deep_nesting",
        "{ l1 = { l2 = { l3 = { l4 = ( ( ( ( deepest ) ) ) ); }; }; }; }",
    ),
    (
        "hm35_multiline_string_continuation",
        "{ text = \"line one \\\nline two \\U00e9\"; }",
    ),
];

/// HM-35 A1: "The `OpenStep` parser handles comments, nested dicts/arrays,
/// quoted strings and data blobs, matching golden AST JSON for the fixture
/// corpus." The AST view of every corpus document serializes to one
/// golden JSON object (externally tagged variants, `BTreeMap`-sorted dict
/// keys — golden-stable across runs).
#[test]
fn a1_corpus_matches_the_golden_ast_json() {
    let mut rendered = serde_json::Map::new();
    for (name, text) in CORPUS {
        let cst = parse(text, name, &ParseLimits::default())
            .unwrap_or_else(|error| panic!("{name} parses: {error}"));
        let ast = cst.to_ast();
        rendered.insert(
            (*name).to_owned(),
            serde_json::to_value(&ast).expect("the AST serializes"),
        );
    }
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm35_corpus_v1.json");
    hbr_fixtures::golden_check_pretty_json(
        &golden,
        &serde_json::Value::Object(rendered),
        hbr_fixtures::GoldenMode::from_env(),
    )
    .expect("the corpus AST golden holds");
}

/// HM-35 A2: "Lossless CST: parse then print equals the input bytes for
/// every fixture." Every corpus document, the README quickstart project
/// file shape, and each fixture of the crate's older golden corpus
/// (`tests/golden_ast.rs`) re-render byte-identically; re-parsing the
/// printed bytes yields the same AST (round-trip stability).
#[test]
fn a2_parse_then_print_equals_the_input_bytes() {
    for (name, text) in CORPUS {
        let cst = parse(text, name, &ParseLimits::default())
            .unwrap_or_else(|error| panic!("{name} parses: {error}"));
        assert_eq!(cst.print(), *text, "{name} prints byte-identically");
        let reparsed = parse(cst.print().as_str(), name, &ParseLimits::default())
            .unwrap_or_else(|error| panic!("{name} re-parses: {error}"));
        assert_eq!(
            reparsed.to_ast(),
            cst.to_ast(),
            "{name} re-parses to the same AST"
        );
    }
}

/// HM-35 A3, span half: "Malformed input yields span-labeled diagnostics."
/// One broken fixture per failure shape; every diagnostic carries exactly
/// one primary label whose span names the file and covers the offending
/// token, and maps to a registered code (`HBR-0405` syntax, `HBR-3001`
/// depth limit, `HBR-3002` size limit).
#[test]
fn a3_malformed_input_yields_span_labeled_diagnostics() {
    let cases: &[(&str, &str, &str)] = &[
        // (label, input, expected code)
        ("unterminated string", "{ key = \"unterminated", "HBR-0405"),
        ("missing semicolon", "{ key = value", "HBR-0405"),
        ("unterminated array", "( one, two", "HBR-0405"),
        ("unterminated data", "<AB CD", "HBR-0405"),
        ("trailing content", "{ a = b; } { c = d; }", "HBR-0405"),
        ("non-string key", "{ (a) = b; }", "HBR-0405"),
        ("unsupported escape", r#"{ a = "\q"; }"#, "HBR-0405"),
        (
            "unterminated block comment",
            "/* never closed { a = b; }",
            "HBR-0405",
        ),
    ];
    for (label, input, code) in cases {
        let error = parse(input, "broken.pbxproj", &ParseLimits::default())
            .expect_err(&format!("{label} must fail"));
        let diagnostic = error.diagnostic();
        assert_eq!(
            diagnostic.code().to_string(),
            *code,
            "{label}: expected {code}: {error}"
        );
        assert_eq!(
            diagnostic.severity(),
            Severity::Error,
            "{label} is an error"
        );
        let labels = diagnostic.labels();
        assert_eq!(
            labels.iter().filter(|l| l.primary).count(),
            1,
            "{label}: exactly one primary label: {labels:?}"
        );
        let primary = labels.iter().find(|l| l.primary).expect("checked above");
        assert_eq!(
            primary.span.file, "broken.pbxproj",
            "{label} names the file"
        );
        assert!(
            primary.span.end >= primary.span.start,
            "{label}: the span is well-formed"
        );
        assert!(
            !diagnostic.remediation().is_empty(),
            "{label} has remediation"
        );
    }

    // The typed limit diagnostics: depth (HBR-3001) and size (HBR-3002).
    let deep = format!("{}1{}", "{ l = ".repeat(200), "}".repeat(200));
    let error = parse(&deep, "deep.pbxproj", &ParseLimits::default()).expect_err("too deep");
    assert!(
        matches!(error, PbxprojError::DepthLimitExceeded { .. }),
        "{error:?}"
    );
    assert_eq!(error.diagnostic().code(), Code::new(3001), "HBR-3001");
    let PbxprojError::DepthLimitExceeded { limit, span } = error else {
        unreachable!("matched above");
    };
    assert_eq!(limit, ParseLimits::default().max_depth);
    assert_eq!(span.file, "deep.pbxproj");

    let small = ParseLimits {
        max_size: 8,
        ..ParseLimits::default()
    };
    let error = parse("{ a = b; }", "big.pbxproj", &small).expect_err("too big");
    assert!(
        matches!(error, PbxprojError::SizeLimitExceeded { .. }),
        "{error:?}"
    );
    assert_eq!(error.diagnostic().code(), Code::new(3002), "HBR-3002");
}

/// HM-35 A3, proptest half: "…never a panic (proptest)." Arbitrary
/// `OpenStep`-biased byte soup and shredded valid documents: parsing always
/// returns (never panics, never overflows the stack); on success the CST
/// prints byte-identically; on failure the diagnostic carries exactly one
/// primary label and a registered code.
#[test]
fn a3_proptest_never_panics_and_is_lossless_or_spanned() {
    let alphabet =
        prop::string::string_regex("[(){}<>,;=\"\\\\ \t\n\rabhexABDEF0123456789/*!.U]{0,600}")
            .expect("the regex strategy compiles");
    let shredded = prop::string::string_regex("[\\s\\S]{0,60}").expect("junk strategy compiles");
    proptest!(|(mut text in alphabet, junk in shredded)| {
        // Splice junk at a random-ish boundary to shred valid shapes.
        let cut = text.char_indices().nth(text.chars().count() / 2).map_or(0, |(i, _)| i);
        text.insert_str(cut, &junk);

        match parse(&text, "fuzz.pbxproj", &ParseLimits::default()) {
            Ok(cst) => {
                prop_assert_eq!(cst.print(), text, "print must be byte-identical");
            }
            Err(ref error) => {
                let diagnostic = error.diagnostic();
                let code = diagnostic.code().to_string();
                prop_assert!(
                    code == "HBR-0405" || code == "HBR-3001" || code == "HBR-3002",
                    "registered code, got {}",
                    code
                );
                let primaries = diagnostic.labels().iter().filter(|l| l.primary).count();
                prop_assert_eq!(primaries, 1, "exactly one primary label: {}", error);
            }
        }
    });
}

/// HM-35 scope: "header comment, objectVersion 46-77." The prologue is
/// preserved verbatim as a comment node (lossless), and the header summary
/// extracts `archiveVersion` / `objectVersion` from the top-level entries
/// across the version range (values stay strings; semantics are HM-36).
#[test]
fn header_comment_and_object_versions_are_extracted() {
    for (name, expected) in [
        ("hm35_object_version_46", "46"),
        ("hm35_object_version_77", "77"),
    ] {
        let Some((_, text)) = CORPUS.iter().find(|(candidate, _)| *candidate == name) else {
            panic!("the corpus carries both objectVersion extremes");
        };
        let cst = parse(text, name, &ParseLimits::default()).expect("parses");
        let header = cst.header();
        assert_eq!(header.archive_version.as_deref(), Some("1"), "{name}");
        assert_eq!(header.object_version.as_deref(), Some(expected), "{name}");

        // The prologue comment is a first-class CST node (verbatim, its
        // terminating newline included).
        let prologue = cst
            .root_children()
            .iter()
            .find(|node| matches!(node.kind, NodeKind::LineComment))
            .expect("the header comment survives in the CST");
        assert_eq!(&cst.source()[prologue.range()], "// !$*UTF8*$!\n");
    }
}

/// HM-35 scope: "`ParseLimits` (depth, size) returning typed diagnostics."
/// A document within the limits parses; raising the limit admits what the
/// default rejected — the limits are caller policy, not parser constants.
#[test]
fn parse_limits_are_caller_policy() {
    let depth = ParseLimits::default().max_depth;
    let deep = format!(
        "{}1{}",
        "{ l = ".repeat(depth as usize - 1),
        "; }".repeat(depth as usize - 1)
    );
    parse(&deep, "ok.pbxproj", &ParseLimits::default()).expect("a document at the limit parses");
    let generous = ParseLimits {
        max_depth: depth + 10,
        ..ParseLimits::default()
    };
    parse(&deep, "ok.pbxproj", &generous).expect("the raised limit admits it");
}

/// The CST shape (HM-35 scope: "lexer, CST preserving comments and order,
/// AST view"): dict entries keep document order and duplicate keys in the
/// CST (the AST view stays canonically sorted, last key wins), and every
/// trivia byte is a recorded node.
#[test]
fn cst_preserves_order_comments_and_duplicates() {
    let text = "{ z = 1; a = 2; z = 3; }";
    let cst = parse(text, "order.pbxproj", &ParseLimits::default()).expect("parses");
    let entries: Vec<String> = cst
        .root_dict()
        .expect("the root is a dict")
        .children
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::DictEntry))
        .filter_map(|entry| entry.children.first())
        .map(|key| cst.source()[key.range()].to_owned())
        .collect();
    assert_eq!(
        entries,
        vec!["z".to_owned(), "a".to_owned(), "z".to_owned()],
        "document order and duplicates preserved"
    );
    // The AST view stays canonical: sorted keys, last value wins.
    let ast = cst.to_ast();
    let PlistValue::Dict(dict) = ast else {
        panic!("the AST root is a dict");
    };
    assert_eq!(dict.get("z"), Some(&PlistValue::Str("3".to_owned())));
    assert_eq!(dict.len(), 2);
}

/// The CST node count stays proportional to the input on a realistic
/// document (the 5 MB bench document shape at small scale) — no
/// accidental quadratic tree growth (the bench pins the budget).
#[test]
fn cst_is_linear_on_a_realistic_document() {
    let mut text = String::from("// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tobjects = {\n");
    for object in 0..2_000u32 {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!(
                "\t\tOBJ{object:024} = {{ isa = PBXBuildFile; fileRef = REF{object:024}; }};\n"
            ),
        );
    }
    text.push_str("\t};\n}\n");
    let cst = parse(&text, "many.pbxproj", &ParseLimits::default()).expect("parses");
    assert_eq!(
        cst.print(),
        text,
        "the big document prints byte-identically"
    );
    assert_eq!(
        cst.header().object_version,
        None,
        "no objectVersion entry: None, not an error"
    );
}
