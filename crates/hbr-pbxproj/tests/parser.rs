//! v1-heritage `OpenStep` parser contract tests (v1 subject
//! docs/ARCHITECTURE.md §12 HM-07, re-audited by HM-35 without a pin
//! change): the AST-shaped contract the lossless v2 parser preserves.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-07 A1): "The `OpenStep` parser
//! handles comments, nested dicts/arrays, quoted strings and data blobs,
//! matching golden AST JSON for the fixture corpus."

use hbr_pbxproj::{PlistValue, parse_document, parse_value};

#[test]
fn a1_line_and_block_comments_are_skipped() {
    let text = "// !$*UTF8*$!\n/* leading\n   block */ {\n  // line comment\n  key = value; // trailing\n}\n";
    let value = parse_document(text).expect("comments never break parsing");
    assert_eq!(
        value,
        PlistValue::Dict(
            [("key".to_owned(), PlistValue::Str("value".to_owned()))]
                .into_iter()
                .collect()
        ),
    );
}

#[test]
fn a1_nested_dicts_and_arrays_parse() {
    let text = r#"{ outer = { inner = ( one, "two", ( three, { deep = <>; } ) ); }; }"#;
    let value = parse_document(text).expect("nested value parses");
    let PlistValue::Dict(dict) = value else {
        panic!("root is a dict");
    };
    let Some(PlistValue::Dict(outer)) = dict.get("outer") else {
        panic!("outer is a dict");
    };
    let Some(PlistValue::Array(items)) = outer.get("inner") else {
        panic!("inner is an array");
    };
    assert_eq!(items[0], PlistValue::Str("one".to_owned()));
    assert_eq!(items[1], PlistValue::Str("two".to_owned()));
    let Some(PlistValue::Array(nested)) = items.get(2) else {
        panic!("third item is an array");
    };
    let Some(PlistValue::Dict(deep)) = nested.get(1) else {
        panic!("deep dict");
    };
    assert_eq!(deep.get("deep"), Some(&PlistValue::Data(String::new())));
}

#[test]
fn a1_quoted_strings_handle_escapes() {
    let text = r#"{ a = "quote \" back \\ newline \n tab \t unicode \U0041 octal \101"; }"#;
    let value = parse_value(text).expect("escapes parse");
    let PlistValue::Dict(dict) = value else {
        panic!("dict");
    };
    assert_eq!(
        dict.get("a"),
        Some(&PlistValue::Str(
            "quote \" back \\ newline \n tab \t unicode A octal A".to_owned()
        )),
    );
}

#[test]
fn a1_data_blobs_parse_to_uppercase_hex() {
    let text = r"{ blob = <aB Cd01>; empty = <>; }";
    let value = parse_value(text).expect("data blobs parse");
    let PlistValue::Dict(dict) = value else {
        panic!("dict");
    };
    assert_eq!(
        dict.get("blob"),
        Some(&PlistValue::Data("ABCD01".to_owned()))
    );
    assert_eq!(dict.get("empty"), Some(&PlistValue::Data(String::new())));
}

#[test]
fn a1_arrays_allow_trailing_commas_and_stay_empty_without_items() {
    let value = parse_value("( one, two, )").expect("trailing comma");
    assert_eq!(
        value,
        PlistValue::Array(vec![
            PlistValue::Str("one".to_owned()),
            PlistValue::Str("two".to_owned()),
        ]),
    );
    let value = parse_value("()").expect("empty array");
    assert_eq!(value, PlistValue::Array(Vec::new()));
}

#[test]
fn a1_unquoted_atoms_stop_at_delimiters() {
    let value = parse_value("com.apple.product-type.application").expect("atom");
    assert_eq!(
        value,
        PlistValue::Str("com.apple.product-type.application".to_owned())
    );
    let value = parse_value("1A2B3C0000000000000000FF").expect("hex id atom");
    assert_eq!(
        value,
        PlistValue::Str("1A2B3C0000000000000000FF".to_owned())
    );
}

#[test]
fn a1_errors_carry_the_registered_parse_code() {
    for broken in [
        "{ key = \"unterminated",
        "{ key = value",
        "( one, two",
        "<AB CD",
        "",
        "   ",
    ] {
        let error = parse_value(broken).expect_err("must fail");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0405",
            "parse errors are HBR-0405: {error}"
        );
        assert!(
            !error.diagnostic().remediation().is_empty(),
            "remediation present: {error}"
        );
    }
}

#[test]
fn a1_non_string_dictionary_keys_are_rejected() {
    let error = parse_value("{ (a) = b; }").expect_err("array key rejected");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0405");
}

#[test]
fn a1_parse_document_requires_a_root_dictionary() {
    let error = parse_document("just-an-atom").expect_err("non-dict root rejected");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0406",
        "document-level violations are HBR-0406: {error}"
    );
}

#[test]
fn a1_trailing_content_after_the_root_value_is_rejected() {
    let error = parse_value("{ a = b; } { c = d; }").expect_err("two roots");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0405");
}

#[test]
fn a1_parsing_is_repeatable_byte_for_byte() {
    let text = "{ a = ( \"x\", { b = <01>; } ); }";
    assert_eq!(parse_value(text), parse_value(text), "same input, same AST");
}

/// Real `.pbxproj` documents carry unquoted absolute paths (`shellPath =
/// /bin/sh;`, `path = /System/Library/PrivateFrameworks/PIP.framework;` —
/// the iina corpus entry): `/` is an ordinary atom character unless it
/// opens a `//` or `/*` comment.
#[test]
fn unquoted_atoms_carry_slashes_unless_a_comment_starts() {
    let value = parse_value("( /System/Library/PIP.framework, /bin/sh, usr/share/man )")
        .expect("slashes are ordinary atom characters");
    assert_eq!(
        value,
        PlistValue::Array(vec![
            PlistValue::Str("/System/Library/PIP.framework".to_owned()),
            PlistValue::Str("/bin/sh".to_owned()),
            PlistValue::Str("usr/share/man".to_owned()),
        ]),
    );
    let value = parse_value("( value/*comment*/, next )").expect("a comment ends the atom");
    assert_eq!(
        value,
        PlistValue::Array(vec![
            PlistValue::Str("value".to_owned()),
            PlistValue::Str("next".to_owned()),
        ]),
    );
}
