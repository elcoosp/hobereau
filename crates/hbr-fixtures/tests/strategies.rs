//! HM-08 property tests over the strategies module: generated tokens
//! satisfy the hbr-fs `PathToken` contract, generated argv satisfies the
//! `ToolDriver` request contract, generated settings satisfy the
//! sorted-deduplicated settings shape.

use proptest::prelude::*;

use hbr_fixtures::{argv, settings, tokens};

proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(256))]

    /// Every generated token parses as a repo-relative PathToken and
    /// round-trips through its normalized form (HM-08 scope: "proptest
    /// strategies for tokens").
    #[test]
    fn generated_tokens_are_valid_path_tokens(token in tokens()) {
        let parsed = hbr_fs::PathToken::new(&token).expect("generated tokens are valid");
        prop_assert_eq!(parsed.as_str(), &token, "normalized text round-trips");
    }

    /// Every generated argv drives a ToolRequest with a non-empty program
    /// (HM-08 scope: "proptest strategies for ... argv").
    #[test]
    fn generated_argv_builds_valid_requests(argv in argv()) {
        let request = hbr_exec::ToolRequest::new(argv.clone(), "/repo");
        prop_assert_eq!(&request.argv, &argv);
        prop_assert_eq!(!argv[0].len(), 0);
    }

    /// Every generated settings list is sorted and deduplicated (HM-08
    /// scope: "proptest strategies for ... settings").
    #[test]
    fn generated_settings_are_sorted_and_unique(pairs in settings()) {
        let sorted = {
            let mut keys: Vec<&String> = pairs.iter().map(|(key, _)| key).collect();
            keys.sort();
            keys.dedup();
            keys.len()
        };
        prop_assert_eq!(sorted, pairs.len());
        for window in pairs.windows(2) {
            prop_assert!(window[0].0 <= window[1].0, "settings stay sorted");
        }
    }
}
