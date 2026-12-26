//! The version-gating table (HM-127 A3: "The version-gating table maps
//! each behavior to validated Xcode versions and doctor warns outside
//! the range"): every behavior the build path relies on carries its
//! validated Xcode window, and the support policy pins the majors the
//! doctor treats as healthy (N and N-1).
//!
//! The windows are the repository's own compatibility records — each row
//! cites the ADR or document that validated it — refined by the canary's
//! nightly runs (HM-127's T3 tier): when the newest Xcode beta moves a
//! behavior outside its window, the canary drift report names the row
//! and the doctor warns on the host. Windows are data, never guesses:
//! a row without a documented validation carries the window its cited
//! record carries, nothing wider.
// sdk-stamp: 26.2

/// One behavior's validated Xcode window: the closed range
/// `[min, max]` of `(major, minor)` Xcode versions the behavior is
/// validated on (`max` = `None` when the record documents no ceiling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BehaviorGate {
    /// The stable behavior key (kebab-case, matches the canary report's
    /// `version_gates` rows).
    pub behavior: &'static str,
    /// What the behavior is and which record validated the window.
    pub summary: &'static str,
    /// The lowest validated `(major, minor)` (inclusive).
    pub min: (u16, u16),
    /// The highest validated `(major, minor)` (inclusive), or `None`
    /// when the record documents no ceiling.
    pub max: Option<(u16, u16)>,
}

/// The version-gating table (the doctor and the canary both read this
/// one source of truth; the rows cite their validating records).
///
/// - `pbxproj-synchronized-folders`: ADR-0017's compatibility row 77
///   validates synchronized-folder lowering from Xcode 16.0 through the
///   Xcode 26 line, and records Xcode 27.2's `project.xcproj` JSON
///   format as outside the validated range — hence the ceiling.
/// - `metal-toolchain-component`: ADR-0025 (spike S12) validates the
///   separately downloadable Metal toolchain component from Xcode 26 on
///   (the doctor's `metal` check probes it).
/// - `compilation-caching`: docs/ARCHITECTURE.md and ADR-0024 validate
///   Xcode 26's LLVM-CAS compilation caching from Xcode 26 on.
/// - `swift-build-default-engine`: the SwiftPM-on-Swift-Build rollout
///   (swift.org forums update recorded in ROADMAP Appendix B, with the
///   Swift 6.4 default-engine change) is validated across the Xcode 26
///   line; the exact minor pin lands with the first canary T3 run and
///   tightens this row then.
pub const VALIDATED_BEHAVIORS: &[BehaviorGate] = &[
    BehaviorGate {
        behavior: "compilation-caching",
        summary: "Xcode 26 LLVM-CAS compilation caching (docs/ARCHITECTURE.md, \
                  ADR-0024)",
        min: (26, 0),
        max: None,
    },
    BehaviorGate {
        behavior: "metal-toolchain-component",
        summary: "the Metal toolchain is a separately downloadable component \
                  since Xcode 26 (ADR-0025); the doctor metal check probes it",
        min: (26, 0),
        max: None,
    },
    BehaviorGate {
        behavior: "pbxproj-synchronized-folders",
        summary: "synchronized-folder lowering validated Xcode 16.0 through 26 \
                  (ADR-0017 row 77); Xcode 27.2's JSON project format is outside \
                  the validated range",
        min: (16, 0),
        max: Some((26, 99)),
    },
    BehaviorGate {
        behavior: "swift-build-default-engine",
        summary: "SwiftPM builds on Swift Build across the Xcode 26 line \
                  (swift.org SwiftPM-on-Swift-Build update, ROADMAP Appendix B); \
                  the minor pin tightens with the first canary T3 run",
        min: (26, 0),
        max: None,
    },
];

/// The support policy (HM-127 scope: "support policy N and N-1"): the
/// doctor treats only the newest validated major (`N`) and its
/// predecessor as healthy. `N` is the newest major any behavior row
/// validates against (26 — the Xcode 26 line the repository's records
/// cover); the canary T3 runs raise it when a new major validates.
pub const SUPPORTED_MAX_MAJOR: u16 = 26;

/// `N-1`: one major behind `SUPPORTED_MAX_MAJOR`.
pub const SUPPORTED_MIN_MAJOR: u16 = SUPPORTED_MAX_MAJOR - 1;

/// Parses an `xcodebuild -version` output (line one: `Xcode 26.2`, line
/// two: `Build version 20C75`) into `(major, minor)`. Also accepts a
/// bare `N.N` line (the canary capture stamps record the same line the
/// tool prints). `None` when no version is readable — the lane never
/// guesses a version it cannot read (the `HBR-0318` convention).
#[must_use]
pub fn parse_xcode_version(text: &str) -> Option<(u16, u16)> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let number = line
        .strip_prefix("Xcode ")
        .unwrap_or(line)
        .split([' ', '\t', '('])
        .find(|token| !token.is_empty())?;
    let (major, minor) = number.split_once('.')?;
    let major: u16 = major.parse().ok()?;
    let minor: u16 = minor.parse().ok()?;
    Some((major, minor))
}

/// `true` when `version` is outside the support policy window (the
/// majors `N` and `N-1`).
#[must_use]
pub fn policy_outside(version: (u16, u16)) -> bool {
    version.0 < SUPPORTED_MIN_MAJOR || version.0 > SUPPORTED_MAX_MAJOR
}

/// The behaviors whose validated window excludes `version` (sorted in
/// table order): the rows the doctor's warn names and the canary's
/// version-gate section renders as drift.
#[must_use]
pub fn behaviors_outside(version: (u16, u16)) -> Vec<&'static str> {
    VALIDATED_BEHAVIORS
        .iter()
        .filter(|gate| version < gate.min || gate.max.is_some_and(|max| version > max))
        .map(|gate| gate.behavior)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        SUPPORTED_MAX_MAJOR, SUPPORTED_MIN_MAJOR, VALIDATED_BEHAVIORS, behaviors_outside,
        parse_xcode_version, policy_outside,
    };

    #[test]
    fn table_rows_carry_sorted_nonempty_windows() {
        let mut previous = "";
        for gate in VALIDATED_BEHAVIORS {
            assert!(!gate.behavior.is_empty(), "every row has a key");
            assert!(!gate.summary.is_empty(), "every row cites its record");
            if let Some(max) = gate.max {
                assert!(
                    max >= gate.min,
                    "{} window is non-empty (min {} < max {})",
                    gate.behavior,
                    gate.min.0,
                    max.0
                );
            }
            assert!(gate.behavior > previous, "rows are sorted by key");
            previous = gate.behavior;
        }
    }

    #[test]
    fn parse_reads_the_real_xcodebuild_output_shape() {
        let output = "Xcode 26.2\nBuild version 20C75\n";
        assert_eq!(parse_xcode_version(output), Some((26, 2)));
        assert_eq!(parse_xcode_version("26.2"), Some((26, 2)));
        assert_eq!(parse_xcode_version(""), None);
        assert_eq!(parse_xcode_version("no version here"), None);
    }

    #[test]
    fn policy_window_is_n_and_n_minus_one() {
        assert_eq!(SUPPORTED_MAX_MAJOR - SUPPORTED_MIN_MAJOR, 1, "N and N-1");
        assert!(!policy_outside((26, 2)), "N is inside");
        assert!(!policy_outside((25, 4)), "N-1 is inside");
        assert!(policy_outside((24, 9)), "N-2 is outside");
        assert!(policy_outside((27, 0)), "N+1 is outside");
    }

    #[test]
    fn outside_rows_name_the_excluded_behaviors() {
        let mut outside = behaviors_outside((27, 2));
        assert!(
            outside.contains(&"pbxproj-synchronized-folders"),
            "Xcode 27.2 is outside the synchronized-folder window: {outside:?}"
        );
        assert!(
            !outside.contains(&"metal-toolchain-component"),
            "26+ rows have no ceiling, so 27.2 stays inside them: {outside:?}"
        );
        outside = behaviors_outside((15, 0));
        assert_eq!(
            outside.len(),
            VALIDATED_BEHAVIORS.len(),
            "below every row's floor: {outside:?}"
        );
        assert!(behaviors_outside((26, 2)).is_empty(), "N is fully inside");
    }

    #[test]
    fn parse_refuses_malformed_versions_never_guesses() {
        for text in [
            "",
            "   \n\n",
            "Xcode 26",
            "Xcode 26.x",
            "Xcode 26.2.1",
            "Xcode",
            "Build version 20C75",
            "Xcode 99999999999999999999.0",
        ] {
            assert_eq!(parse_xcode_version(text), None, "{text:?} has no version");
        }
        assert_eq!(
            parse_xcode_version("Xcode 27.2 (22B47)\nBuild version 22B47\n"),
            Some((27, 2)),
            "the parenthesised build suffix is ignored"
        );
        assert_eq!(
            parse_xcode_version("\n  Xcode 25.4  \n"),
            Some((25, 4)),
            "leading blanks and padding do not matter"
        );
    }

    #[test]
    fn policy_window_boundaries_are_inclusive() {
        assert!(!policy_outside((SUPPORTED_MIN_MAJOR, 0)), "N-1 floor");
        assert!(!policy_outside((SUPPORTED_MAX_MAJOR, 99)), "N ceiling");
        assert!(policy_outside((SUPPORTED_MIN_MAJOR - 1, 99)), "below N-1");
        assert!(policy_outside((SUPPORTED_MAX_MAJOR + 1, 0)), "above N");
    }

    #[test]
    fn behavior_windows_are_inclusive_at_both_ends() {
        assert!(
            behaviors_outside((26, 99)).is_empty(),
            "the synchronized-folder ceiling (26.99) includes 26.99"
        );
        assert_eq!(
            behaviors_outside((27, 0)),
            VALIDATED_BEHAVIORS
                .iter()
                .filter(|gate| gate.max.is_some())
                .map(|gate| gate.behavior)
                .collect::<Vec<_>>(),
            "27.0 crosses every bounded ceiling and no floor"
        );
        assert!(
            !behaviors_outside((16, 0)).contains(&"pbxproj-synchronized-folders"),
            "the row's floor (16.0) is inclusive"
        );
        assert!(
            behaviors_outside((15, 99)).contains(&"pbxproj-synchronized-folders"),
            "below the floor is outside"
        );
    }
}
