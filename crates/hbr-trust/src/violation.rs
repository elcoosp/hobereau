//! Sandbox violation reporting (HM-52 scope: "sandbox violations reported
//! with the denied path where obtainable").
//!
//! A sandboxed child surfaces its refusals on stderr — the classic shape
//! is `<program>: <path>: Operation not permitted`. The scan reads the
//! captured stderr of a failed run and extracts the denied path when one
//! is obtainable; when the lines name no path the report says so honestly
//! (P2: never invent).

/// One reported sandbox violation of a failed script run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// The denied filesystem path, when a stderr line names one.
    pub denied_path: Option<String>,
    /// The verbatim stderr line the report came from (stable evidence for
    /// the diagnostic detail).
    pub line: String,
}

const DENIED_MARKERS: [&str; 2] = ["Operation not permitted", "Permission denied"];

/// Scans the captured stderr of a failed sandboxed run. Returns the first
/// violation-shaped line: a line carrying a denial marker whose leading
/// token looks like a filesystem path. `None` when the stderr carries no
/// recognizable violation (the failure was an ordinary script failure).
#[must_use]
pub fn scan_stderr(stderr: &[u8]) -> Option<Violation> {
    let text = String::from_utf8_lossy(stderr);
    for line in text.lines() {
        let trimmed = line.trim();
        if !DENIED_MARKERS.iter().any(|marker| trimmed.contains(marker)) {
            continue;
        }
        let denied_path = extract_path(trimmed);
        return Some(Violation {
            denied_path,
            line: trimmed.to_owned(),
        });
    }
    None
}

/// The denied path of one violation line, when obtainable: the LAST
/// whitespace-delimited token that renders as an absolute-looking path
/// (`/…`), separator characters stripped. The classic refusal shape is
/// `<program>: <path>: Operation not permitted` — the program is the
/// first path-like token, the denied path the last one before the
/// marker.
fn extract_path(line: &str) -> Option<String> {
    let mut denied = None;
    for token in line.split_whitespace() {
        let cleaned = token
            .trim_start_matches(|c: char| {
                !c.is_ascii_alphanumeric()
                    && c != '/'
                    && c != '.'
                    && c != '_'
                    && c != '-'
                    && c != '~'
            })
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/');
        if cleaned.starts_with('/') && cleaned.len() > 1 {
            denied = Some(cleaned.to_owned());
        }
    }
    denied
}

/// The diagnostic detail for a violation: the denied path when the stderr
/// named one, an honest `denied path not reported` otherwise.
#[must_use]
pub fn violation_detail(violation: &Violation) -> String {
    match &violation.denied_path {
        Some(path) => format!("denied path {path} ({} …)", first_words(&violation.line, 6)),
        None => format!(
            "denied path not reported ({})",
            first_words(&violation.line, 6)
        ),
    }
}

/// The first `max_words` words of `text` for compact evidence quoting.
fn first_words(text: &str, max_words: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().take(max_words).collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_the_denied_path_from_the_classic_line() {
        let stderr = b"/bin/sh: /Users/me/Build/Products/out.txt: Operation not permitted\n";
        let violation = scan_stderr(stderr).expect("violation found");
        assert_eq!(
            violation.denied_path.as_deref(),
            Some("/Users/me/Build/Products/out.txt")
        );
        let detail = violation_detail(&violation);
        assert!(
            detail.starts_with("denied path /Users/me/Build/Products/out.txt"),
            "detail names the path: {detail}"
        );
    }

    #[test]
    fn a_marker_without_a_path_reports_honestly() {
        let stderr = b"sh: Operation not permitted\n";
        let violation = scan_stderr(stderr).expect("violation found");
        assert_eq!(violation.denied_path, None);
        assert!(
            violation_detail(&violation).contains("denied path not reported"),
            "the report never invents a path"
        );
    }

    #[test]
    fn ordinary_stderr_is_no_violation() {
        assert!(scan_stderr(b"make: *** No rule to make target\n").is_none());
        assert!(scan_stderr(b"").is_none());
    }
}
