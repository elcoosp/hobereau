//! HM-08 proptest strategies (milestones/HM-08.md scope: "proptest
//! strategies for tokens, settings and argv"): the generated inputs ride
//! the deterministic seams — valid [`PathToken`]s, env-safe setting pairs
//! and printable argv vectors — and their properties are pinned here.

use std::collections::BTreeMap;

use hbr_exec::{EnvPolicy, ToolRequest};

const NUL: char = '\u{0000}';
use hbr_fixtures::{strategy_argv, strategy_settings, strategy_token};
use proptest::prelude::*;

proptest! {
    // Every generated token is a valid hermetic PathToken: repo-relative,
    // no '..', no absolute prefix — the strategy only emits what the seam
    // accepts, so hermeticity tests can rely on it.
    #[test]
    fn tokens_always_parse_as_path_tokens(token in strategy_token()) {
        let parsed = hbr_fs::PathToken::new(&token);
        prop_assert!(parsed.is_ok(), "generated token {token:?} must parse");
        prop_assert!(!token.contains(".."));
        prop_assert!(!token.starts_with('/'));
        prop_assert!(!token.starts_with('@'));
    }

    // Settings maps are deterministic in every seeded structure: the
    // BTreeMap renders sorted keys regardless of generation order.
    #[test]
    fn settings_maps_render_sorted_keys(map in strategy_settings()) {
        let sorted: BTreeMap<String, String> = map.clone().into_iter().collect();
        prop_assert_eq!(map.keys().cloned().collect::<Vec<_>>(), sorted.keys().cloned().collect::<Vec<_>>());
        for key in map.keys() {
            prop_assert!(key.chars().next().is_some_and(|c| c.is_ascii_uppercase()));
        }
    }

    // Argv vectors survive the ToolRequest round trip unchanged: no NUL,
    // no newline, non-empty program — the spawn seam's invariants.
    #[test]
    fn argv_keeps_the_request_round_trip_invariants(argv in strategy_argv()) {
        prop_assert!(!argv.is_empty());
        let request = ToolRequest::new(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            ".",
            "prop",
        );
        prop_assert_eq!(&request.argv, &argv);
        for part in &request.argv {
            prop_assert!(!part.contains(NUL));
            prop_assert!(!part.contains('\n'));
        }
    }

    #[test]
    fn envpolicy_scrub_is_closed_over_the_whitelist(map in strategy_settings()) {
        let tmp = std::path::PathBuf::from("/cache/tmp/prop");
        let policy = EnvPolicy::from_env(&map, &tmp);
        let scrubbed = policy.scrub();
        let allowed = ["PATH", "DEVELOPER_DIR", "SDKROOT", "TMPDIR", "LANG", "ZERO_AR_DATE"];
        for key in scrubbed.keys() {
            prop_assert!(
                allowed.contains(&key.as_str()),
                "scrubbed map leaked {key}"
            );
        }
    }
}
