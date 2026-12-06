//! `Package.resolved` pin parsing (docs/ARCHITECTURE.md §12, HM-08 A2):
//! the v2 `pins` schema and the legacy v1 `object.pins` schema, with the
//! URL → identity rule `SwiftPM` uses.

use serde::Deserialize;

use crate::error::{SwiftpmError, SwiftpmResult};

/// One pin of a `Package.resolved` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// The lowercase package identity (`swift-argument-parser`).
    pub identity: String,
    /// The repository location (remote pins) or path (path pins).
    pub location: String,
    /// The pinned revision, when the pin carries one.
    pub revision: Option<String>,
    /// The pinned version, when the pin carries one.
    pub version: Option<String>,
}

/// The parsed `Package.resolved` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageResolved {
    /// The pins, in file order.
    pub pins: Vec<Pin>,
}

/// Serde views of the two resolved-file schemas.
#[derive(Deserialize)]
#[serde(untagged)]
enum ResolvedJson {
    V2 {
        pins: Vec<PinJson>,
        version: serde_json::Value,
    },
    V1 {
        #[serde(rename = "object")]
        object: ObjectJson,
        version: serde_json::Value,
    },
}

#[derive(Deserialize)]
struct ObjectJson {
    pins: Vec<PinJson>,
}

/// Checks the schema version marker (`2` for the v2 pins schema, `1` for
/// the legacy `object.pins` schema).
fn expect_resolved_version(version: &serde_json::Value, expected: u64) -> SwiftpmResult<()> {
    let found = version
        .as_u64()
        .ok_or_else(|| SwiftpmError::ResolvedInvalid {
            detail: format!("the schema version marker must be the number {expected}"),
        })?;
    if found == expected {
        Ok(())
    } else {
        Err(SwiftpmError::ResolvedInvalid {
            detail: format!("expected schema version {expected}, found {found}"),
        })
    }
}

#[derive(Deserialize)]
struct PinJson {
    identity: Option<String>,
    #[serde(alias = "package")]
    package: Option<String>,
    #[serde(default, alias = "repositoryURL")]
    location: Option<String>,
    state: Option<StateJson>,
}

#[derive(Deserialize)]
struct StateJson {
    revision: Option<String>,
    version: Option<String>,
}

impl PackageResolved {
    /// Parses a `Package.resolved` file (v2 `pins` or v1 `object.pins`).
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolvedInvalid`] (`HBR-0503`) when the JSON does
    /// not parse or matches neither schema.
    pub fn from_json(text: &str) -> SwiftpmResult<Self> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|error| SwiftpmError::ResolvedInvalid {
                detail: format!("JSON parse failed: {error}"),
            })?;
        let resolved: ResolvedJson = serde_json::from_value(value.clone()).map_err(|error| {
            SwiftpmError::ResolvedInvalid {
                detail: format!("neither the v1 nor the v2 schema matches: {error}"),
            }
        })?;
        let pins = match resolved {
            ResolvedJson::V2 { pins, version } => {
                expect_resolved_version(&version, 2)?;
                pins.into_iter().map(Pin::from_json).collect()
            }
            ResolvedJson::V1 { object, version } => {
                expect_resolved_version(&version, 1)?;
                object.pins.into_iter().map(Pin::from_json).collect()
            }
        };
        Ok(PackageResolved { pins })
    }

    /// Looks a pin up by identity or by location URL.
    #[must_use]
    pub fn pin_for(&self, identity_or_location: &str) -> Option<&Pin> {
        self.pins.iter().find(|pin| {
            pin.identity == identity_or_location || pin.location == identity_or_location
        })
    }
}

impl Pin {
    fn from_json(json: PinJson) -> Pin {
        let state = json.state.unwrap_or(StateJson {
            revision: None,
            version: None,
        });
        Pin {
            identity: json.identity.or(json.package).unwrap_or_default(),
            location: json.location.unwrap_or_default(),
            revision: state.revision,
            version: state.version,
        }
    }
}

/// Derives the `SwiftPM` package identity from a repository URL: the last
/// path segment, lowercased, with a trailing `.git` stripped
/// (`https://github.com/apple/swift-log.git` → `swift-log`).
#[must_use]
pub fn identity_for_url(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit('/').next().unwrap_or(url);
    let lowered = last.to_lowercase();
    lowered
        .strip_suffix(".git")
        .map_or(lowered.clone(), ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_strips_git_suffix_and_lowercases() {
        assert_eq!(
            identity_for_url("https://GitHub.com/Apple/SwiftLog.GIT"),
            "swiftlog"
        );
        assert_eq!(
            identity_for_url("https://github.com/apple/swift-log"),
            "swift-log"
        );
    }
}
