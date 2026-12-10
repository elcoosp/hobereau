//! The Swift-stdlib embed policy (HM-47 scope: "swift-stdlib-tool
//! equivalent: embed libswift*.dylib only when the deployment target
//! lacks the OS stdlib"): the (platform, deployment target) consult
//! against the OS release that started shipping the Swift runtime.
//! Thresholds: macOS 10.14.4+, iOS 12.2+, tvOS 12.2+, watchOS 5.2+ and
//! every visionOS target ship the runtime — embedding is skipped; older
//! targets lack it — embedding is performed
//! ([`embed_stdlib`](crate::embed_stdlib)). An unknown platform or an
//! unparsable deployment target fails closed (`HBR-0815`); the policy
//! never guesses.

use crate::error::{BundleError, BundleResult};

/// The stdlib embed decision for one (platform, deployment target) pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StdlibDecision {
    /// The deployment target's OS ships the Swift runtime; embedding is
    /// skipped and no stdlib dylib installs.
    ShippedInOs,
    /// The deployment target's OS lacks the Swift runtime; the stdlib
    /// dylibs embed into `Contents/Frameworks`.
    Embed,
}

/// Consults the stdlib policy (HM-47 A3): the OS release that started
/// shipping the Swift runtime per platform decides between
/// [`StdlibDecision::ShippedInOs`] (skip) and
/// [`StdlibDecision::Embed`] (perform).
///
/// # Errors
///
/// [`BundleError::StdlibPolicyInvalid`] (`HBR-0815`) for a platform
/// outside the policy table or an unparsable deployment target.
pub fn stdlib_decision(platform: &str, min_os: &str) -> BundleResult<StdlibDecision> {
    let version = parse_version(min_os)?;
    // The (platform, first OS release shipping the Swift runtime)
    // table. visionOS shipped Swift from its first release, so every
    // numeric target compares at-or-above the 1.0 threshold.
    let threshold: [u64; 3] = match platform {
        "macos" => [10, 14, 4],
        "ios" | "tvos" => [12, 2, 0],
        "watchos" => [5, 2, 0],
        "visionos" => [1, 0, 0],
        other => {
            return Err(BundleError::StdlibPolicyInvalid {
                detail: format!(
                    "{other:?} is outside the stdlib policy table (macos, ios, tvos, \
                     watchos, visionos); extend it through the policy's owning milestone"
                ),
            });
        }
    };
    if version_at_least(&version, &threshold) {
        Ok(StdlibDecision::ShippedInOs)
    } else {
        Ok(StdlibDecision::Embed)
    }
}

/// Parses a dotted numeric version (`"13.0"`, `"10.14.4"`) into its
/// components. Unparsable components fail closed.
fn parse_version(version: &str) -> BundleResult<Vec<u64>> {
    if version.is_empty() {
        return Err(BundleError::StdlibPolicyInvalid {
            detail: "the deployment target must not be empty".to_owned(),
        });
    }
    version
        .split('.')
        .map(|component| {
            component
                .parse::<u64>()
                .map_err(|_| BundleError::StdlibPolicyInvalid {
                    detail: format!(
                        "deployment target {version:?} carries a non-numeric component \
                         {component:?}"
                    ),
                })
        })
        .collect()
}

/// Whether `version` is at or above `threshold`, comparing component by
/// component; missing components compare as zero (`"10.14"` < `"10.14.4"`).
fn version_at_least(version: &[u64], threshold: &[u64; 3]) -> bool {
    for (index, bound) in threshold.iter().enumerate() {
        let component = version.get(index).copied().unwrap_or(0);
        match component.cmp(bound) {
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Greater => return true,
            std::cmp::Ordering::Equal => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_matches_component_wise() {
        assert!(version_at_least(
            &parse_version("10.14.4").expect("parses"),
            &[10, 14, 4]
        ));
        assert!(version_at_least(
            &parse_version("13.0").expect("parses"),
            &[10, 14, 4]
        ));
        assert!(!version_at_least(
            &parse_version("10.14.3").expect("parses"),
            &[10, 14, 4]
        ));
        assert!(!version_at_least(
            &parse_version("10.14").expect("parses"),
            &[10, 14, 4]
        ));
        assert!(!version_at_least(
            &parse_version("9.9").expect("parses"),
            &[10, 14, 4]
        ));
        assert!(version_at_least(
            &parse_version("1.0").expect("parses"),
            &[1, 0, 0]
        ));
    }

    #[test]
    fn every_policy_platform_consults() {
        let shipped = |platform: &str, min_os: &str| {
            matches!(
                stdlib_decision(platform, min_os).expect("consults"),
                StdlibDecision::ShippedInOs
            )
        };
        let embeds = |platform: &str, min_os: &str| {
            matches!(
                stdlib_decision(platform, min_os).expect("consults"),
                StdlibDecision::Embed
            )
        };
        assert!(shipped("macos", "10.14.4"));
        assert!(embeds("macos", "10.14.3"));
        assert!(shipped("ios", "12.2"));
        assert!(embeds("ios", "12.1"));
        assert!(shipped("tvos", "12.2"));
        assert!(embeds("tvos", "12.1"));
        assert!(shipped("watchos", "5.2"));
        assert!(embeds("watchos", "5.1"));
        assert!(shipped("visionos", "1.0"));
    }

    #[test]
    fn unknown_platforms_and_unparsable_targets_fail_closed() {
        let unknown = stdlib_decision("beos", "1.0").expect_err("unknown platform");
        assert_eq!(unknown.diagnostic().code().to_string(), "HBR-0815");
        let unparsable = stdlib_decision("macos", "thirteen").expect_err("unparsable");
        assert_eq!(unparsable.diagnostic().code().to_string(), "HBR-0815");
        let empty = stdlib_decision("macos", "").expect_err("empty target");
        assert_eq!(empty.diagnostic().code().to_string(), "HBR-0815");
    }
}
