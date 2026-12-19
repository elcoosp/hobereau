//! The recorded compiler-output parsers (HM-105): swiftc, clang and ld
//! text diagnostics read into [`Diagnostic`]s with their exact spans,
//! notes, fix-its and warning categories, plus the ld undefined-symbol
//! block the dashboard's framework suggestions ride (HM-105 A3). The
//! grammar is the classic human format the tools emit on the macOS lane;
//! the recorded fixtures under `tests/fixtures/` are the provenance the
//! goldens pin (HM-105 A1).
//!
//! Every parsed diagnostic is stamped with the registry's
//! `HBR-0017` (`compiler_diagnostic`) code — the tool's own message and
//! location ride the diagnostic's message, labels, notes and context,
//! never a renumbered code — and any line outside the recorded grammar
//! refuses typed with `HBR-0016` (`compiler_line_unreadable`, P2: the
//! output is never silently dropped).

use crate::diagnostic::Diagnostic;
use crate::severity::Severity;
use crate::span::Span;

/// `HBR-0017`: the code stamped on every parsed compiler diagnostic
/// (the tool's own identity rides the message and context).
pub(crate) const COMPILER_DIAGNOSTIC: u16 = 17;
/// `HBR-0016`: a recorded output line outside the known grammar.
pub(crate) const COMPILER_LINE_UNREADABLE: u16 = 16;

/// One undefined symbol from the ld block (HM-105 A3's input).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndefinedSymbol {
    /// The mangled symbol as ld printed it, e.g.
    /// `_OBJC_CLASS_$_SkyFormatter`.
    pub symbol: String,
    /// The referencing sites ld listed, in recorded order.
    pub referenced_from: Vec<String>,
}

/// The parsed `Undefined symbols for architecture <arch>:` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndefinedSymbols {
    /// The architecture the block names.
    pub arch: String,
    /// The symbols, in recorded order.
    pub symbols: Vec<UndefinedSymbol>,
}

/// The refusal shape: one unparseable line, typed.
fn unreadable(line_no: usize, detail: &str) -> Diagnostic {
    Diagnostic::new(
        crate::Code::new(COMPILER_LINE_UNREADABLE),
        format!(
            "compiler output line {line_no} does not read as a known diagnostic shape: {detail}"
        ),
        "compare the recorded output against the classic human grammar \
         (file:line:col: severity: message with caret, fix-it and note \
         lines); the dashboard replays recorded captures, not live logs",
    )
}

/// The severities the grammar carries, matched longest-first.
const SEVERITIES: [&str; 5] = ["fatal error", "error", "warning", "note", "remark"];

/// One parsed header: the file, line, column, severity and message.
#[derive(Clone)]
struct Header {
    file: String,
    line: u32,
    column: u32,
    severity: Severity,
    message: String,
}

/// Parses `file:line:col: severity: message` from the right: the
/// severity is the last `: <sev>: ` occurrence, the location suffix is
/// numeric, so paths containing colons still parse (the file is
/// everything before the location suffix).
fn parse_header(line_no: usize, line: &str) -> Result<Header, Diagnostic> {
    let mut marker = None;
    for candidate in SEVERITIES {
        let needle = format!(": {candidate}: ");
        if let Some(index) = line.rfind(&needle) {
            let severity = match candidate {
                "error" | "fatal error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => Severity::Note,
            };
            marker = Some((index, candidate.len(), severity));
            break;
        }
    }
    let Some((index, severity_len, severity)) = marker else {
        return Err(unreadable(line_no, "no known severity marker"));
    };
    let message = line[index + severity_len + 4..].to_owned();
    let location = &line[..index];
    let mut parts = location.rsplit(':');
    let column = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .ok_or_else(|| unreadable(line_no, "column is not numeric"))?;
    let row = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .ok_or_else(|| unreadable(line_no, "line is not numeric"))?;
    let file = parts
        .next()
        .ok_or_else(|| unreadable(line_no, "no file path before the location"))?
        .to_owned();
    Ok(Header {
        file,
        line: row,
        column,
        severity,
        message,
    })
}

/// The caret line's run length (the recorded span extent), or `None`
/// when the line carries no caret run. The tools underline the primary
/// column with `^` and continue the range with `~` — the run is the
/// whole underline.
fn caret_run(line: &str) -> Option<usize> {
    let underline = line.trim_start_matches([' ', '\t']).trim_end();
    if underline.is_empty() {
        return None;
    }
    let mut len = 0_usize;
    for c in underline.chars() {
        if c == '^' || c == '~' {
            len += 1;
        } else {
            return None;
        }
    }
    Some(len)
}

/// Splits a trailing `[-W...]` category off the message.
fn split_category(message: &str) -> (String, Option<String>) {
    if let Some(open) = message.rfind(" [-W")
        && message.ends_with(']')
    {
        let category = message[open + 2..message.len() - 1].to_owned();
        return (message[..open].to_owned(), Some(category));
    }
    (message.to_owned(), None)
}

/// The diagnostic under construction: the header plus everything the
/// following shape lines recorded (the caret extent, the fix-it, the
/// attached notes).
struct Pending {
    header: Header,
    carets: u32,
    fix: Option<String>,
    notes: Vec<String>,
}

impl Pending {
    /// Builds the registry-shaped diagnostic: `HBR-0017`, the tool's
    /// severity, the recorded primary span and the attached lines.
    fn build(self) -> Diagnostic {
        let span = Span::new(
            self.header.file.clone(),
            self.header.line,
            self.header.column,
            self.header.line,
            self.header.column.saturating_add(self.carets),
        );
        let (message, category) = split_category(&self.header.message);
        let mut diagnostic = Diagnostic::new(
            crate::Code::new(COMPILER_DIAGNOSTIC),
            message,
            "read the tool's own text in the message; the recorded span, \
             notes and fix-its render in the dashboard",
        )
        .with_severity(self.header.severity)
        .with_context("tool_file", self.header.file.clone())
        .with_context("tool_line", self.header.line.to_string())
        .with_context("tool_column", self.header.column.to_string())
        .with_label(span.clone(), "the recorded caret range", true);
        if let Some(category) = category {
            diagnostic = diagnostic.with_context("category", category);
        }
        for note in self.notes {
            diagnostic = diagnostic.with_note(note);
        }
        if let Some(replacement) = self.fix {
            diagnostic = diagnostic.with_fix("apply the recorded fix-it", span, replacement);
        }
        diagnostic
    }
}

/// Parses a recorded clang/swiftc human diagnostic stream into
/// [`Diagnostic`]s: the header line opens a diagnostic, the caret line
/// fixes the span extent, an indented replacement line under the caret
/// becomes the fix-it, `note:` headers attach to the diagnostic they
/// follow, and `[-W...]` categories land in the `category` context key.
///
/// # Errors
///
/// [`Diagnostic`] `HBR-0016` when any line is outside the recorded
/// grammar (P2: nothing silently dropped).
pub fn parse_text_diagnostics(text: &str) -> Result<Vec<Diagnostic>, Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut pending: Option<Pending> = None;
    let mut after_caret = false;
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        if raw.trim().is_empty() {
            if let Some(built) = pending.take() {
                diagnostics.push(built.build());
            }
            after_caret = false;
            continue;
        }
        if caret_run(raw).is_some() {
            match pending.as_mut() {
                Some(state) => {
                    state.carets = u32::try_from(caret_run(raw).unwrap_or(1)).unwrap_or(u32::MAX);
                    after_caret = true;
                }
                None => {
                    return Err(unreadable(
                        line_no,
                        "caret line without a diagnostic header",
                    ));
                }
            }
            continue;
        }
        if after_caret && raw.starts_with([' ', '\t']) {
            // The recorded fix-it: the replacement text the tool prints
            // under the caret line, aligned to the column.
            match pending.as_mut() {
                Some(state) => {
                    state.fix = Some(raw.trim().to_owned());
                    after_caret = false;
                }
                None => {
                    return Err(unreadable(
                        line_no,
                        "fix-it line without a diagnostic header",
                    ));
                }
            }
            continue;
        }
        if pending.is_some() && raw.starts_with([' ', '\t']) {
            // The tool's source snippet line between the header and the
            // caret: recorded, not part of the diagnostic.
            continue;
        }
        let header = parse_header(line_no, raw)?;
        if header.severity == Severity::Note {
            // A note header attaches to the diagnostic it
            // follows (the built one, or the one still pending);
            // a leading note stands alone.
            let note_text = format!(
                "{}:{}:{}: {}",
                header.file, header.line, header.column, header.message
            );
            match pending.as_mut() {
                Some(state) => state.notes.push(note_text),
                None => {
                    if let Some(last) = diagnostics.last_mut() {
                        *last = last.clone().with_note(note_text);
                    } else {
                        let state = Pending {
                            header,
                            carets: 1,
                            fix: None,
                            notes: vec![note_text],
                        };
                        diagnostics.push(state.build());
                    }
                }
            }
            after_caret = false;
        } else {
            if let Some(built) = pending.take() {
                diagnostics.push(built.build());
            }
            pending = Some(Pending {
                header,
                carets: 1,
                fix: None,
                notes: Vec::new(),
            });
            after_caret = false;
        }
    }
    if let Some(built) = pending.take() {
        diagnostics.push(built.build());
    }
    Ok(diagnostics)
}

/// Parses the ld `Undefined symbols for architecture <arch>:` block into
/// its symbols and referencing sites (HM-105 A3's input).
///
/// # Errors
///
/// [`Diagnostic`] `HBR-0016` when a line is outside the block grammar.
pub fn parse_undefined_symbols(text: &str) -> Result<UndefinedSymbols, Diagnostic> {
    let mut arch = None;
    let mut symbols = Vec::new();
    let mut current: Option<UndefinedSymbol> = None;
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim_end();
        if arch.is_none() {
            let Some(rest) = line.strip_prefix("Undefined symbols for architecture ") else {
                return Err(unreadable(line_no, raw));
            };
            let Some(rest) = rest.strip_suffix(':') else {
                return Err(unreadable(line_no, "the block header does not end in ':'"));
            };
            arch = Some(rest.to_owned());
            continue;
        }
        if line.starts_with("ld: symbol(s) not found for architecture ")
            || line.starts_with("clang: error:")
        {
            if let Some(previous) = current.take() {
                symbols.push(previous);
            }
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix('"') {
            let Some(symbol) = rest.strip_suffix("\", referenced from:") else {
                return Err(unreadable(line_no, raw));
            };
            if let Some(previous) = current.take() {
                symbols.push(previous);
            }
            current = Some(UndefinedSymbol {
                symbol: symbol.to_owned(),
                referenced_from: Vec::new(),
            });
            continue;
        }
        if line.starts_with("    ") {
            match current.as_mut() {
                Some(symbol) => symbol.referenced_from.push(line.trim().to_owned()),
                None => return Err(unreadable(line_no, "a reference without a symbol entry")),
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        return Err(unreadable(line_no, raw));
    }
    let Some(arch) = arch else {
        return Err(unreadable(
            0,
            "no 'Undefined symbols for architecture' header",
        ));
    };
    if let Some(current) = current.take() {
        symbols.push(current);
    }
    Ok(UndefinedSymbols { arch, symbols })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLANG: &str = include_str!("../tests/fixtures/hm105_clang_recorded.txt");
    const SWIFTC: &str = include_str!("../tests/fixtures/hm105_swiftc_recorded.txt");
    const LD: &str = include_str!("../tests/fixtures/hm105_ld_undefined.txt");

    #[test]
    fn clang_recorded_parses_span_note_fix_and_category() {
        let diagnostics = parse_text_diagnostics(CLANG).expect("the recorded clang output reads");
        assert_eq!(diagnostics.len(), 2, "the error and the warning parse");
        let error = &diagnostics[0];
        assert_eq!(error.severity(), Severity::Error);
        assert_eq!(error.message(), "use of undeclared identifier 'setColor'");
        let label = error.labels().first().expect("the primary label");
        assert_eq!(label.span.file, "/Users/demo/Sources/Render/Tiles.c");
        assert_eq!(label.span.start.line, 12);
        assert_eq!(label.span.start.column, 5);
        assert_eq!(label.span.end.column, 13, "the caret run widens the span");
        let fix = error.fix().expect("the recorded fix-it");
        assert_eq!(
            fix.edits.first().expect("one edit").replacement,
            "tintColor"
        );
        assert_eq!(error.notes().len(), 1, "the note header attached");
        assert!(
            error
                .notes()
                .first()
                .expect("note")
                .contains("did you mean 'tintColor'?")
        );
        let warning = &diagnostics[1];
        assert_eq!(warning.severity(), Severity::Warning);
        assert_eq!(
            warning.context().get("category"),
            Some(&"-Wunused-variable".to_owned()),
            "the [-W...] category lands in context"
        );
    }

    #[test]
    fn swiftc_recorded_parses_the_same_grammar() {
        let diagnostics = parse_text_diagnostics(SWIFTC).expect("the recorded swiftc output reads");
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(
            diagnostics[0].message(),
            "use of unresolved identifier 'sharde'"
        );
        assert_eq!(
            diagnostics[0].notes().first().expect("the swiftc note"),
            "/Users/demo/Sources/App/ViewModel.swift:7:16: did you mean 'shared'?"
        );
        assert_eq!(
            diagnostics[0]
                .labels()
                .first()
                .expect("span")
                .span
                .start
                .column,
            16
        );
        assert_eq!(
            diagnostics[1]
                .labels()
                .first()
                .expect("span")
                .span
                .start
                .column,
            24
        );
    }

    #[test]
    fn garbage_lines_refuse_typed() {
        let error = parse_text_diagnostics("??? total nonsense ???\n").expect_err("refuses");
        assert_eq!(error.code().to_string(), "HBR-0016", "the refusal is typed");
    }

    #[test]
    fn ld_block_parses_symbols_and_references() {
        let parsed = parse_undefined_symbols(LD).expect("the recorded ld block reads");
        assert_eq!(parsed.arch, "arm64");
        assert_eq!(parsed.symbols.len(), 2);
        assert_eq!(parsed.symbols[0].symbol, "_OBJC_CLASS_$_DateFormatter");
        assert_eq!(parsed.symbols[0].referenced_from.len(), 1);
        assert_eq!(parsed.symbols[1].referenced_from.len(), 2);
    }
}
