//! HM-118 A2 limits tests for the Package.swift subset parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_swiftpm::parse_manifest` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_swiftpm::parse_manifest;

#[test]
fn oversized_manifest_takes_the_typed_fallback_path() {
    let header = "// swift-tools-version:5.9\nlet package = Package(name: \"";
    let mut text = String::from(header);
    text.push_str(&"x".repeat(4 * 1024 * 1024));
    text.push_str("\")\n");
    let reason = parse_manifest(&text).expect_err("the manifest crosses the 4 MiB parse limit");
    assert_eq!(reason.construct, "the manifest size");
    assert!(
        reason.detail.contains("parse limit"),
        "the reason names the limit: {}",
        reason.detail
    );
}

#[test]
fn inside_the_cap_parses_normally() {
    let text = "// swift-tools-version:5.9\nlet package = Package(name: \"App\")\n";
    let manifest = parse_manifest(text).expect("the manifest sits inside the limit");
    assert_eq!(manifest.name, "App");
}
