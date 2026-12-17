//! The diagnostics UX core (HM-105): dedupe across compilation units
//! with occurrence counts (A2) and the per-category `-Werror` policy.
//! The dedupe key is the primary span's location plus the message, so
//! the same shared-header warning compiled into three TUs is emitted
//! once with its occurrence count.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use hbr_diag::{Diagnostic, Severity};

/// One deduped diagnostic with its occurrence count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountedDiagnostic {
    /// The first-seen diagnostic (deterministic: the earliest stream
    /// wins, streams are folded in order).
    pub diagnostic: Diagnostic,
    /// How many times the key appeared across all streams.
    pub occurrences: usize,
}

/// The dedupe key: the primary label's `file:line:col` location plus the
/// message (the tool's own identity — same place, same words, same
/// diagnostic).
#[must_use]
pub fn dedupe_key(diagnostic: &Diagnostic) -> (String, String) {
    let location = diagnostic
        .labels()
        .iter()
        .find(|label| label.primary)
        .map(|label| label.span.location())
        .unwrap_or_default();
    (location, diagnostic.message().to_owned())
}

/// Folds the per-TU diagnostic streams into deduped entries sorted by
/// key (A2: "Duplicate diagnostics from shared headers across TUs are
/// emitted once with an occurrence count.").
#[must_use]
pub fn dedupe(streams: &[Vec<Diagnostic>]) -> Vec<CountedDiagnostic> {
    let mut counts: Vec<(CountedDiagnostic, (String, String))> = Vec::new();
    let mut index: std::collections::BTreeMap<(String, String), usize> =
        std::collections::BTreeMap::new();
    for stream in streams {
        for diagnostic in stream {
            let key = dedupe_key(diagnostic);
            if let Some(slot) = index.get(&key) {
                counts[*slot].0.occurrences += 1;
            } else {
                index.insert(key.clone(), counts.len());
                counts.push((
                    CountedDiagnostic {
                        diagnostic: diagnostic.clone(),
                        occurrences: 1,
                    },
                    key,
                ));
            }
        }
    }
    counts.sort_by(|a, b| a.1.cmp(&b.1));
    counts.into_iter().map(|(counted, _)| counted).collect()
}

/// Applies the per-category `-Werror` policy: a warning whose recorded
/// `[-W...]` category is in the policy set escalates to an error (the
/// categories ride the parser's `category` context key).
#[must_use]
pub fn enforce_category_policy(
    stream: &[Diagnostic],
    werror_categories: &BTreeSet<String>,
) -> Vec<Diagnostic> {
    stream
        .iter()
        .map(|diagnostic| {
            let escalate = diagnostic.severity() == Severity::Warning
                && diagnostic
                    .context()
                    .get("category")
                    .is_some_and(|category| werror_categories.contains(category));
            if escalate {
                diagnostic.clone().with_severity(Severity::Error)
            } else {
                diagnostic.clone()
            }
        })
        .collect()
}

/// The plain-mode rendering of the deduped list: one line per entry
/// with its occurrence count (deterministic, ASCII, no escapes).
#[must_use]
pub fn render_counted(counted: &[CountedDiagnostic]) -> String {
    let mut lines = Vec::new();
    for entry in counted {
        let location = entry
            .diagnostic
            .labels()
            .iter()
            .find(|label| label.primary)
            .map(|label| label.span.location())
            .unwrap_or_default();
        let severity = match entry.diagnostic.severity() {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
            Severity::Help => "help",
        };
        let mut line = format!("{severity} {location} {}", entry.diagnostic.message());
        if entry.occurrences > 1 {
            let _ = write!(line, " (x{})", entry.occurrences);
        }
        lines.push(line);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}
