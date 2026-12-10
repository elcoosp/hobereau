//! Semantic version parsing, ordering and display (`SwiftPM`'s `Version`
//! shape, HM-51 scope: "`PubGrub` resolution over git tags for from,
//! ranges, exact, branch, revision, path"). `SwiftPM` accepts one to three
//! numeric components (missing components are zero) plus an optional
//! `semver.org` prerelease; build metadata is accepted in the parse and
//! ignored for ordering and display.

use std::cmp::Ordering;
use std::fmt;

/// One dot-separated prerelease identifier (`semver.org` §2: numeric
/// identifiers compare numerically, alphanumeric lexically, and numeric
/// identifiers always sort below alphanumeric ones).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrereleaseToken {
    /// A numeric identifier (`1` in `1.2.3-beta.1`).
    Numeric(u64),
    /// An alphanumeric identifier (`beta` in `1.2.3-beta.1`).
    Word(String),
}

/// A semantic version (`SwiftPM` `Version`): `major.minor.patch` plus an
/// optional prerelease. One to three numeric components parse; missing
/// components are zero (`1.2` == `1.2.0`).
#[derive(Clone, Debug, Eq)]
pub struct SemVer {
    /// The major version.
    pub major: u64,
    /// The minor version.
    pub minor: u64,
    /// The patch version.
    pub patch: u64,
    /// The prerelease identifiers, in declaration order; empty for a
    /// release version.
    pub prerelease: Vec<PrereleaseToken>,
}

impl SemVer {
    /// Parses a version: one to three dot-separated numeric components,
    /// an optional `-prerelease` body, an ignored `+build` suffix.
    /// Returns `None` for anything else — git tags that do not parse as
    /// versions are skipped by the resolver, never half-parsed.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let without_build = text.split('+').next().unwrap_or(text);
        let (core, prerelease) = match without_build.split_once('-') {
            Some((core, rest)) if !rest.is_empty() => (core, Some(rest)),
            Some(_) => return None,
            None => (without_build, None),
        };
        let mut numbers = [0_u64; 3];
        let mut count = 0;
        for (index, component) in core.split('.').enumerate() {
            if index >= 3 || component.is_empty() {
                return None;
            }
            numbers[index] = component.parse().ok()?;
            count = index + 1;
        }
        if count == 0 {
            return None;
        }
        let mut tokens = Vec::new();
        if let Some(body) = prerelease {
            for identifier in body.split('.') {
                if identifier.is_empty() {
                    return None;
                }
                if let Ok(number) = identifier.parse::<u64>() {
                    tokens.push(PrereleaseToken::Numeric(number));
                } else if identifier
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    tokens.push(PrereleaseToken::Word(identifier.to_owned()));
                } else {
                    return None;
                }
            }
        }
        Some(SemVer {
            major: numbers[0],
            minor: numbers[1],
            patch: numbers[2],
            prerelease: tokens,
        })
    }

    /// Builds a release version from a `[major, minor, patch]` triple.
    #[must_use]
    pub const fn from_triple(triple: [u64; 3]) -> Self {
        SemVer {
            major: triple[0],
            minor: triple[1],
            patch: triple[2],
            prerelease: Vec::new(),
        }
    }
}

/// The semver prerelease ordering: numeric < word, numeric by value,
/// word lexicographically, prefix-equal shorter list sorts lower, and a
/// release sorts above any prerelease of the same core triple.
fn compare_prereleases(left: &[PrereleaseToken], right: &[PrereleaseToken]) -> Ordering {
    for (l, r) in left.iter().zip(right.iter()) {
        let ordering = match (l, r) {
            (PrereleaseToken::Numeric(l), PrereleaseToken::Numeric(r)) => l.cmp(r),
            (PrereleaseToken::Numeric(_), PrereleaseToken::Word(_)) => Ordering::Less,
            (PrereleaseToken::Word(_), PrereleaseToken::Numeric(_)) => Ordering::Greater,
            (PrereleaseToken::Word(l), PrereleaseToken::Word(r)) => l.cmp(r),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        let base =
            (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if base != Ordering::Equal {
            return base;
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            // A release sorts above every prerelease of the same core.
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => compare_prereleases(&self.prerelease, &other.prerelease),
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for SemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            let mut first = true;
            for token in &self.prerelease {
                let separator = if first { "-" } else { "." };
                first = false;
                match token {
                    PrereleaseToken::Numeric(value) => write!(f, "{separator}{value}")?,
                    PrereleaseToken::Word(word) => write!(f, "{separator}{word}")?,
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::SemVer;

    #[test]
    fn parse_accepts_one_to_three_components_and_prerelease() {
        assert_eq!(
            SemVer::parse("1").map(|v| (v.major, v.minor, v.patch)),
            Some((1, 0, 0))
        );
        assert_eq!(
            SemVer::parse("1.2").map(|v| (v.major, v.minor, v.patch)),
            Some((1, 2, 0))
        );
        assert_eq!(
            SemVer::parse("1.2.3").map(|v| (v.major, v.minor, v.patch)),
            Some((1, 2, 3))
        );
        let prerelease = SemVer::parse("2.0.0-beta.1").expect("prerelease parses");
        assert_eq!(prerelease.prerelease.len(), 2);
        assert_eq!(prerelease.to_string(), "2.0.0-beta.1");
        assert!(SemVer::parse("").is_none());
        assert!(SemVer::parse("1.2.3.4").is_none());
        assert!(SemVer::parse("1.x").is_none());
        assert!(SemVer::parse("1.2.3-").is_none());
    }

    #[test]
    fn ordering_follows_semver_2_0() {
        let versions: Vec<SemVer> = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.2",
            "2.0.0",
        ]
        .iter()
        .filter_map(|text| SemVer::parse(text))
        .collect();
        let mut sorted = versions.clone();
        sorted.sort();
        assert_eq!(versions, sorted, "the list is already in semver order");
        assert!(
            SemVer::parse("1.0.0-rc.1").expect("rc") > SemVer::parse("1.0.0-beta.11").expect("b"),
            "rc sorts above beta"
        );
        assert!(
            SemVer::parse("1.0.0").expect("release") > SemVer::parse("1.0.0-rc.1").expect("rc"),
            "a release sorts above its prerelease"
        );
    }
}
