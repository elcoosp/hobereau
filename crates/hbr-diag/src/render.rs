//! Human and golden-stable JSON renderers for [`Diagnostic`] and
//! [`Report`] (docs/ARCHITECTURE.md §12 HM-01 A2).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::diagnostic::Diagnostic;
use crate::report::Report;

/// The JSON wire shape of one diagnostic. Field order (code, message,
/// remediation, context) and the sorted context map make renders
/// golden-stable across runs and platforms.
#[derive(Serialize)]
struct DiagnosticJson<'a> {
    code: String,
    message: &'a str,
    remediation: &'a str,
    context: &'a BTreeMap<String, String>,
}

/// Renders one diagnostic as human-readable multi-line text. The returned
/// string has no trailing newline.
///
/// ```text
/// HBR-0002: diagnostic code is invalid: HBR-0023
///   remediation: use an HBR-4-digit code ...
///   note: detail = HBR-0023 is outside the registered range
/// ```
#[must_use]
pub fn render_human(diagnostic: &Diagnostic) -> String {
    let mut out = format!("{}: {}\n", diagnostic.code(), diagnostic.message());
    out.push_str("  remediation: ");
    out.push_str(diagnostic.remediation());
    for (key, value) in diagnostic.context() {
        out.push_str("\n  note: ");
        out.push_str(key);
        out.push_str(" = ");
        out.push_str(value);
    }
    out
}

/// Renders one diagnostic as a golden-stable pretty JSON object containing
/// `code`, `message` and `remediation` (plus sorted `context`).
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize a struct of plain strings,
/// which cannot happen in practice; serialization has no fallible inputs
/// here.
#[must_use]
pub fn render_json(diagnostic: &Diagnostic) -> String {
    let wire = DiagnosticJson {
        code: diagnostic.code().to_string(),
        message: diagnostic.message(),
        remediation: diagnostic.remediation(),
        context: diagnostic.context(),
    };
    serde_json::to_string_pretty(&wire).expect("diagnostic JSON cannot fail to serialize")
}

/// Renders a whole report as human-readable text (diagnostics joined by a
/// single newline). The returned string has no trailing newline.
#[must_use]
pub fn render_report_human(report: &Report) -> String {
    report
        .diagnostics()
        .iter()
        .map(render_human)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Renders a whole report as a golden-stable pretty JSON array, one object
/// per diagnostic.
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize an array of plain-string
/// structs, which cannot happen in practice; serialization has no fallible
/// inputs here.
#[must_use]
pub fn render_report_json(report: &Report) -> String {
    let wire: Vec<DiagnosticJson<'_>> = report
        .diagnostics()
        .iter()
        .map(|diagnostic| DiagnosticJson {
            code: diagnostic.code().to_string(),
            message: diagnostic.message(),
            remediation: diagnostic.remediation(),
            context: diagnostic.context(),
        })
        .collect();
    serde_json::to_string_pretty(&wire).expect("report JSON cannot fail to serialize")
}
