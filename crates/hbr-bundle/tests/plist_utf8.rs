//! HM-29's plist-reader UTF-8 contract (T1, the plists fuzz target's
//! found crash): the reader's byte cursor never splits a multi-byte
//! whitespace character. The fuzz corpus fed the XML prolog a non-breaking
//! space (`[0xC2, 0xA0]`, `char::is_whitespace` = true): the pre-fix
//! `skip_whitespace` matched the CHARACTER but advanced the BYTE cursor by
//! one, landing mid-char where the next `&str` slice panicked — a fuzz
//! crash, not a typed refusal.
//!
//! HM-118 A2, quoted verbatim: "All parsers enforce `ParseLimits` and return
//! a typed diagnostic when exceeded (tests)." The crash-freedom half of
//! the same contract: an out-of-shape input is a typed
//! [`hbr_bundle::BundleError`], never a panic; a well-formed document whose
//! whitespace is multi-byte parses to the same canonical entries its
//! ASCII-whitespace twin produces (HM-29 A1's canonical plist
//! serialization: identical inputs, identical output).

use hbr_bundle::{PlistEntry, parse_info_plist_xml};

/// The minimal document with `spacer` spliced into its whitespace runs.
fn document_with(spacer: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>{spacer}\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">{spacer}\n\
         <plist version=\"1.0\">{spacer}\n\
         <dict>{spacer}\n\
         \x20 <key>CFBundleIdentifier</key>{spacer}\n\
         \x20 <string>dev.elcoosp.plist-utf8</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

fn expected() -> BTreeMap<String, PlistEntry> {
    BTreeMap::from([(
        "CFBundleIdentifier".to_owned(),
        PlistEntry::String("dev.elcoosp.plist-utf8".to_owned()),
    )])
}

use std::collections::BTreeMap;

// The fuzz crash's exact shape: a multi-byte whitespace character in the
// prolog's whitespace run. The pre-fix cursor panicked here (the captured
// RED: "byte index 1 is not a char boundary"); the fixed reader parses the
// document like any other.
#[test]
fn a_multibyte_whitespace_prolog_parses_without_panic() {
    let bytes = document_with("\u{a0}").into_bytes();
    let multibyte_count = bytes
        .windows(2)
        .filter(|pair| *pair == [0xC2, 0xA0])
        .count();
    assert_eq!(
        multibyte_count, 5,
        "the fixture carries the multi-byte whitespace the fuzz corpus found"
    );
    let entries = parse_info_plist_xml(&bytes).expect("the NBSP-spaced document parses");
    assert_eq!(entries, expected(), "the parsed entries match the document");
}

// The same multi-byte whitespace everywhere: between every element the
// reader skips. A cursor that lands mid-char anywhere panics; the fixed
// reader advances by the character's UTF-8 length and answers the same
// canonical entries the ASCII twin produces (HM-29 A1).
#[test]
fn a_document_spaced_entirely_by_multibyte_whitespace_parses_the_ascii_twin() {
    let nbsp = parse_info_plist_xml(&document_with("\u{a0}").into_bytes())
        .expect("the NBSP-spaced document parses");
    let ascii = parse_info_plist_xml(&document_with(" ").into_bytes())
        .expect("the ASCII-spaced document parses");
    assert_eq!(nbsp, ascii, "whitespace spelling never changes the entries");
    assert_eq!(nbsp, expected());
}
