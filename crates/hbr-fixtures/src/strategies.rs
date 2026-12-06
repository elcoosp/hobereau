//! Deterministic [`proptest`] strategies for the three domains HM-08
//! names — path tokens, build settings and tool argv. Every strategy
//! generates values that satisfy the repo's own contracts, so property
//! tests exercise the real invariants (a token always parses, an argv is
//! always well-formed).

use proptest::prelude::*;

/// A path segment drawn from a small deterministic alphabet: ASCII
/// lowercase letters, digits, `-`, `_` and `.`, never empty. The alphabet
/// keeps generated tokens normalized (no separators, no case-fold
/// collisions in the generator itself).
fn segment() -> impl Strategy<Value = String> {
    proptest::string::string_regex("[a-z0-9._-]{1,12}")
        .expect("the segment regex is a valid character class")
        // '.' and '..' are path-normalization operators, not name segments;
        // filtering them keeps every generated token repo-relative.
        .prop_filter("segments are never '.' or '..'", |segment| {
            segment != "." && segment != ".."
        })
}

/// A valid repo-relative path of 1-4 segments ending in a file-ish name:
/// `PathToken::new` accepts every generated value (property-tested in
/// `tests/strategies.rs`).
pub fn tokens() -> impl Strategy<Value = String> {
    (
        segment(),
        proptest::option::of(segment()),
        proptest::option::of(segment()),
    )
        .prop_map(|(first, second, third)| {
            let mut path = first;
            if let Some(part) = second {
                path.push('/');
                path.push_str(&part);
            }
            if let Some(part) = third {
                path.push('/');
                path.push_str(&part);
            }
            path
        })
}

/// A well-formed argv: a non-empty program segment plus 0-6 flag/value
/// segments (no leading `-` required beyond the program; segments never
/// contain NUL, which exec forbids).
pub fn argv() -> impl Strategy<Value = Vec<String>> {
    proptest::collection::vec(segment(), 1..=7)
}

/// Build settings as a sorted list of distinct key/value pairs (keys
/// uppercase identifiers, values printable ASCII), mirroring the
/// `SettingsStack` shape the model lowers into.
///
/// # Panics
///
/// Panics only when the built-in regexes fail to compile, which is a
/// programming error in this module, never a caller-visible condition.
pub fn settings() -> impl Strategy<Value = Vec<(String, String)>> {
    proptest::collection::vec(
        (
            proptest::string::string_regex("[A-Z][A-Z0-9_]{0,10}")
                .expect("the key regex is a valid character class"),
            segment(),
        ),
        0..=8,
    )
    .prop_map(|pairs| {
        let mut pairs = pairs;
        pairs.sort();
        pairs.dedup();
        // A settings stack maps each key once: keep the first value per
        // key after sorting (deterministic).
        pairs.dedup_by(|removed, kept| removed.0 == kept.0);
        pairs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strategies_smoke() {
        // The generators are total; the token contract is asserted against
        // hbr-fs' PathToken in tests/strategies.rs (hbr-fs is a dev-dependency).
        proptest!(|(token in tokens(), argv in argv(), settings in settings())| {
            prop_assert!(!token.starts_with('/') && !token.is_empty());
            for segment in token.split('/') {
                prop_assert!(segment != "." && segment != "..", "no normalization segments");
            }
            prop_assert!(!argv.is_empty());
            let mut keys: Vec<&String> = settings.iter().map(|(key, _)| key).collect();
            keys.sort();
            keys.dedup();
            prop_assert_eq!(keys.len(), settings.len(), "each key maps at most once");
        });
    }
}
