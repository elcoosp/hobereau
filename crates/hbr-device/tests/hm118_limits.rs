//! HM-118 A2 limits tests for the device JSON readers.
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_device::{
    DapTransport, ReplayDapTransport, ReplayLink, parse_device_list, parse_devicectl_list_json,
    parse_log_line,
};

const CAP: usize = 16 * 1024 * 1024;

#[test]
fn oversized_device_list_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut body = " ".repeat(CAP + 1);
    body.push_str(r#"{"devices":{}}"#);
    let error = parse_device_list(&body).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1601");
    assert!(error.to_string().contains("parse limit"), "{error}");
}

#[test]
fn oversized_log_line_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut line = " ".repeat(CAP + 1);
    line.push_str(
        r#"{"timestamp":"t","sender":"s","pid":1,"messageType":"default","eventMessage":"m"}"#,
    );
    let error = parse_log_line(&line).expect_err("the line crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1606");
    assert!(error.to_string().contains("parse limit"), "{error}");
}

#[test]
fn oversized_devicectl_body_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut body = " ".repeat(CAP + 1);
    body.push_str(r#"{"info":{"outcome":"success"}}"#);
    let error = parse_devicectl_list_json(&body).expect_err("the body crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1611");
    assert!(error.to_string().contains("parse limit"), "{error}");
}

#[test]
fn oversized_frame_log_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut log = " ".repeat(CAP + 1);
    log.push_str(r#"{"frames":[]}"#);
    let error = ReplayLink::from_frame_log(&log)
        .err()
        .expect("the log crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1618");
    assert!(error.to_string().contains("parse limit"), "{error}");
}

#[test]
fn oversized_dap_body_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let journal = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut transport = ReplayDapTransport::from_bodies(&[], journal);
    let body = vec![b' '; CAP + 1];
    let error = transport
        .send(&body)
        .expect_err("the body crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1622");
    assert!(error.to_string().contains("parse limit"), "{error}");
}
