//! HM-118 A2 limits tests for the `SDKSettings` plist reader (HM-123
//! bounded reader).
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_toolchain::plist::parse_xml_plist` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::fmt::Write as _;

use hbr_toolchain::ToolchainError;
use hbr_toolchain::plist::parse_xml_plist;

fn detail(error: ToolchainError) -> String {
    match error {
        ToolchainError::SdkSettings { detail, .. } => detail,
        other => panic!("expected SdkSettings, got {other:?}"),
    }
}

#[test]
fn an_oversized_sdk_plist_refuses_before_the_scan() {
    let huge = format!(
        "<plist><dict>{}</dict></plist>",
        " ".repeat(16 * 1024 * 1024 + 1)
    );
    let error = parse_xml_plist(huge.as_bytes()).expect_err("the plist crosses the size limit");
    let detail = detail(error);
    assert!(
        detail.contains("parse limit"),
        "the refusal names the parse limit: {detail}"
    );
}

#[test]
fn a_deeply_nested_sdk_plist_refuses_at_the_depth_limit() {
    let depth = 160;
    let mut xml = String::from("<plist><dict>");
    for index in 0..depth {
        let _ = write!(xml, "<key>k{index}</key><dict>");
    }
    for _ in 0..=depth {
        xml.push_str("</dict>");
    }
    xml.push_str("</plist>");
    let error = parse_xml_plist(xml.as_bytes()).expect_err("the nesting crosses the depth limit");
    let detail = detail(error);
    assert!(
        detail.contains("depth limit"),
        "the refusal names the depth limit: {detail}"
    );
}
