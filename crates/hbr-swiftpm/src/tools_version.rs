//! The `swift-tools-version` gate (HM-23 A4): parse the header value into
//! an ordered version and compare members' minimum tools versions against
//! it. A feature newer than the declared tools version is diagnosed, never
//! silently applied (milestones/HM-23.md A4; the minimums mirror the
//! versioned `PackageDescription` overlays, `@available(_PackageDescription,
//! introduced:)` — verified against the `SwiftPM` 6.0 snapshot sources).

/// A parsed `swift-tools-version` value (`5.9`, `5.10.1`), ordered by
/// numeric component comparison (`5.10 > 5.9`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ToolsVersion {
    major: u64,
    minor: u64,
    patch: u64,
}

impl ToolsVersion {
    /// The manifest default when no `swift-tools-version` header is
    /// present: `SwiftPM` loads manifests without a header as 4.0
    /// (`ToolsVersion.defaultToolsVersion`).
    pub(crate) const DEFAULT: ToolsVersion = ToolsVersion {
        major: 4,
        minor: 0,
        patch: 0,
    };

    /// Parses a header value (`"5.9"`, `"5.10.1"`) into a version. Every
    /// component is numeric; at most three components (`major.minor.patch`).
    pub(crate) fn parse(raw: &str) -> Option<ToolsVersion> {
        let mut components = [0_u64, 0, 0];
        let mut count = 0;
        for (index, part) in raw.split('.').enumerate() {
            if index >= 3 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            components[index] = part.parse().ok()?;
            count += 1;
        }
        if count == 0 {
            return None;
        }
        Some(ToolsVersion {
            major: components[0],
            minor: components[1],
            patch: components[2],
        })
    }

    /// The declared header value (`Some("5.9")`) or the manifest default.
    pub(crate) fn from_manifest(tools_version: Option<&str>) -> ToolsVersion {
        tools_version.and_then(Self::parse).unwrap_or(Self::DEFAULT)
    }

    /// Whether this version is at least `major.minor` (the member-gate
    /// comparisons).
    pub(crate) fn at_least(self, major: u64, minor: u64) -> bool {
        (self.major, self.minor) >= (major, minor)
    }

    /// The canonical rendering of the version (`"5.9"`, `"5.10.1"`).
    pub(crate) fn render(self) -> String {
        if self.patch == 0 {
            format!("{}.{}", self.major, self.minor)
        } else {
            format!("{}.{}.{}", self.major, self.minor, self.patch)
        }
    }

    /// The default `SWIFT_VERSION` for this tools version (`SwiftPM`'s
    /// default assignment `SWIFT_VERSION = toolsSwiftVersion`: tools 4 →
    /// swift 4, 5.x → 5, 6.x → 6; `PackageBuilder.buildSettings`).
    pub(crate) fn default_swift_version(self) -> &'static str {
        match self.major {
            0..=4 => "4",
            5 => "5",
            _ => "6",
        }
    }
}

/// The minimum tools version of one settings member, per the versioned
/// `PackageDescription` overlays (`@available(_PackageDescription,
/// introduced:)`, verified in the `SwiftPM` 6.0 snapshot):
///
/// | member | minimum | overlay |
/// |---|---|---|
/// | `define` / `unsafeFlags` / `headerSearchPath` / `linkedLibrary` / `linkedFramework` | 5.0 | `BuildSettings.swift` introduced 5.0 |
/// | `enableUpcomingFeature` / `enableExperimentalFeature` | 5.8 | `BuildSettings.swift` introduced 5.8 |
/// | `interoperabilityMode` | 5.9 | `BuildSettings.swift` introduced 5.9 |
/// | `swiftLanguageMode` | 6.0 | SE-0435, `SwiftPM` 6.0 |
///
/// The minimum required tools version for `member`, if it is one of the
/// gated members (HM-23 A4; the table mirrors the versioned
/// `PackageDescription` overlays).
pub(crate) fn member_gate(member: &str) -> Option<ToolsVersion> {
    let (major, minor) = match member {
        "define" | "unsafeFlags" | "headerSearchPath" | "linkedLibrary" | "linkedFramework" => {
            (5, 0)
        }
        "enableUpcomingFeature" | "enableExperimentalFeature" => (5, 8),
        "interoperabilityMode" => (5, 9),
        "swiftLanguageMode" => (6, 0),
        _ => return None,
    };
    Some(ToolsVersion {
        major,
        minor,
        patch: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_not_lexically() {
        let five_ten = ToolsVersion::parse("5.10").expect("parses");
        let five_nine = ToolsVersion::parse("5.9").expect("parses");
        assert!(five_ten > five_nine, "5.10 > 5.9");
        assert!(ToolsVersion::parse("5.9.1").expect("parses") > five_nine);
        assert_eq!(ToolsVersion::parse("6.0"), ToolsVersion::parse("6"));
    }

    #[test]
    fn garbage_versions_do_not_parse() {
        for raw in ["", "x", "5.", "5.x", "1.2.3.4", "-1"] {
            assert!(ToolsVersion::parse(raw).is_none(), "{raw} must not parse");
        }
    }

    #[test]
    fn missing_header_defaults_to_tools_4() {
        assert_eq!(
            ToolsVersion::from_manifest(None),
            ToolsVersion::parse("4.0").expect("const parses")
        );
        assert_eq!(
            ToolsVersion::from_manifest(None).default_swift_version(),
            "4"
        );
    }

    #[test]
    fn default_swift_versions_follow_the_tools_major() {
        assert_eq!(
            ToolsVersion::parse("5.9").unwrap().default_swift_version(),
            "5"
        );
        assert_eq!(
            ToolsVersion::parse("6.0").unwrap().default_swift_version(),
            "6"
        );
        assert_eq!(
            ToolsVersion::parse("4.2").unwrap().default_swift_version(),
            "4"
        );
    }

    #[test]
    fn member_gates_mirror_the_package_description_overlays() {
        let gate = |member| member_gate(member).expect("gated member");
        assert_eq!(gate("define"), ToolsVersion::parse("5").unwrap());
        assert_eq!(gate("unsafeFlags"), ToolsVersion::parse("5").unwrap());
        assert_eq!(gate("headerSearchPath"), ToolsVersion::parse("5").unwrap());
        assert_eq!(gate("linkedLibrary"), ToolsVersion::parse("5").unwrap());
        assert_eq!(gate("linkedFramework"), ToolsVersion::parse("5").unwrap());
        assert_eq!(
            gate("enableUpcomingFeature"),
            ToolsVersion::parse("5.8").unwrap()
        );
        assert_eq!(
            gate("enableExperimentalFeature"),
            ToolsVersion::parse("5.8").unwrap()
        );
        assert_eq!(
            gate("interoperabilityMode"),
            ToolsVersion::parse("5.9").unwrap()
        );
        assert_eq!(gate("swiftLanguageMode"), ToolsVersion::parse("6").unwrap());
        assert!(member_gate("strictMemorySafety").is_none());
        assert!(member_gate("bogus").is_none());
    }
}
