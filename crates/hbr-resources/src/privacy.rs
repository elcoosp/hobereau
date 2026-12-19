//! The `.xcprivacy` privacy-manifest validator (HM-72 scope: ".xcprivacy
//! validation").
//!
//! The manifest is an XML plist with exactly four top-level keys
//! (`NSPrivacyTracking`, `NSPrivacyTrackingDomains`,
//! `NSPrivacyCollectedDataTypes`, `NSPrivacyAccessedAPITypes`); an
//! accessed-API entry names one of the required-reason API categories
//! and carries at least one reason code, and every reason code must be
//! in the category's accepted set — an unknown code refuses (HBR-1311),
//! never silently accepts. The accepted sets below are Apple's
//! required-reason table (developer.apple.com, "Describing use of
//! required reason API"), pinned as data in one place.
//!
//! Engine identity: [`PRIVACY_ENGINE_VERSION`] rides the resource action
//! key, so a validation-rule change revalidates.

use std::path::Path;

use crate::error::{ResourceError, ResourceResult};
use crate::plist::parse_xml_plist;
use crate::value::PlistValue;

/// The privacy engine's version: rides the action state key.
pub const PRIVACY_ENGINE_VERSION: &str = "1";

/// The required-reason API categories and their accepted reason codes
/// (Apple's required-reason table; an unknown code refuses, HBR-1311).
pub const REQUIRED_REASON_SETS: [(&str, &[&str]); 5] = [
    (
        "NSPrivacyAccessedAPICategoryFileTimestamp",
        &["C617.1", "D7DA.1", "3B52.1"],
    ),
    (
        "NSPrivacyAccessedAPICategorySystemBootTime",
        &["35F9.1", "3B52.1"],
    ),
    (
        "NSPrivacyAccessedAPICategoryDiskSpace",
        &["85F4.1", "E174.1", "7D9E.1", "B728.1"],
    ),
    (
        "NSPrivacyAccessedAPICategoryActiveKeyboards",
        &["3EC4.1", "54BD.1"],
    ),
    (
        "NSPrivacyAccessedAPICategoryUserDefaults",
        &["CA92.1", "1C8F.1", "C56D.1", "AC6B.1"],
    ),
];

/// One declared accessed-API type: the category and its declared reasons
/// (each verified against the category's accepted set).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessedApiType {
    /// The accessed-API category constant.
    pub category: String,
    /// The declared reason codes, in declared order.
    pub reasons: Vec<String>,
}

/// One declared collected data type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedDataType {
    /// The collected-data type constant.
    pub data_type: String,
    /// Whether the data is linked to the user's identity.
    pub linked: bool,
    /// Whether the data is used for tracking.
    pub tracking: bool,
    /// The declared purposes.
    pub purposes: Vec<String>,
}

/// The validated privacy manifest.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PrivacyReport {
    /// `NSPrivacyTracking`.
    pub tracking: bool,
    /// `NSPrivacyTrackingDomains`, in declared order.
    pub tracking_domains: Vec<String>,
    /// `NSPrivacyCollectedDataTypes`, in declared order.
    pub collected_data_types: Vec<CollectedDataType>,
    /// `NSPrivacyAccessedAPITypes`, in declared order.
    pub accessed_api_types: Vec<AccessedApiType>,
}

/// Validates an `.xcprivacy` manifest (structure + reason sets) and
/// returns the typed report.
///
/// # Errors
///
/// [`ResourceError::PlistInvalid`] when the XML fails the subset reader;
/// [`ResourceError::PrivacyInvalid`] on any structural refusal;
/// [`ResourceError::PrivacyReasonUnknown`] on a reason code outside the
/// category's accepted set.
pub fn validate_xcprivacy(source: &str, path: &Path) -> ResourceResult<PrivacyReport> {
    let value = parse_xml_plist(source, path)?;
    let path_text = path.display().to_string();
    let PlistValue::Dictionary(top) = value else {
        return Err(privacy_invalid(
            &path_text,
            "the top level is not a dictionary",
        ));
    };
    let mut report = PrivacyReport::default();
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for (key, value) in &top {
        match key.as_str() {
            "NSPrivacyTracking" => {
                seen.insert("NSPrivacyTracking");
                let PlistValue::Bool(tracking) = value else {
                    return Err(privacy_invalid(
                        &path_text,
                        "NSPrivacyTracking is not a boolean",
                    ));
                };
                report.tracking = *tracking;
            }
            "NSPrivacyTrackingDomains" => {
                seen.insert("NSPrivacyTrackingDomains");
                report.tracking_domains = strings_of(value).ok_or_else(|| {
                    privacy_invalid(
                        &path_text,
                        "NSPrivacyTrackingDomains is not an array of strings",
                    )
                })?;
            }
            "NSPrivacyCollectedDataTypes" => {
                seen.insert("NSPrivacyCollectedDataTypes");
                report.collected_data_types = collected_data_types(value, &path_text)?;
            }
            "NSPrivacyAccessedAPITypes" => {
                seen.insert("NSPrivacyAccessedAPITypes");
                report.accessed_api_types = accessed_api_types(value, &path_text)?;
            }
            other => {
                return Err(privacy_invalid(
                    &path_text,
                    &format!("the top-level key {other:?} is not a privacy-manifest key"),
                ));
            }
        }
    }
    for required in [
        "NSPrivacyTracking",
        "NSPrivacyTrackingDomains",
        "NSPrivacyCollectedDataTypes",
        "NSPrivacyAccessedAPITypes",
    ] {
        if !seen.contains(required) {
            return Err(privacy_invalid(
                &path_text,
                &format!("the required key {required} is missing"),
            ));
        }
    }
    Ok(report)
}

/// The structural refusal.
fn privacy_invalid(path: &str, detail: &str) -> ResourceError {
    ResourceError::PrivacyInvalid {
        path: path.to_owned(),
        detail: detail.to_owned(),
    }
}

/// The strings of an array value, or `None` on any other shape.
fn strings_of(value: &PlistValue) -> Option<Vec<String>> {
    let PlistValue::Array(items) = value else {
        return None;
    };
    let mut strings = Vec::with_capacity(items.len());
    for item in items {
        let PlistValue::String(text) = item else {
            return None;
        };
        strings.push(text.clone());
    }
    Some(strings)
}

/// Validates the `NSPrivacyCollectedDataTypes` array.
fn collected_data_types(value: &PlistValue, path: &str) -> ResourceResult<Vec<CollectedDataType>> {
    let PlistValue::Array(items) = value else {
        return Err(privacy_invalid(
            path,
            "NSPrivacyCollectedDataTypes is not an array",
        ));
    };
    let mut types = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let PlistValue::Dictionary(dict) = item else {
            return Err(privacy_invalid(
                path,
                &format!("NSPrivacyCollectedDataTypes[{index}] is not a dictionary"),
            ));
        };
        let data_type = match dict.get("NSPrivacyCollectedDataType") {
            Some(PlistValue::String(text)) if !text.is_empty() => text.clone(),
            _ => {
                return Err(privacy_invalid(
                    path,
                    &format!(
                        "NSPrivacyCollectedDataTypes[{index}] carries no \
                              NSPrivacyCollectedDataType string"
                    ),
                ));
            }
        };
        let linked = match dict.get("NSPrivacyCollectedDataTypeLinked") {
            Some(PlistValue::Bool(value)) => *value,
            None => false,
            _ => {
                return Err(privacy_invalid(
                    path,
                    &format!(
                        "NSPrivacyCollectedDataTypes[{index}] \
                              NSPrivacyCollectedDataTypeLinked is not a boolean"
                    ),
                ));
            }
        };
        let tracking = match dict.get("NSPrivacyCollectedDataTypeTracking") {
            Some(PlistValue::Bool(value)) => *value,
            None => false,
            _ => {
                return Err(privacy_invalid(
                    path,
                    &format!(
                        "NSPrivacyCollectedDataTypes[{index}] \
                              NSPrivacyCollectedDataTypeTracking is not a boolean"
                    ),
                ));
            }
        };
        let purposes = strings_of(dict.get("NSPrivacyCollectedDataTypePurposes").ok_or_else(
            || {
                privacy_invalid(
                    path,
                    &format!(
                        "NSPrivacyCollectedDataTypes[{index}] carries no \
                                  NSPrivacyCollectedDataTypePurposes"
                    ),
                )
            },
        )?)
        .filter(|purposes| !purposes.is_empty())
        .ok_or_else(|| {
            privacy_invalid(
                path,
                &format!(
                    "NSPrivacyCollectedDataTypes[{index}] \
                          NSPrivacyCollectedDataTypePurposes is not a non-empty string array"
                ),
            )
        })?;
        types.push(CollectedDataType {
            data_type,
            linked,
            tracking,
            purposes,
        });
    }
    Ok(types)
}

/// Validates the `NSPrivacyAccessedAPITypes` array (categories known,
/// reason codes in the accepted set).
fn accessed_api_types(value: &PlistValue, path: &str) -> ResourceResult<Vec<AccessedApiType>> {
    let PlistValue::Array(items) = value else {
        return Err(privacy_invalid(
            path,
            "NSPrivacyAccessedAPITypes is not an array",
        ));
    };
    let mut types = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let PlistValue::Dictionary(dict) = item else {
            return Err(privacy_invalid(
                path,
                &format!("NSPrivacyAccessedAPITypes[{index}] is not a dictionary"),
            ));
        };
        let category = match dict.get("NSPrivacyAccessedAPIType") {
            Some(PlistValue::String(text)) => text.clone(),
            _ => {
                return Err(privacy_invalid(
                    path,
                    &format!(
                        "NSPrivacyAccessedAPITypes[{index}] carries no \
                              NSPrivacyAccessedAPIType string"
                    ),
                ));
            }
        };
        if !REQUIRED_REASON_SETS
            .iter()
            .any(|(known, _)| known == &category)
        {
            return Err(privacy_invalid(
                path,
                &format!(
                    "NSPrivacyAccessedAPITypes[{index}] names the unknown category \
                     {category:?}"
                ),
            ));
        }
        let reasons = strings_of(dict.get("NSPrivacyAccessedAPITypeReasons").ok_or_else(|| {
            privacy_invalid(
                path,
                &format!(
                    "NSPrivacyAccessedAPITypes[{index}] carries no \
                              NSPrivacyAccessedAPITypeReasons"
                ),
            )
        })?)
        .filter(|reasons| !reasons.is_empty())
        .ok_or_else(|| {
            privacy_invalid(
                path,
                &format!(
                    "NSPrivacyAccessedAPITypes[{index}] \
                          NSPrivacyAccessedAPITypeReasons is not a non-empty string array"
                ),
            )
        })?;
        for reason in &reasons {
            let accepted = REQUIRED_REASON_SETS
                .iter()
                .find(|(known, _)| known == &category)
                .is_some_and(|(_, set)| set.contains(&reason.as_str()));
            if !accepted {
                return Err(ResourceError::PrivacyReasonUnknown {
                    category: category.clone(),
                    reason: reason.clone(),
                });
            }
        }
        types.push(AccessedApiType { category, reasons });
    }
    Ok(types)
}
