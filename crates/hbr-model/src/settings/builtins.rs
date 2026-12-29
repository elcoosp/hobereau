//! The hermetic builtin settings (HM-19): the [`crate::SettingsContext`] they
//! are computed from and the builtin layer values. Every build-product
//! directory lives under the workspace-relative `.hobereau/build` tree —
//! never a `DerivedData` path hashed from an absolute checkout (A.6,
//! HM-19 A4). The one documented exception is the OS-directory table
//! ([`SYSTEM_DIRECTORY_BUILTINS`]): xcodebuild's probed system paths
//! (`SYSTEM_LIBRARY_DIR = /System/Library`, HM-55 iina) are OS constants,
//! identical across checkouts and hosts, not host-specific paths.

use std::collections::BTreeMap;

use crate::platform::Platform;

/// The OS-directory builtins xcodebuild provides (probed with
/// `xcodebuild -showBuildSettings` on Xcode 26.4, HM-55): the fixed macOS
/// system directories build settings reference through macros such as
/// `$(SYSTEM_LIBRARY_DIR)/PrivateFrameworks` (iina's xcconfig). These are
/// OS constants — the same on every checkout and host — so they live in
/// the builtin layer without leaking a checkout path (A.6's exclusion is
/// host/checkout paths, not OS-owned roots).
const SYSTEM_DIRECTORY_BUILTINS: &[(&str, &str)] = &[
    ("LOCAL_ADMIN_APPS_DIR", "/Applications/Utilities"),
    ("LOCAL_APPS_DIR", "/Applications"),
    ("LOCAL_DEVELOPER_DIR", "/Library/Developer"),
    ("LOCAL_LIBRARY_DIR", "/Library"),
    ("SYSTEM_ADMIN_APPS_DIR", "/Applications/Utilities"),
    ("SYSTEM_APPS_DIR", "/Applications"),
    ("SYSTEM_CORE_SERVICES_DIR", "/System/Library/CoreServices"),
    ("SYSTEM_DEMOS_DIR", "/Applications/Extras"),
    (
        "SYSTEM_DEXT_INSTALL_PATH",
        "/System/Library/DriverExtensions",
    ),
    ("SYSTEM_DOCUMENTATION_DIR", "/Library/Documentation"),
    ("SYSTEM_KEXT_INSTALL_PATH", "/System/Library/Extensions"),
    ("SYSTEM_LIBRARY_DIR", "/System/Library"),
];

/// The context one target's settings are evaluated under: the identity
/// the builtin settings are computed from, plus the `sdk`/`arch` values
/// conditional settings match against (`None` = the parameter is absent,
/// which matches only the `*` pattern).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsContext {
    /// The project name (`PROJECT_NAME`).
    pub project_name: String,
    /// The target name (`TARGET_NAME`).
    pub target_name: String,
    /// The build configuration (`CONFIGURATION`, `"Debug"`/`"Release"`).
    pub configuration: String,
    /// The platform (`PLATFORM_NAME`; phase 1 is macOS-only, HM-66
    /// widens the set).
    pub platform: Platform,
    /// The SDK condition value (`KEY[sdk=…]`); `None` when the caller
    /// does not evaluate against a concrete SDK.
    pub sdk: Option<String>,
    /// The probed SDK's version string (`"26.4"`, `"10.15.4"`), the input
    /// the `SDK_VERSION*` builtins encode; `None` when no SDK was probed
    /// (references then fail closed as unknown variables).
    pub sdk_version: Option<String>,
    /// The architecture condition value (`KEY[arch=…]`).
    pub arch: Option<String>,
}

impl SettingsContext {
    /// A context for one project/target/configuration/platform with no
    /// condition values.
    #[must_use]
    pub fn new(
        project_name: impl Into<String>,
        target_name: impl Into<String>,
        configuration: impl Into<String>,
        platform: Platform,
    ) -> Self {
        SettingsContext {
            project_name: project_name.into(),
            target_name: target_name.into(),
            configuration: configuration.into(),
            platform,
            sdk: None,
            sdk_version: None,
            arch: None,
        }
    }

    /// Sets the SDK condition value.
    #[must_use]
    pub fn with_sdk(mut self, sdk: impl Into<String>) -> Self {
        self.sdk = Some(sdk.into());
        self
    }

    /// Sets the probed SDK's version string (the `SDK_VERSION*` builtins'
    /// input; `"26.4"` or `"10.15.4"`).
    #[must_use]
    pub fn with_sdk_version(mut self, version: impl Into<String>) -> Self {
        self.sdk_version = Some(version.into());
        self
    }

    /// Sets the architecture condition value.
    #[must_use]
    pub fn with_arch(mut self, arch: impl Into<String>) -> Self {
        self.arch = Some(arch.into());
        self
    }

    /// The condition values conditionals match against, in the canonical
    /// parameter order.
    pub(crate) fn condition_values(&self) -> [(&str, Option<&str>); 3] {
        [
            ("sdk", self.sdk.as_deref()),
            ("arch", self.arch.as_deref()),
            ("platform", Some(self.platform.as_str())),
        ]
    }

    /// The builtin layer values for this context. Paths are
    /// workspace-relative; the directory chain mirrors the Swift Build
    /// spec defaults (`BUILT_PRODUCTS_DIR = $(CONFIGURATION_BUILD_DIR)`,
    /// `CONFIGURATION_BUILD_DIR = $(BUILD_DIR)`,
    /// `DERIVED_FILE_DIR = $(TEMP_DIR)/DerivedSources`) re-rooted under
    /// the hermetic `.hobereau/build` tree (docs/adr/0016).
    #[must_use]
    pub(crate) fn builtin_values(&self) -> BTreeMap<String, String> {
        let build_dir = format!(".hobereau/build/{}", self.configuration);
        let mut values: BTreeMap<String, String> = [
            ("SRCROOT".to_owned(), ".".to_owned()),
            // CoreBuildSystem.xcspec: `PROJECT_DIR` defaults to `$(SRCROOT)`;
            // iina's pbxproj settings reference `$(PROJECT_DIR)/deps/lib`.
            ("PROJECT_DIR".to_owned(), "$(SRCROOT)".to_owned()),
            ("SYMROOT".to_owned(), ".hobereau/build".to_owned()),
            ("BUILD_DIR".to_owned(), build_dir),
            (
                "CONFIGURATION_BUILD_DIR".to_owned(),
                "$(BUILD_DIR)".to_owned(),
            ),
            (
                "BUILT_PRODUCTS_DIR".to_owned(),
                "$(CONFIGURATION_BUILD_DIR)".to_owned(),
            ),
            ("OBJROOT".to_owned(), "$(BUILD_DIR)/obj".to_owned()),
            (
                "TEMP_DIR".to_owned(),
                "$(OBJROOT)/$(TARGET_NAME)".to_owned(),
            ),
            (
                "DERIVED_FILE_DIR".to_owned(),
                "$(TEMP_DIR)/DerivedSources".to_owned(),
            ),
            ("PROJECT_NAME".to_owned(), self.project_name.clone()),
            ("TARGET_NAME".to_owned(), self.target_name.clone()),
            ("CONFIGURATION".to_owned(), self.configuration.clone()),
            (
                "PLATFORM_NAME".to_owned(),
                self.platform.as_str().to_owned(),
            ),
            // HM-113: `EFFECTIVE_PLATFORM_NAME` — the SDK suffix the
            // pods-style layers chain through
            // (`PODS_CONFIGURATION_BUILD_DIR = ...$(EFFECTIVE_PLATFORM_NAME)`).
            // The device flavors below; the simulator flavors ride the
            // environment (HM-66+), and macOS carries the empty suffix
            // exactly as xcodebuild reports it.
            (
                "EFFECTIVE_PLATFORM_NAME".to_owned(),
                match self.platform {
                    Platform::MacOs => String::new(),
                    Platform::Ios => "-iphoneos".to_owned(),
                    Platform::TvOs => "-appletvos".to_owned(),
                    Platform::WatchOs => "-watchos".to_owned(),
                    Platform::VisionOs => "-xros".to_owned(),
                    Platform::Catalyst => "-maccatalyst".to_owned(),
                },
            ),
        ]
        .into_iter()
        .collect();
        for (name, value) in SYSTEM_DIRECTORY_BUILTINS {
            values.insert((*name).to_owned(), (*value).to_owned());
        }
        if let Some(version) = self.sdk_version.as_deref().and_then(parse_sdk_version) {
            values.extend(sdk_version_builtins(self.platform, version));
        }
        values
    }
}

/// One parsed SDK version (`major`, `minor`, optional update).
type SdkVersion = (u32, u32, u32);

/// Parses the probed SDK's version string: one to three dot-separated
/// numeric components (missing components are zero); anything else is
/// `None` — a malformed version contributes no builtins and references
/// fail closed.
fn parse_sdk_version(version: &str) -> Option<SdkVersion> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut numbers = [0u32; 3];
    for (slot, part) in numbers.iter_mut().zip(&parts) {
        *slot = part.parse().ok()?;
    }
    Some((numbers[0], numbers[1], numbers[2]))
}

/// The `SDK_VERSION*` builtins for one parsed version, following the
/// Swift Build encoding (`Sources/SWBCore/Settings/Settings.swift`): the
/// legacy macOS spelling (`major <= 10` on macOS) treats the second
/// component as the "major" half; the modern spelling rounds the major
/// component and packs the technical version into `_MINOR`.
fn sdk_version_builtins(
    platform: Platform,
    (major, minor, update): SdkVersion,
) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    values.insert("SDK_VERSION".to_owned(), format!("{major}.{minor}"));
    values.insert(
        "SDK_VERSION_ACTUAL".to_owned(),
        format!("{major}{minor:02}{update:02}"),
    );
    if platform == Platform::MacOs && major <= 10 {
        values.insert(
            "SDK_VERSION_MAJOR".to_owned(),
            format!("{major}{minor:02}00"),
        );
        values.insert(
            "SDK_VERSION_MINOR".to_owned(),
            format!("{minor}{update:02}"),
        );
    } else {
        values.insert("SDK_VERSION_MAJOR".to_owned(), format!("{major}0000"));
        values.insert(
            "SDK_VERSION_MINOR".to_owned(),
            format!("{major}{minor:02}00"),
        );
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_values_carry_the_parameter_order() {
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs)
            .with_sdk("macosx")
            .with_arch("arm64");
        assert_eq!(
            context.condition_values(),
            [
                ("sdk", Some("macosx")),
                ("arch", Some("arm64")),
                ("platform", Some("macos"))
            ],
            "the HM-71 `KEY[platform=…]` condition rides the canonical order"
        );
    }

    #[test]
    fn sdk_version_builtins_come_from_the_probed_version() {
        let context =
            SettingsContext::new("P", "T", "Debug", Platform::MacOs).with_sdk_version("26.4");
        let values = context.builtin_values();
        assert_eq!(
            values.get("SDK_VERSION_MAJOR").map(String::as_str),
            Some("260000")
        );
        assert_eq!(
            values.get("SDK_VERSION_MINOR").map(String::as_str),
            Some("260400")
        );
        let absent = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        assert!(
            !absent.builtin_values().contains_key("SDK_VERSION_MAJOR"),
            "no probed SDK version means no invented builtin"
        );
        let malformed =
            SettingsContext::new("P", "T", "Debug", Platform::MacOs).with_sdk_version("26.x");
        assert!(
            !malformed.builtin_values().contains_key("SDK_VERSION_MAJOR"),
            "a malformed version contributes no builtins"
        );
    }

    #[test]
    fn builtin_paths_stay_under_hobereau_build() {
        let context = SettingsContext::new("P", "T", "Release", Platform::MacOs);
        let values = context.builtin_values();
        for name in [
            "SRCROOT",
            "SYMROOT",
            "BUILD_DIR",
            "CONFIGURATION_BUILD_DIR",
            "BUILT_PRODUCTS_DIR",
            "OBJROOT",
            "TEMP_DIR",
            "DERIVED_FILE_DIR",
        ] {
            let value = values
                .get(name)
                .unwrap_or_else(|| panic!("{name} is a builtin"));
            assert!(
                value.starts_with(".hobereau/") || value == "." || value.starts_with("$("),
                "{name}={value} must be hermetic or a macro chain into the hermetic tree"
            );
            assert!(!value.starts_with('/'), "{name}={value} must be relative");
        }
        assert_eq!(values["CONFIGURATION"], "Release");
        assert_eq!(values["PLATFORM_NAME"], "macos");
    }

    #[test]
    fn system_directory_builtins_are_the_probed_xcodebuild_table() {
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        let values = context.builtin_values();
        for (name, value) in SYSTEM_DIRECTORY_BUILTINS {
            assert_eq!(
                values.get(*name).map(String::as_str),
                Some(*value),
                "{name} is seeded with its xcodebuild value"
            );
        }
        assert_eq!(
            values.get("SYSTEM_LIBRARY_DIR").map(String::as_str),
            Some("/System/Library")
        );
        assert_eq!(
            values.get("PROJECT_DIR").map(String::as_str),
            Some("$(SRCROOT)"),
            "PROJECT_DIR chains to the hermetic SRCROOT (CoreBuildSystem.xcspec)"
        );
    }
}
