//! The hermetic builtin settings (HM-19): the [`crate::SettingsContext`] they
//! are computed from and the builtin layer values. Every builtin
//! directory lives under the workspace-relative `.hobereau/build` tree —
//! never a `DerivedData` path hashed from an absolute checkout (A.6,
//! HM-19 A4).

use std::collections::BTreeMap;

use crate::platform::Platform;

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
            arch: None,
        }
    }

    /// Sets the SDK condition value.
    #[must_use]
    pub fn with_sdk(mut self, sdk: impl Into<String>) -> Self {
        self.sdk = Some(sdk.into());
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
        [
            ("SRCROOT".to_owned(), ".".to_owned()),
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
        .collect()
    }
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
}
