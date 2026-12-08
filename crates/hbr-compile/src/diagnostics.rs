//! Tool diagnostics parsed into typed [`Diagnostic`]s (HM-24 scope:
//! "Diagnostics parsed into `Diagnostic` with spans"). The accepted subset
//! is the classic clang/`clang -fdiagnostics-output-format` line shape
//!
//! ```text
//! <file>:<line>:<column>: <severity>: <message>
//! ```
//!
//! with severity `fatal error | error | warning | note | remark`. Severities
//! map onto [`Severity`] (`fatal error`/`error` → [`Severity::Error`],
//! `warning` → [`Severity::Warning`], `note`/`remark` → [`Severity::Note`]);
//! each parsed diagnostic carries the tool line as a note and a primary
//! label whose span file is normalized to a repo-relative path (absolute
//! paths under `root` are stripped; paths outside the root render as
//! given). Lines that do not match the shape ride as notes on the nearest
//! preceding diagnostic — tool preamble text is best-effort context, never
//! a hard error. Every parsed diagnostic carries `HBR-0611`; the wrapping
//! tool failure itself stays `HBR-0606`.

use std::path::Path;

use crate::error::codes;

use hbr_diag::{Code, Diagnostic, Severity, Span};

/// The severity keywords the parser accepts, in scan order (leftmost match
/// wins).
const SEVERITIES: [(&str, Severity); 5] = [
    ("fatal error", Severity::Error),
    ("error", Severity::Error),
    ("warning", Severity::Warning),
    ("note", Severity::Note),
    ("remark", Severity::Note),
];

/// One parsed `file:line:col: severity: message` line.
#[derive(Clone, Copy)]
struct ParsedDiagnostic<'a> {
    file: &'a str,
    line: u32,
    column: u32,
    severity: Severity,
    message: &'a str,
}

/// Parses one line into [`ParsedDiagnostic`]: the leftmost
/// `": <keyword>: "` severity split, then the `file:line:column` location
/// parsed from the prefix's last two numeric segments.
fn parse_one(line: &str) -> Option<ParsedDiagnostic<'_>> {
    let mut best: Option<(usize, Severity, &str)> = None;
    for (keyword, severity) in SEVERITIES {
        let needle = format!(": {keyword}: ");
        if let Some(index) = line.find(&needle)
            && best.is_none_or(|(position, _, _)| index < position)
        {
            best = Some((index, severity, keyword));
        }
    }
    let (index, severity, keyword) = best?;
    let location = &line[..index];
    let message = &line[index + keyword.len() + 4..];
    let (head, column) = location.rsplit_once(':')?;
    let (file, line_no) = head.rsplit_once(':')?;
    Some(ParsedDiagnostic {
        file,
        line: line_no.parse::<u32>().ok()?,
        column: column.parse::<u32>().ok()?,
        severity,
        message,
    })
}

/// Normalizes a span file: absolute paths under `root` become
/// repo-relative; everything else renders as given (§5.1 hygiene for the
/// labels the CLI renders).
fn normalize_span_file(file: &str, root: &Path) -> String {
    let candidate = Path::new(file);
    if candidate.is_absolute()
        && let Ok(relative) = candidate.strip_prefix(root)
    {
        return relative.display().to_string();
    }
    file.to_owned()
}

/// Parses tool stderr into typed diagnostics (HM-24 scope). Unparsable
/// non-empty lines ride as notes on the nearest preceding diagnostic; a
/// leading unparsable line is dropped (no diagnostic exists to carry it).
#[must_use]
pub fn parse_tool_diagnostics(stderr: &str, root: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for raw in stderr.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        match parse_one(line) {
            Some(parsed) => out.push(build(parsed, root, line)),
            None => {
                if let Some(last) = out.pop() {
                    out.push(last.with_note(line.to_owned()));
                }
            }
        }
    }
    out
}

/// Builds one [`Diagnostic`] from a parsed line: `HBR-0611`, the parsed
/// severity, a primary label over the span, and the raw line as a note.
fn build(parsed: ParsedDiagnostic<'_>, root: &Path, raw_line: &str) -> Diagnostic {
    let file = normalize_span_file(parsed.file, root);
    let span = Span::new(
        file,
        parsed.line,
        parsed.column,
        parsed.line,
        parsed.column + 1,
    );
    let severity_text = match parsed.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note | Severity::Help => "note",
    };
    Diagnostic::new(
        Code::new(codes::TOOL_DIAGNOSTIC),
        format!(
            "the compile tool emitted a diagnostic: {severity_text}: {}",
            parsed.message
        ),
        "fix the source location the diagnostic labels; the message is parsed from the tool's \
         stderr with its file:line:column span",
    )
    .with_severity(parsed.severity)
    .with_label(span, parsed.message, true)
    .with_context("origin", "hbr-compile")
    .with_context("detail", parsed.message)
    .with_note(raw_line.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_text_maps_back_from_the_parsed_severity() {
        let root = Path::new("/r");
        let diagnostics = parse_tool_diagnostics("a.c:1:1: remark: fine\n", root);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity(), Severity::Note);
    }

    #[test]
    fn a_colon_in_the_message_does_not_confuse_the_location_parse() {
        let root = Path::new("/r");
        let diagnostics = parse_tool_diagnostics("a.c:2:3: error: expected ':' here\n", root);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].labels()[0].span.start.line, 2);
        assert_eq!(diagnostics[0].labels()[0].span.start.column, 3);
    }
}
