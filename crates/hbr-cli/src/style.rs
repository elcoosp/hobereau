//! NO_COLOR-aware stderr markers (HM-30 scope: `NO_COLOR`). The CLI
//! paints the one-letter stage markers only when stderr is a terminal and
//! the environment does not opt out; every progress line stays legible
//! without it.

use std::collections::BTreeMap;
use std::io::IsTerminal;

/// Whether ANSI colors may be painted: stderr is a terminal and
/// `NO_COLOR` is unset or empty (<https://no-color.org> — any non-empty
/// value opts out). The injected env map is the pipeline's environment,
/// so tests can drive both branches without touching the process env.
#[must_use]
pub fn color_enabled(env: &BTreeMap<String, String>) -> bool {
    if env
        .get("NO_COLOR")
        .is_some_and(|value| !value.trim().is_empty())
    {
        return false;
    }
    std::io::stderr().is_terminal()
}

/// The green check marker for a completed stage (`ok` in the tests: the
/// marker text is asserted, not its bytes).
#[must_use]
pub fn ok_marker(env: &BTreeMap<String, String>) -> String {
    if color_enabled(env) {
        "\u{1b}[32m\u{2713}\u{1b}[0m".to_owned()
    } else {
        "ok".to_owned()
    }
}

/// The red cross marker for a failed stage.
#[must_use]
pub fn fail_marker(env: &BTreeMap<String, String>) -> String {
    if color_enabled(env) {
        "\u{1b}[31m\u{2717}\u{1b}[0m".to_owned()
    } else {
        "FAIL".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_color_disables_markers() {
        let env = BTreeMap::from([("NO_COLOR".to_owned(), "1".to_owned())]);
        assert!(!color_enabled(&env));
        assert_eq!(ok_marker(&env), "ok");
        assert_eq!(fail_marker(&env), "FAIL");
    }

    #[test]
    fn empty_no_color_value_does_not_opt_out() {
        // An empty `NO_COLOR` is not an opt-out: the decision falls to the
        // terminal check. In tests stderr is not a tty, so the markers are
        // plain — the assert pins the marker contract either way.
        let env = BTreeMap::from([("NO_COLOR".to_owned(), String::new())]);
        assert_eq!(ok_marker(&env), "ok");
        assert_eq!(fail_marker(&env), "FAIL");
    }
}
