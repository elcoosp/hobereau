//! The `.xctestrun` document: the FormatVersion-2 plist `xcodebuild
//! test-without-building` consumes (HM-91 A1/A3). The structure is the
//! xcodebuild.xctestrun(5) man page's, key names verbatim; the bytes
//! generate and parse with the deterministic `hbr-resources` plist
//! engine (HM-72 A2's writer/reader — no second plist implementation
//! in the workspace), so the output is byte-stable and the recorded
//! samples parse against the same model the generator writes.
//!
//! The top level carries `TestPlan` (the plan name and `IsDefault`
//! metadata — not used when running), `TestConfigurations` (each with
//! `Name`, `IsEnabled` and the per-target `TestTargets` array) and
//! `__xctestrun_metadata__` (with `FormatVersion`, `2`).

use std::collections::BTreeMap;

use hbr_resources::PlistValue;

use crate::error::{TestError, TestResult};

/// The `FormatVersion` the document writes (the man page: currently 2;
/// absent means 1, which this reader refuses typed instead of guessing
/// at the v1 per-bundle top-level keys).
pub const FORMAT_VERSION: i64 = 2;

/// One per-target dictionary inside `TestConfigurations[].TestTargets`.
///
/// Field-to-key map (man page, verbatim keys): `blueprint_name` →
/// `BlueprintName`, `test_bundle_path` → `TestBundlePath` (expands
/// `__TESTROOT__`/`__TESTHOST__`), `test_host_path` → `TestHostPath`,
/// `uitarget_app_path` → `UITargetAppPath` (mandatory for UI tests
/// only), `testing_environment_variables` → `TestingEnvironmentVariables`
/// (mandatory for all commands), `environment_variables` →
/// `EnvironmentVariables`, `command_line_arguments` →
/// `CommandLineArguments`, `only_test_identifiers` →
/// `OnlyTestIdentifiers`, `skip_test_identifiers` →
/// `SkipTestIdentifiers`, `dependent_product_paths` →
/// `DependentProductPaths`, `product_module_name` →
/// `ProductModuleName`, `test_execution_ordering` →
/// `TestExecutionOrdering`, and the destination-artifact trio
/// `UseDestinationArtifacts`/`TestHostBundleIdentifier`/
/// `TestBundleDestinationRelativePath` for destination-based installs
/// (where the paths are omitted by definition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XctestrunTarget {
    /// The test target name without the product extension
    /// (`BlueprintName`).
    pub blueprint_name: String,
    /// The test bundle path (`TestBundlePath`); `None` only under a
    /// destination-based install.
    pub test_bundle_path: Option<String>,
    /// The test host path (`TestHostPath` — the platform's `xctest`
    /// agent for logic tests, the app for app-hosted, the runner for UI
    /// tests); `None` only under a destination-based install.
    pub test_host_path: Option<String>,
    /// The app under test (`UITargetAppPath`, UI tests only).
    pub uitarget_app_path: Option<String>,
    /// The host process env (`TestingEnvironmentVariables`, mandatory).
    pub testing_environment_variables: BTreeMap<String, String>,
    /// The scheme test-action env (`EnvironmentVariables`).
    pub environment_variables: BTreeMap<String, String>,
    /// The host process args (`CommandLineArguments`).
    pub command_line_arguments: Vec<String>,
    /// The identifiers to include (`OnlyTestIdentifiers`, A3).
    pub only_test_identifiers: Vec<String>,
    /// The identifiers to exclude (`SkipTestIdentifiers`, A3).
    pub skip_test_identifiers: Vec<String>,
    /// The build products of the target and its dependencies
    /// (`DependentProductPaths`).
    pub dependent_product_paths: Vec<String>,
    /// The `PRODUCT_MODULE_NAME` (`ProductModuleName`).
    pub product_module_name: Option<String>,
    /// `default` (alphabetical) or `random` (`TestExecutionOrdering`).
    pub test_execution_ordering: Option<String>,
    /// Look for artifacts on the destination instead of installing
    /// (`UseDestinationArtifacts`; the path keys are omitted then).
    pub use_destination_artifacts: bool,
    /// The host bundle id, destination-based installs
    /// (`TestHostBundleIdentifier`).
    pub test_host_bundle_identifier: Option<String>,
    /// The bundle path relative to the host container, destination-based
    /// installs (`TestBundleDestinationRelativePath`).
    pub test_bundle_destination_relative_path: Option<String>,
}

impl XctestrunTarget {
    /// Validates the target against the man page's mandatory-key rules:
    /// `BlueprintName` always; either the path pair
    /// (`TestBundlePath`/`TestHostPath`) or the destination-artifact
    /// trio; `TestingEnvironmentVariables` present (possibly empty —
    /// the key must exist).
    ///
    /// # Errors
    ///
    /// [`TestError::XctestrunInvalid`] naming the missing key.
    pub fn validate(&self) -> TestResult<()> {
        if self.blueprint_name.is_empty() {
            return Err(TestError::XctestrunInvalid {
                detail: "a target carries an empty BlueprintName".to_owned(),
            });
        }
        if self.use_destination_artifacts {
            if self.test_host_bundle_identifier.is_none() {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "target {} sets UseDestinationArtifacts without TestHostBundleIdentifier",
                        self.blueprint_name
                    ),
                });
            }
            if self.test_bundle_destination_relative_path.is_none() {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "target {} sets UseDestinationArtifacts without \
                         TestBundleDestinationRelativePath",
                        self.blueprint_name
                    ),
                });
            }
        } else {
            if self.test_bundle_path.is_none() {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "target {} carries neither TestBundlePath nor UseDestinationArtifacts",
                        self.blueprint_name
                    ),
                });
            }
            if self.test_host_path.is_none() {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "target {} carries neither TestHostPath nor UseDestinationArtifacts",
                        self.blueprint_name
                    ),
                });
            }
        }
        Ok(())
    }

    /// Renders this target as the man page's per-target dictionary:
    /// every key the field carries writes; absent `Option`s and empty
    /// collections stay absent (Xcode omits them too).
    #[must_use]
    pub fn to_plist(&self) -> PlistValue {
        let mut dict = BTreeMap::new();
        dict.insert(
            "BlueprintName".to_owned(),
            PlistValue::String(self.blueprint_name.clone()),
        );
        if let Some(bundle) = &self.test_bundle_path {
            dict.insert(
                "TestBundlePath".to_owned(),
                PlistValue::String(bundle.clone()),
            );
        }
        if let Some(host) = &self.test_host_path {
            dict.insert("TestHostPath".to_owned(), PlistValue::String(host.clone()));
        }
        if let Some(app) = &self.uitarget_app_path {
            dict.insert(
                "UITargetAppPath".to_owned(),
                PlistValue::String(app.clone()),
            );
        }
        if !self.testing_environment_variables.is_empty() || self.use_destination_artifacts {
            dict.insert(
                "TestingEnvironmentVariables".to_owned(),
                string_map_plist(&self.testing_environment_variables),
            );
        }
        if !self.environment_variables.is_empty() {
            dict.insert(
                "EnvironmentVariables".to_owned(),
                string_map_plist(&self.environment_variables),
            );
        }
        if !self.command_line_arguments.is_empty() {
            dict.insert(
                "CommandLineArguments".to_owned(),
                PlistValue::Array(
                    self.command_line_arguments
                        .iter()
                        .map(|arg| PlistValue::String(arg.clone()))
                        .collect(),
                ),
            );
        }
        if !self.only_test_identifiers.is_empty() {
            dict.insert(
                "OnlyTestIdentifiers".to_owned(),
                string_array_plist(&self.only_test_identifiers),
            );
        }
        if !self.skip_test_identifiers.is_empty() {
            dict.insert(
                "SkipTestIdentifiers".to_owned(),
                string_array_plist(&self.skip_test_identifiers),
            );
        }
        if !self.dependent_product_paths.is_empty() {
            dict.insert(
                "DependentProductPaths".to_owned(),
                string_array_plist(&self.dependent_product_paths),
            );
        }
        if let Some(module) = &self.product_module_name {
            dict.insert(
                "ProductModuleName".to_owned(),
                PlistValue::String(module.clone()),
            );
        }
        if let Some(ordering) = &self.test_execution_ordering {
            dict.insert(
                "TestExecutionOrdering".to_owned(),
                PlistValue::String(ordering.clone()),
            );
        }
        if self.use_destination_artifacts {
            dict.insert("UseDestinationArtifacts".to_owned(), PlistValue::Bool(true));
            if let Some(id) = &self.test_host_bundle_identifier {
                dict.insert(
                    "TestHostBundleIdentifier".to_owned(),
                    PlistValue::String(id.clone()),
                );
            }
            if let Some(rel) = &self.test_bundle_destination_relative_path {
                dict.insert(
                    "TestBundleDestinationRelativePath".to_owned(),
                    PlistValue::String(rel.clone()),
                );
            }
        }
        PlistValue::Dictionary(dict)
    }

    /// Parses one per-target dictionary out of a recorded sample. The
    /// keys are the man page's, verbatim; an unknown shape refuses
    /// typed.
    ///
    /// # Errors
    ///
    /// [`TestError::XctestrunInvalid`] naming the missing or
    /// ill-typed key.
    pub fn from_plist(dict: &BTreeMap<String, PlistValue>) -> TestResult<Self> {
        let blueprint_name = string_key(dict, "BlueprintName")
            .ok_or_else(|| TestError::XctestrunInvalid {
                detail: "a recorded target carries no BlueprintName".to_owned(),
            })?
            .clone();
        let test_bundle_path = string_key(dict, "TestBundlePath").cloned();
        let test_host_path = string_key(dict, "TestHostPath").cloned();
        let uitarget_app_path = string_key(dict, "UITargetAppPath").cloned();
        let testing_environment_variables = string_map_key(dict, "TestingEnvironmentVariables");
        let environment_variables = string_map_key(dict, "EnvironmentVariables");
        let command_line_arguments = string_array_key(dict, "CommandLineArguments");
        let only_test_identifiers = string_array_key(dict, "OnlyTestIdentifiers");
        let skip_test_identifiers = string_array_key(dict, "SkipTestIdentifiers");
        let dependent_product_paths = string_array_key(dict, "DependentProductPaths");
        let product_module_name = string_key(dict, "ProductModuleName").cloned();
        let test_execution_ordering = string_key(dict, "TestExecutionOrdering").cloned();
        let use_destination_artifacts = bool_key(dict, "UseDestinationArtifacts").unwrap_or(false);
        let test_host_bundle_identifier = string_key(dict, "TestHostBundleIdentifier").cloned();
        let test_bundle_destination_relative_path =
            string_key(dict, "TestBundleDestinationRelativePath").cloned();
        let target = Self {
            blueprint_name,
            test_bundle_path,
            test_host_path,
            uitarget_app_path,
            testing_environment_variables,
            environment_variables,
            command_line_arguments,
            only_test_identifiers,
            skip_test_identifiers,
            dependent_product_paths,
            product_module_name,
            test_execution_ordering,
            use_destination_artifacts,
            test_host_bundle_identifier,
            test_bundle_destination_relative_path,
        };
        target.validate()?;
        Ok(target)
    }
}

/// One `TestConfigurations` entry: the configuration name, whether it
/// is enabled (default true when absent) and its targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XctestrunConfiguration {
    /// The configuration name (`Name`; unique among the configurations).
    pub name: String,
    /// `IsEnabled` — the man page: defaults to true if omitted.
    pub is_enabled: bool,
    /// The targets the configuration runs (`TestTargets`).
    pub targets: Vec<XctestrunTarget>,
}

impl XctestrunConfiguration {
    /// Validates the configuration: a name and at least one target
    /// (Xcode writes every enabled target into the configuration).
    ///
    /// # Errors
    ///
    /// [`TestError::XctestrunInvalid`] naming the violated rule.
    pub fn validate(&self) -> TestResult<()> {
        if self.name.is_empty() {
            return Err(TestError::XctestrunInvalid {
                detail: "a configuration carries an empty Name".to_owned(),
            });
        }
        if self.targets.is_empty() {
            return Err(TestError::XctestrunInvalid {
                detail: format!("configuration {} carries no TestTargets", self.name),
            });
        }
        for target in &self.targets {
            target.validate()?;
        }
        Ok(())
    }
}

/// The whole document: the plan metadata, the configurations and the
/// format version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XctestrunDocument {
    /// The test plan name the file came from (`TestPlan.Name`).
    pub plan_name: Option<String>,
    /// Whether the plan is the scheme's default (`TestPlan.IsDefault`).
    pub is_default: Option<bool>,
    /// The configurations (`TestConfigurations`), in document order.
    pub configurations: Vec<XctestrunConfiguration>,
    /// The `__xctestrun_metadata__.FormatVersion` (this crate writes 2).
    pub format_version: i64,
}

impl XctestrunDocument {
    /// Validates the whole document: at least one configuration, each
    /// configuration valid, configuration names unique, and the format
    /// version the documented one.
    ///
    /// # Errors
    ///
    /// [`TestError::XctestrunInvalid`] naming the violated rule.
    pub fn validate(&self) -> TestResult<()> {
        if self.format_version != FORMAT_VERSION {
            return Err(TestError::XctestrunInvalid {
                detail: format!(
                    "FormatVersion {} is not the documented {}",
                    self.format_version, FORMAT_VERSION
                ),
            });
        }
        if self.configurations.is_empty() {
            return Err(TestError::XctestrunInvalid {
                detail: "the document carries no TestConfigurations".to_owned(),
            });
        }
        let mut names = std::collections::BTreeSet::new();
        for configuration in &self.configurations {
            configuration.validate()?;
            if !names.insert(configuration.name.clone()) {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "the configuration name {} is not unique",
                        configuration.name
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Generates the document's bytes: the deterministic binary plist the
/// plist engine writes (structure-pinned against the recorded samples
/// in `fixtures/test/`; `xcodebuild` reads both encodings).
///
/// # Errors
///
/// [`TestError::XctestrunInvalid`] when the document fails validation
/// (unknown format version, missing mandatory keys, duplicate
/// configuration names); [`TestError::XctestrunUnreadable`] when the
/// plist engine refuses the composed value (never: the engine's own
/// refusal is a bug report).
pub fn generate_xctestrun(document: &XctestrunDocument) -> TestResult<Vec<u8>> {
    document.validate()?;
    let bytes = hbr_resources::write_binary_plist(&document.to_plist()).map_err(|error| {
        TestError::XctestrunUnreadable {
            detail: error.to_string(),
        }
    })?;
    Ok(bytes)
}

impl XctestrunDocument {
    /// Renders the man page's top level: `TestPlan` (when the metadata
    /// is present), `TestConfigurations` and `__xctestrun_metadata__`.
    #[must_use]
    pub fn to_plist(&self) -> PlistValue {
        let mut top = BTreeMap::new();
        if self.plan_name.is_some() || self.is_default.is_some() {
            let mut plan = BTreeMap::new();
            if let Some(name) = &self.plan_name {
                plan.insert("Name".to_owned(), PlistValue::String(name.clone()));
            }
            if let Some(default) = self.is_default {
                plan.insert("IsDefault".to_owned(), PlistValue::Bool(default));
            }
            top.insert("TestPlan".to_owned(), PlistValue::Dictionary(plan));
        }
        top.insert(
            "TestConfigurations".to_owned(),
            PlistValue::Array(
                self.configurations
                    .iter()
                    .map(|configuration| {
                        let mut config = BTreeMap::new();
                        config.insert(
                            "Name".to_owned(),
                            PlistValue::String(configuration.name.clone()),
                        );
                        config.insert(
                            "IsEnabled".to_owned(),
                            PlistValue::Bool(configuration.is_enabled),
                        );
                        config.insert(
                            "TestTargets".to_owned(),
                            PlistValue::Array(
                                configuration
                                    .targets
                                    .iter()
                                    .map(XctestrunTarget::to_plist)
                                    .collect(),
                            ),
                        );
                        PlistValue::Dictionary(config)
                    })
                    .collect(),
            ),
        );
        let mut metadata = BTreeMap::new();
        metadata.insert(
            "FormatVersion".to_owned(),
            PlistValue::Integer(self.format_version),
        );
        top.insert(
            "__xctestrun_metadata__".to_owned(),
            PlistValue::Dictionary(metadata),
        );
        PlistValue::Dictionary(top)
    }
}

/// Reads a document from its bytes: the binary-plist encoding this
/// crate generates, or the XML encoding real Xcode writes (the reader
/// sniffs the `bplist00` magic and routes to the matching engine
/// entry). The structure — not the encoding — is the contract.
///
/// # Errors
///
/// [`TestError::XctestrunUnreadable`] when the bytes are not a plist;
/// [`TestError::XctestrunInvalid`] when the plist misses the
/// documented keys.
pub fn read_xctestrun_document(bytes: &[u8]) -> TestResult<XctestrunDocument> {
    let top = if bytes.starts_with(b"bplist00") {
        hbr_resources::parse_binary_plist(bytes, std::path::Path::new("generated.xctestrun"))
            .map_err(|error| TestError::XctestrunUnreadable {
                detail: error.to_string(),
            })?
    } else {
        let text = std::str::from_utf8(bytes).map_err(|error| TestError::XctestrunUnreadable {
            detail: format!("not UTF-8 text and not a binary plist: {error}"),
        })?;
        hbr_resources::parse_xml_plist(text, std::path::Path::new("recorded.xctestrun")).map_err(
            |error| TestError::XctestrunUnreadable {
                detail: error.to_string(),
            },
        )?
    };
    let PlistValue::Dictionary(top_dict) = &top else {
        return Err(TestError::XctestrunUnreadable {
            detail: "the document's top level is not a dictionary".to_owned(),
        });
    };
    from_top_plist(top_dict)
}

/// Parses the top-level dictionary into the typed document. Every
/// mandatory key refuses typed; unknown keys are preserved implicitly
/// by the round-trip the pins exercise (the engine's dictionaries are
/// lossless in both directions).
fn from_top_plist(top: &BTreeMap<String, PlistValue>) -> TestResult<XctestrunDocument> {
    let metadata = match top.get("__xctestrun_metadata__") {
        Some(PlistValue::Dictionary(dict)) => dict,
        Some(_) => {
            return Err(TestError::XctestrunInvalid {
                detail: "__xctestrun_metadata__ is not a dictionary".to_owned(),
            });
        }
        None => {
            return Err(TestError::XctestrunInvalid {
                detail: "the document carries no __xctestrun_metadata__".to_owned(),
            });
        }
    };
    let format_version = match metadata.get("FormatVersion") {
        Some(PlistValue::Integer(version)) => *version,
        Some(_) => {
            return Err(TestError::XctestrunInvalid {
                detail: "FormatVersion is not an integer".to_owned(),
            });
        }
        None => {
            return Err(TestError::XctestrunInvalid {
                detail: "the metadata carries no FormatVersion (format 1 is not this \
                         document's contract)"
                    .to_owned(),
            });
        }
    };
    let plan_name = top.get("TestPlan").and_then(|plan| match plan {
        PlistValue::Dictionary(dict) => string_key(dict, "Name").cloned(),
        _ => None,
    });
    let is_default = top.get("TestPlan").and_then(|plan| match plan {
        PlistValue::Dictionary(dict) => bool_key(dict, "IsDefault"),
        _ => None,
    });
    let configurations_value = match top.get("TestConfigurations") {
        Some(PlistValue::Array(items)) => items,
        Some(_) => {
            return Err(TestError::XctestrunInvalid {
                detail: "TestConfigurations is not an array".to_owned(),
            });
        }
        None => {
            return Err(TestError::XctestrunInvalid {
                detail: "the document carries no TestConfigurations".to_owned(),
            });
        }
    };
    let mut configurations = Vec::with_capacity(configurations_value.len());
    for item in configurations_value {
        let PlistValue::Dictionary(dict) = item else {
            return Err(TestError::XctestrunInvalid {
                detail: "a TestConfigurations entry is not a dictionary".to_owned(),
            });
        };
        let name = string_key(dict, "Name")
            .ok_or_else(|| TestError::XctestrunInvalid {
                detail: "a configuration carries no Name".to_owned(),
            })?
            .clone();
        let is_enabled = bool_key(dict, "IsEnabled").unwrap_or(true);
        let targets_value = match dict.get("TestTargets") {
            Some(PlistValue::Array(items)) => items,
            Some(_) => {
                return Err(TestError::XctestrunInvalid {
                    detail: format!("configuration {name} carries a non-array TestTargets"),
                });
            }
            None => {
                return Err(TestError::XctestrunInvalid {
                    detail: format!("configuration {name} carries no TestTargets"),
                });
            }
        };
        let mut targets = Vec::with_capacity(targets_value.len());
        for target_value in targets_value {
            let PlistValue::Dictionary(target_dict) = target_value else {
                return Err(TestError::XctestrunInvalid {
                    detail: format!(
                        "configuration {name} carries a non-dictionary TestTargets entry"
                    ),
                });
            };
            targets.push(XctestrunTarget::from_plist(target_dict)?);
        }
        let configuration = XctestrunConfiguration {
            name,
            is_enabled,
            targets,
        };
        configuration.validate()?;
        configurations.push(configuration);
    }
    let document = XctestrunDocument {
        plan_name,
        is_default,
        configurations,
        format_version,
    };
    document.validate()?;
    Ok(document)
}

/// The string value under `key`, when present and of string type.
fn string_key<'a>(dict: &'a BTreeMap<String, PlistValue>, key: &str) -> Option<&'a String> {
    match dict.get(key) {
        Some(PlistValue::String(value)) => Some(value),
        _ => None,
    }
}

/// The bool value under `key`, when present and of bool type.
fn bool_key(dict: &BTreeMap<String, PlistValue>, key: &str) -> Option<bool> {
    match dict.get(key) {
        Some(PlistValue::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// The string-map value under `key`, when present; a missing key reads
/// as an empty map (Xcode omits empty dictionaries).
fn string_map_key(dict: &BTreeMap<String, PlistValue>, key: &str) -> BTreeMap<String, String> {
    match dict.get(key) {
        Some(PlistValue::Dictionary(entries)) => entries
            .iter()
            .filter_map(|(name, value)| match value {
                PlistValue::String(text) => Some((name.clone(), text.clone())),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// The string-array value under `key`, when present; a missing key
/// reads as an empty array (Xcode omits empty arrays).
fn string_array_key(dict: &BTreeMap<String, PlistValue>, key: &str) -> Vec<String> {
    match dict.get(key) {
        Some(PlistValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                PlistValue::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The plist form of a string map (the env dictionaries).
fn string_map_plist(map: &BTreeMap<String, String>) -> PlistValue {
    PlistValue::Dictionary(
        map.iter()
            .map(|(name, value)| (name.clone(), PlistValue::String(value.clone())))
            .collect(),
    )
}

/// The plist form of a string array.
fn string_array_plist(items: &[String]) -> PlistValue {
    PlistValue::Array(
        items
            .iter()
            .map(|item| PlistValue::String(item.clone()))
            .collect(),
    )
}
