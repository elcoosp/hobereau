//! Renderers for [`Diagnostic`] and [`Report`] (docs/ARCHITECTURE.md A.10;
//! milestones/HM-06.md): human text (`NO_COLOR` aware, snippets through
//! [`SourceMap`]), the append-only JSON schema v1, SARIF 2.1.0 and the
//! LSP/BSP diagnostic JSON.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::diagnostic::Diagnostic;
use crate::report::Report;
use crate::severity::Severity;
use crate::source::SourceMap;
use crate::span::Span;

/// The JSON wire shape of one diagnostic — schema v1. Existing fields never
/// change meaning; new fields are additive (append-only contract). Field
/// order and the sorted context map keep renders golden-stable across runs
/// and platforms.
#[derive(Serialize)]
struct DiagnosticJson<'a> {
    schema: u8,
    code: String,
    severity: Severity,
    message: &'a str,
    remediation: &'a str,
    context: &'a BTreeMap<String, String>,
    labels: &'a [crate::span::Label],
    notes: &'a [String],
    fix: Option<&'a crate::span::Fix>,
    related: Vec<DiagnosticJson<'a>>,
}

impl<'a> DiagnosticJson<'a> {
    fn of(diagnostic: &'a Diagnostic) -> Self {
        DiagnosticJson {
            schema: 1,
            code: diagnostic.code().to_string(),
            severity: diagnostic.severity(),
            message: diagnostic.message(),
            remediation: diagnostic.remediation(),
            context: diagnostic.context(),
            labels: diagnostic.labels(),
            notes: diagnostic.notes(),
            fix: diagnostic.fix(),
            related: diagnostic.related().iter().map(Self::of).collect(),
        }
    }
}

/// `true` when colors are allowed (no `NO_COLOR` in the environment).
fn color_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none()
}

fn severity_color(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "\u{1b}[31m",
        Severity::Warning => "\u{1b}[33m",
        Severity::Note => "\u{1b}[36m",
        Severity::Help => "\u{1b}[32m",
    }
}

const RESET: &str = "\u{1b}[0m";

/// Renders one diagnostic as human-readable multi-line text (the HM-01
/// format, extended in HM-06 with notes, fixes and related diagnostics;
/// labels without sources render as label lines). The returned string has
/// no trailing newline.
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
    for note in diagnostic.notes() {
        out.push_str("\n  note: ");
        out.push_str(note);
    }
    if let Some(fix) = diagnostic.fix() {
        out.push_str("\n  fix: ");
        out.push_str(&fix.title);
    }
    for related in diagnostic.related() {
        out.push_str("\n  related: ");
        let _ = write!(out, "{}: {}", related.code(), related.message());
    }
    out
}

/// Renders one diagnostic with source snippets: severity-prefixed header,
/// one snippet block per label with the primary span underlined (HM-06 A2),
/// then remediation, context notes, notes, fix and related. Colors follow
/// `NO_COLOR`; sources is a list of (file, map) pairs.
#[must_use]
pub fn render_human_with(diagnostic: &Diagnostic, sources: &[(&str, SourceMap)]) -> String {
    render_human_colored(diagnostic, sources, color_enabled())
}

/// The explicit-color variant of [`render_human_with`]: golden tests pin
/// the colorless rendering so goldens stay stable across environments.
#[must_use]
pub fn render_human_colored(
    diagnostic: &Diagnostic,
    sources: &[(&str, SourceMap)],
    color: bool,
) -> String {
    let paint = |text: &str, code: &str| -> String {
        if color {
            format!("{code}{text}{RESET}")
        } else {
            text.to_owned()
        }
    };
    let severity_text = paint(
        &diagnostic.severity().to_string(),
        severity_color(diagnostic.severity()),
    );
    let mut out = format!(
        "{severity_text}[{}]: {}\n",
        diagnostic.code(),
        diagnostic.message()
    );

    let find_source = |file: &str| {
        sources
            .iter()
            .find(|(name, _)| *name == file)
            .map(|(_, map)| map)
    };
    // Primary labels first, then the rest, in insertion order.
    let mut labels: Vec<&crate::span::Label> = diagnostic.labels().iter().collect();
    labels.sort_by_key(|label| !label.primary);
    for label in labels {
        let _ = writeln!(out, "  --> {}", label.span.location());
        match find_source(&label.span.file) {
            Some(map) => {
                out.push_str("   |\n");
                out.push_str(&map.snippet(&label.span));
                let _ = writeln!(
                    out,
                    "   |\n  {}",
                    paint(&label.message, severity_color(diagnostic.severity()))
                );
            }
            None => {
                let _ = writeln!(out, "  label: {}", label.message);
            }
        }
    }
    let _ = writeln!(out, "  remediation: {}", diagnostic.remediation());
    for (key, value) in diagnostic.context() {
        let _ = writeln!(out, "  note: {key} = {value}");
    }
    for note in diagnostic.notes() {
        let _ = writeln!(out, "  note: {note}");
    }
    if let Some(fix) = diagnostic.fix() {
        let _ = writeln!(out, "  fix: {} ({} edits)", fix.title, fix.edits.len());
    }
    for related in diagnostic.related() {
        let _ = writeln!(out, "  related: {}: {}", related.code(), related.message());
    }
    out.trim_end_matches('\n').to_owned()
}

/// Renders one diagnostic as a golden-stable pretty JSON object (schema v1:
/// `schema`, `code`, `severity`, `message`, `remediation`, sorted
/// `context`, `labels`, `notes`, `fix`, `related`).
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize a struct of plain strings,
/// which cannot happen in practice; serialization has no fallible inputs
/// here.
#[must_use]
pub fn render_json(diagnostic: &Diagnostic) -> String {
    let wire = DiagnosticJson::of(diagnostic);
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
/// per diagnostic (schema v1).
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
        .map(DiagnosticJson::of)
        .collect();
    serde_json::to_string_pretty(&wire).expect("report JSON cannot fail to serialize")
}

/// The SARIF 2.1.0 wire shape for one report (matches the peregrine CI
/// convention). Golden-stable by construction: results render in report
/// order.
#[derive(Serialize)]
struct SarifLog<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: Vec<SarifRun<'a>>,
}

#[derive(Serialize)]
struct SarifRun<'a> {
    tool: SarifTool,
    results: Vec<SarifResult<'a>>,
}

#[derive(Serialize)]
struct SarifTool {
    driver: SarifDriver,
}

#[derive(Serialize)]
struct SarifDriver {
    name: &'static str,
}

#[derive(Serialize)]
struct SarifResult<'a> {
    #[serde(rename = "ruleId")]
    rule_id: String,
    level: &'static str,
    message: SarifMessage<'a>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    locations: Vec<SarifLocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fixes: Option<Vec<SarifFix>>,
}

#[derive(Serialize)]
struct SarifMessage<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct SarifFixDescription {
    text: String,
}

#[derive(Serialize)]
struct SarifFix {
    description: SarifFixDescription,
}

#[derive(Serialize)]
struct SarifLocation {
    #[serde(rename = "physicalLocation")]
    physical_location: SarifPhysicalLocation,
}

#[derive(Serialize)]
struct SarifPhysicalLocation {
    #[serde(rename = "artifactLocation")]
    artifact_location: SarifArtifact,
    region: SarifRegion,
}

#[derive(Serialize)]
struct SarifArtifact {
    uri: String,
}

#[derive(Serialize)]
struct SarifRegion {
    #[serde(rename = "startLine")]
    start_line: u32,
    #[serde(rename = "startColumn")]
    start_column: u32,
    #[serde(rename = "endLine")]
    end_line: u32,
    #[serde(rename = "endColumn")]
    end_column: u32,
}

/// Renders a report as a SARIF 2.1.0 log (HM-06 A2: labeled diagnostics
/// carry a `region` for their primary span). The first label (primary
/// first) becomes the result location.
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize plain strings, which
/// cannot happen in practice.
#[must_use]
pub fn render_sarif(report: &Report) -> String {
    let mut results = Vec::new();
    for diagnostic in report.diagnostics() {
        let mut locations = Vec::new();
        if let Some(label) = diagnostic.labels().first() {
            locations.push(SarifLocation {
                physical_location: SarifPhysicalLocation {
                    artifact_location: SarifArtifact {
                        uri: label.span.file.clone(),
                    },
                    region: SarifRegion {
                        start_line: label.span.start.line,
                        start_column: label.span.start.column,
                        end_line: label.span.end.line,
                        end_column: label.span.end.column,
                    },
                },
            });
        }
        let fixes = diagnostic.fix().map(|fix| {
            vec![SarifFix {
                description: SarifFixDescription {
                    text: fix.title.clone(),
                },
            }]
        });
        results.push(SarifResult {
            rule_id: diagnostic.code().to_string(),
            level: diagnostic.severity().sarif_level(),
            message: SarifMessage {
                text: diagnostic.message(),
            },
            locations,
            fixes,
        });
    }
    let log = SarifLog {
        schema: "https://json.schemastore.org/sarif-2.1.0.json",
        version: "2.1.0",
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver { name: "hobereau" },
            },
            results,
        }],
    };
    serde_json::to_string_pretty(&log).expect("SARIF JSON cannot fail to serialize")
}

/// Renders one diagnostic as LSP/BSP diagnostic JSON: 0-based `range`
/// (lines and characters), numeric `severity`, stable field order. The
/// primary label's span becomes the range; without labels the range is
/// empty (0-based line 0, character 0).
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize plain strings, which
/// cannot happen in practice.
#[must_use]
pub fn render_lsp(diagnostic: &Diagnostic) -> String {
    let span = diagnostic
        .labels()
        .first()
        .map_or(Span::new("", 1, 1, 1, 1), |label| label.span.clone());
    let wire = serde_json::json!({
        "range": {
            "start": {"line": span.start.line - 1, "character": span.start.column - 1},
            "end": {"line": span.end.line - 1, "character": span.end.column - 1},
        },
        "severity": diagnostic.severity().lsp_severity(),
        "code": diagnostic.code().to_string(),
        "source": "hobereau",
        "message": diagnostic.message(),
    });
    serde_json::to_string_pretty(&wire).expect("LSP JSON cannot fail to serialize")
}
