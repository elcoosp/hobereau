//! The lint reporter parsers (HM-115 A2; the pin's verbatim quote lives
//! in the comments of `tests/hm115_pins.rs`).
//!
//! Two real reporter surfaces, each parsed fail-closed into
//! [`Diagnostic`]s:
//!
//! - `SwiftLint`'s `--reporter json`: one JSON array of violation objects
//!   with the documented fields (`character`, `file`, `line`, `reason`,
//!   `rule_id`, `severity`, `type`), severities exactly `Warning` or
//!   `Error` — anything else refuses typed (`HBR-2215`), never
//!   downgraded.
//! - The clang-style diagnostic line (`path:line:column: severity:
//!   [category] message`) that swift-format (and clang-tidy /
//!   clang-format `--dry-run`) print to stderr — swift-format upstream
//!   exposes no JSON reporter, so its recorded stderr diagnostic lines
//!   are the tool's report surface (the drift is reported in the PR
//!   body, never silently reconciled).
//!
//! Every parsed finding is the registered wrapper diagnostic
//! (`HBR-2216`) with the tool's own text as the message, the reported
//! position as the primary span label and the rule id in context; the
//! caller re-seats the severity (`Warning` / `Error`) on the built
//! diagnostic. Reporter paths ride verbatim — the runner passes
//! repo-relative file tokens so no absolute host path is ever keyed or
//! rendered.

use hbr_diag::{Diagnostic, Severity, Span};

use crate::error::{PluginError, PluginResult};

/// Parses `SwiftLint`'s `--reporter json` document (a JSON array of
/// violation objects) into finding diagnostics with spans.
///
/// # Errors
///
/// [`PluginError::LintReportInvalid`] (`HBR-2215`) when the bytes are
/// not a JSON array of schema-conformant violation objects, or when a
/// severity word is outside the documented `{Warning, Error}` set.
pub fn parse_swiftlint_report(stdout: &[u8]) -> PluginResult<Vec<Diagnostic>> {
    crate::check_json_size(stdout.len()).map_err(|detail| PluginError::LintReportInvalid {
        tool: "swiftlint".to_owned(),
        detail,
    })?;
    let value: serde_json::Value =
        serde_json::from_slice(stdout).map_err(|error| PluginError::LintReportInvalid {
            tool: "swiftlint".to_owned(),
            detail: format!("the report is not JSON: {error}"),
        })?;
    let violations = value
        .as_array()
        .ok_or_else(|| PluginError::LintReportInvalid {
            tool: "swiftlint".to_owned(),
            detail: format!(
                "the report is a {}, not the documented violations array",
                json_kind(&value)
            ),
        })?;
    let mut findings = Vec::with_capacity(violations.len());
    for (index, violation) in violations.iter().enumerate() {
        findings.push(parse_swiftlint_violation(index, violation)?);
    }
    Ok(findings)
}

/// Parses one `SwiftLint` violation object into its finding diagnostic.
fn parse_swiftlint_violation(
    index: usize,
    violation: &serde_json::Value,
) -> PluginResult<Diagnostic> {
    let object = violation
        .as_object()
        .ok_or_else(|| PluginError::LintReportInvalid {
            tool: "swiftlint".to_owned(),
            detail: format!("violation {index} is not an object"),
        })?;
    let text = |field: &str| -> Option<&str> { object.get(field).and_then(|v| v.as_str()) };
    let number = |field: &str| -> Option<u32> {
        object
            .get(field)
            .and_then(serde_json::Value::as_i64)
            .and_then(|v| u32::try_from(v).ok())
    };
    // Fail closed on the severity: an unknown word is a schema break,
    // never a downgrade to a warning (the HBR-1319 posture).
    let severity = match text("severity") {
        Some("Warning") => Severity::Warning,
        Some("Error") => Severity::Error,
        other => {
            return Err(PluginError::LintReportInvalid {
                tool: "swiftlint".to_owned(),
                detail: format!(
                    "violation {index} carries severity {other:?}; the documented \
                     severities are exactly Warning and Error"
                ),
            });
        }
    };
    let reason = text("reason").ok_or_else(|| PluginError::LintReportInvalid {
        tool: "swiftlint".to_owned(),
        detail: format!("violation {index} carries no reason"),
    })?;
    let rule = text("rule_id").unwrap_or("unknown-rule");
    let file = text("file").unwrap_or("");
    let line = number("line");
    let character = number("character");

    let diagnostic = PluginError::LintFinding {
        tool: "swiftlint".to_owned(),
        detail: reason.to_owned(),
    }
    .diagnostic()
    .with_severity(severity)
    .with_context("rule", rule)
    .with_context("tool", "swiftlint");
    let diagnostic = match (file, line) {
        (file, Some(line)) if !file.is_empty() => {
            let column = character.unwrap_or(1);
            diagnostic.with_context("file", file).with_label(
                Span::new(file, line, column, line, column.saturating_add(1)),
                reason,
                true,
            )
        }
        (file, None) if !file.is_empty() => {
            // A file-level finding (the reporter leaves line and
            // character null): the file rides the context, no span is
            // fabricated.
            diagnostic.with_context("file", file)
        }
        _ => diagnostic,
    };
    let diagnostic = match text("type") {
        Some(kind) => diagnostic.with_context("type", kind),
        None => diagnostic,
    };
    Ok(diagnostic)
}

/// Parses the clang-style stderr diagnostic lines (`path:line:column:
/// severity: [category] message`) that swift-format prints into finding
/// diagnostics with spans.
///
/// # Errors
///
/// [`PluginError::LintReportInvalid`] (`HBR-2215`) when a non-empty line
/// does not match the documented line grammar or carries a severity
/// outside `{warning, error, note}` — fail-closed, never skipped.
pub fn parse_lines_report(
    stderr: &[u8],
    tool: crate::lint::LintTool,
) -> PluginResult<Vec<Diagnostic>> {
    let text = String::from_utf8_lossy(stderr);
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        findings.push(parse_line(index + 1, line, tool)?);
    }
    Ok(findings)
}

/// Parses one diagnostic line into its finding diagnostic.
fn parse_line(number: usize, line: &str, tool: crate::lint::LintTool) -> PluginResult<Diagnostic> {
    // `path:line:column: severity: tail` — split on the severity word's
    // colon boundary: the first `: ` after the `line:column` prefix.
    let (position, tail) =
        split_once_colon_space(line).ok_or_else(|| PluginError::LintReportInvalid {
            tool: tool.as_str().to_owned(),
            detail: format!("line {number} carries no severity boundary: {line:?}"),
        })?;
    let (path, line_no, column) = parse_position(position, number, tool)?;
    let (severity_word, message) =
        split_once_colon_space(tail).ok_or_else(|| PluginError::LintReportInvalid {
            tool: tool.as_str().to_owned(),
            detail: format!("line {number} carries no message: {line:?}"),
        })?;
    let severity = match severity_word {
        "warning" => Severity::Warning,
        "error" => Severity::Error,
        "note" => Severity::Note,
        other => {
            return Err(PluginError::LintReportInvalid {
                tool: tool.as_str().to_owned(),
                detail: format!(
                    "line {number} carries severity {other:?}; the documented \
                     severities are warning, error and note"
                ),
            });
        }
    };
    // The rule id rides a bracketed category: swift-format prints
    // `[category] message`, clang-tidy prints `message [category]` —
    // either placement parses, the bracket never reaches the message.
    let (rule, message) = extract_category(message);
    let diagnostic = PluginError::LintFinding {
        tool: tool.as_str().to_owned(),
        detail: message.to_owned(),
    }
    .diagnostic()
    .with_severity(severity)
    .with_context("file", path.clone())
    .with_context("tool", tool.as_str())
    .with_label(
        Span::new(&path, line_no, column, line_no, column.saturating_add(1)),
        message,
        true,
    );
    let diagnostic = match rule {
        Some(rule) => diagnostic.with_context("rule", rule),
        None => diagnostic,
    };
    Ok(diagnostic)
}

/// Splits `text` at the first `": "` boundary (`path:line:col` from the
/// rest).
fn split_once_colon_space(text: &str) -> Option<(&str, &str)> {
    let index = text.find(": ")?;
    Some((&text[..index], &text[index + 2..]))
}

/// Parses the `path:line:column` position prefix.
fn parse_position(
    position: &str,
    number: usize,
    tool: crate::lint::LintTool,
) -> PluginResult<(String, u32, u32)> {
    let invalid = |detail: String| PluginError::LintReportInvalid {
        tool: tool.as_str().to_owned(),
        detail,
    };
    let last_colon = position.rfind(':').ok_or_else(|| {
        invalid(format!(
            "line {number} position {position:?} carries no line"
        ))
    })?;
    let (head, column) = (
        position[..last_colon].to_owned(),
        &position[last_colon + 1..],
    );
    let column: u32 = column.parse().map_err(|_| {
        invalid(format!(
            "line {number} position column {column:?} is not a number"
        ))
    })?;
    let second_colon = head.rfind(':').ok_or_else(|| {
        invalid(format!(
            "line {number} position {position:?} carries no column"
        ))
    })?;
    let (path, line_no) = (head[..second_colon].to_owned(), &head[second_colon + 1..]);
    let line_no: u32 = line_no.parse().map_err(|_| {
        invalid(format!(
            "line {number} position line {line_no:?} is not a number"
        ))
    })?;
    Ok((path, line_no, column))
}

/// Extracts the bracketed rule id from either end of the message.
fn extract_category(message: &str) -> (Option<String>, &str) {
    if let Some(rest) = message.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        let rule = rest[..end].to_owned();
        let raw_tail = &rest[end + 1..];
        let tail = raw_tail.strip_prefix(' ').unwrap_or(raw_tail);
        return (Some(rule), tail);
    }
    if message.ends_with(']')
        && let Some(start) = message.rfind(" [")
    {
        let rule = message[start + 2..message.len() - 1].to_owned();
        return (Some(rule), &message[..start]);
    }
    (None, message)
}

/// The canonical `lint-report-v1` document one lint run caches as its
/// action payload (the JSON the A.6 `lint` domain stores): the schema
/// tag, the tool and config names, the linted file and the parsed
/// findings (severity lowercase, rule, message, position).
///
/// The serde `Map` renders with sorted keys (the default `BTreeMap`
/// ordering), so the document is byte-deterministic for the CAS.
#[must_use]
pub fn lint_report_value(
    tool: crate::lint::LintTool,
    config: &str,
    file: &str,
    findings: &[Diagnostic],
) -> serde_json::Value {
    let rows = findings
        .iter()
        .map(|finding| {
            let (file, line, column) = finding.labels().first().map_or_else(
                || {
                    (
                        finding.context().get("file").cloned().unwrap_or_default(),
                        None,
                        None,
                    )
                },
                |label| {
                    (
                        label.span.file.clone(),
                        Some(label.span.start.line),
                        Some(label.span.start.column),
                    )
                },
            );
            serde_json::json!({
                "column": column,
                "file": file,
                "line": line,
                "message": finding.message(),
                "rule": finding.context().get("rule").cloned().unwrap_or_default(),
                "severity": severity_word(finding.severity()),
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "config": config,
        "file": file,
        "findings": rows,
        "schema": "lint-report-v1",
        "tool": tool.as_str(),
    })
}

/// The lowercase severity word the payload rows carry.
fn severity_word(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "note",
        Severity::Help => "help",
    }
}

/// The serde JSON kind name a refusal renders.
fn json_kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T1: the swiftlint parser maps the recorded severity pair and the
    /// span positions verbatim.
    #[test]
    fn swiftlint_parser_maps_severity_and_span() {
        let report = r#"[
            {"character":23,"file":"A.swift","line":3,"reason":"r1","rule_id":"force_cast","severity":"Warning","type":"Force Cast"},
            {"character":7,"file":"B.swift","line":10,"reason":"r2","rule_id":"force_unwrapping","severity":"Error"}
        ]"#;
        let findings = parse_swiftlint_report(report.as_bytes()).expect("parses");
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].severity(), Severity::Warning);
        assert_eq!(
            findings[0].code().to_string(),
            "HBR-2216",
            "every finding rides the registered wrapper code"
        );
        let label = findings[0].labels().first().expect("span");
        assert_eq!(label.span.start.line, 3);
        assert_eq!(label.span.start.column, 23);
        assert_eq!(findings[1].severity(), Severity::Error);
    }

    /// T1: a file-level finding (null line and character) keeps the file
    /// in context without a fabricated span.
    #[test]
    fn swiftlint_file_level_finding_has_no_span() {
        let report = r#"[{"file":"A.swift","line":null,"character":null,"reason":"todo","rule_id":"todo","severity":"Warning"}]"#;
        let findings = parse_swiftlint_report(report.as_bytes()).expect("parses");
        assert_eq!(findings.len(), 1);
        assert!(findings[0].labels().is_empty(), "no span is fabricated");
        assert_eq!(
            findings[0].context().get("file").map(String::as_str),
            Some("A.swift")
        );
    }

    /// T1: the line parser handles the clang-tidy trailing-category
    /// placement and the note severity.
    #[test]
    fn line_parser_handles_trailing_category_and_notes() {
        let findings = parse_lines_report(
            b"Sources/App.m:4:1: warning: code will be reformatted [clang-format]\nSources/App.m:9:3: note: dropped\n",
            crate::lint::LintTool::ClangTidy,
        )
        .expect("parses");
        assert_eq!(findings.len(), 2);
        assert_eq!(
            findings[0].context().get("rule").map(String::as_str),
            Some("clang-format"),
            "the trailing bracketed category is the rule id"
        );
        assert_eq!(
            findings[0].message(),
            "lint finding from clang-tidy: code will be reformatted",
            "the message is the registered wrapper template with the finding's text"
        );
        assert_eq!(findings[1].severity(), Severity::Note);
    }

    /// T1: an unknown severity word refuses typed (never downgraded).
    #[test]
    fn line_parser_fails_closed_on_unknown_severity() {
        let error = parse_lines_report(
            b"A.swift:1:1: fatal: broken\n",
            crate::lint::LintTool::SwiftFormat,
        )
        .expect_err("unknown severity refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2215");
    }

    /// T1: an unparsable position refuses typed.
    #[test]
    fn line_parser_fails_closed_on_bad_position() {
        let error = parse_lines_report(
            b"A.swift:x:y: warning: broken\n",
            crate::lint::LintTool::SwiftFormat,
        )
        .expect_err("bad position refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2215");
    }

    /// T1: the payload document renders deterministically (sorted keys,
    /// lowercase severities) and round-trips the finding data.
    #[test]
    fn payload_renders_deterministically() {
        let report = r#"[{"character":2,"file":"A.swift","line":1,"reason":"r","rule_id":"x","severity":"Warning"}]"#;
        let findings = parse_swiftlint_report(report.as_bytes()).expect("parses");
        let value = lint_report_value(
            crate::lint::LintTool::SwiftLint,
            ".swiftlint.yml",
            "A.swift",
            &findings,
        );
        let rendered = serde_json::to_string(&value).expect("renders");
        let expected = serde_json::json!({
            "config": ".swiftlint.yml",
            "file": "A.swift",
            "findings": [
                {"column": 2, "file": "A.swift", "line": 1, "message": "lint finding from swiftlint: r", "rule": "x", "severity": "warning"}
            ],
            "schema": "lint-report-v1",
            "tool": "swiftlint",
        });
        assert_eq!(
            rendered,
            serde_json::to_string(&expected).expect("expected renders")
        );
    }
}
