//! The HM-08 proptest strategies: reusable generators for hermetic tokens,
//! build-setting pairs and tool argv vectors. Downstream property tests
//! (settings expansion, key building, argv conformance) consume these so
//! every crate samples the same input shapes (HM-08 scope).

use std::collections::BTreeMap;

use proptest::prelude::*;

/// A valid repo-relative token: `PathToken::new` accepts it (1-5 segments,
/// lowercase alphanumerics, no `..`, no leading `/`, no `@` namespace).
pub fn strategy_token() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z][a-z0-9_-]{0,10}", 1..=5).prop_map(|segments| segments.join("/"))
}

/// A settings map: 0-8 unique upper-snake keys.
pub fn strategy_settings() -> impl Strategy<Value = BTreeMap<String, String>> {
    prop::collection::btree_map("[A-Z][A-Z0-9_]{0,12}", "[a-zA-Z0-9 ._/-]{1,24}", 0..=8)
}

/// A tool argv: a program name plus 0-6 printable single-line arguments
/// (no NUL, no newline — the spawn seam refuses those by construction).
pub fn strategy_argv() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        "[a-zA-Z0-9@/=_.-]{1,24}",
        1..=7, // argv[0] is the program; 1-7 keeps runs realistic
    )
}
