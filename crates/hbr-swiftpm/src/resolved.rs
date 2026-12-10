//! `Package.resolved` pin parsing (HM-22 A4: "Package.resolved v1, v2 and
//! v3 parse to one model") and the origin-hash check (HM-22 scope:
//! "originHash mismatch warns"). The schema shapes mirror `SwiftPM`'s
//! `Sources/PackageGraph/ResolvedPackagesStore.swift` (v1 `object.pins`,
//! v2 `pins` + `kind`, v3 adds the optional `originHash`); the hash recipe
//! mirrors `Workspace+Dependencies.swift::computeResolvedFileOriginHash`
//! (SHA-256 over the root manifest texts, then the root dependency
//! location strings). Real-world writers disagree about the pin `state`
//! shape, so both the canonical object and the array-of-one form parse;
//! everything else fails closed with `HBR-0503`.

use sha2::{Digest, Sha256};

use serde::Deserialize;

use crate::error::{SwiftpmError, SwiftpmResult};

/// The `Package.resolved` schema generation (`ResolvedPackagesStore.swift`:
/// `V1.version == 1`, `V2.version == 2`, `V3.version == 3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedVersion {
    /// The legacy `object.pins` schema (`swift-tools-version` < 5.6).
    V1,
    /// The `pins` schema with a per-pin `kind` (5.6+).
    V2,
    /// The v2 schema plus the optional top-level `originHash` (6.0+).
    V3,
}

/// How a pin's package is backed (`ResolvedPackagesStore.swift` `V2.Kind`).
/// The v1 schema predates the field; its pins are remote source control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinKind {
    /// A remote git repository (`remoteSourceControl`).
    RemoteSourceControl,
    /// A local git repository (`localSourceControl`).
    LocalSourceControl,
    /// A registry package (`registry` — fenced until HM-51).
    Registry,
}

impl PinKind {
    /// The schema token for this kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            PinKind::RemoteSourceControl => "remoteSourceControl",
            PinKind::LocalSourceControl => "localSourceControl",
            PinKind::Registry => "registry",
        }
    }
}

/// One pin of a `Package.resolved` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// The lowercase package identity (`swift-argument-parser`).
    pub identity: String,
    /// The repository location (remote pins) or path (path pins).
    pub location: String,
    /// How the package is backed.
    pub kind: PinKind,
    /// The pinned revision, when the pin carries one.
    pub revision: Option<String>,
    /// The pinned version, when the pin carries one.
    pub version: Option<String>,
    /// The pinned branch, when the pin tracks one.
    pub branch: Option<String>,
}

/// The parsed `Package.resolved` file: one model across the three schema
/// generations (HM-22 A4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageResolved {
    /// The schema generation the file declared.
    pub version: Option<ResolvedVersion>,
    /// The v3 origin hash, when the file carries one (v1/v2 have none).
    pub origin_hash: Option<String>,
    /// The pins, in file order.
    pub pins: Vec<Pin>,
}

/// Serde views of the resolved-file schemas (dispatch is by shape: the
/// `object.pins` shape is v1, the `pins` shape is v2/v3; the version
/// marker is validated from the raw document before dispatch).
#[derive(Deserialize)]
#[serde(untagged)]
enum ResolvedJson {
    V2 {
        pins: Vec<PinJson>,
    },
    V1 {
        #[serde(rename = "object")]
        object: ObjectJson,
    },
}

#[derive(Deserialize)]
struct ObjectJson {
    pins: Vec<PinJson>,
}

#[derive(Deserialize)]
struct PinJson {
    identity: Option<String>,
    #[serde(alias = "package")]
    package: Option<String>,
    kind: Option<String>,
    #[serde(default, alias = "repositoryURL")]
    location: Option<String>,
    state: Option<StateView>,
}

/// The pin `state` appears as the canonical object (`ResolvedPackagesStore`
/// Codable shape) and — from some real-world writers — as an array holding
/// exactly one state object. Both parse; anything else fails closed.
#[derive(Deserialize)]
#[serde(untagged)]
enum StateView {
    Object(StateJson),
    Array(Vec<StateJson>),
}

#[derive(Deserialize)]
struct StateJson {
    revision: Option<String>,
    version: Option<String>,
    branch: Option<String>,
}

impl StateJson {
    fn into_state(self) -> (Option<String>, Option<String>, Option<String>) {
        (self.revision, self.version, self.branch)
    }
}

/// Maps the schema `kind` token onto [`PinKind`], defaulting to remote
/// source control for the v1 schema (which predates the field).
fn pin_kind(token: Option<&str>, schema_version: u64) -> SwiftpmResult<PinKind> {
    match (schema_version, token) {
        (1, None) | (_, Some("remoteSourceControl")) => Ok(PinKind::RemoteSourceControl),
        (_, Some("localSourceControl")) => Ok(PinKind::LocalSourceControl),
        (_, Some("registry")) => Ok(PinKind::Registry),
        (1, Some(other)) => Err(SwiftpmError::ResolvedInvalid {
            detail: format!("the v1 schema carries no kind field, found {other:?}"),
        }),
        (_, Some(other)) => Err(SwiftpmError::ResolvedInvalid {
            detail: format!("unknown pin kind {other:?}"),
        }),
        (_, None) => Err(SwiftpmError::ResolvedInvalid {
            detail: "the v2/v3 schema requires a kind per pin".to_owned(),
        }),
    }
}

impl PackageResolved {
    /// Parses a `Package.resolved` file (v1 `object.pins`, v2 `pins`,
    /// v3 `pins` + `originHash`) into the one model (HM-22 A4).
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolvedInvalid`] (`HBR-0503`) when the JSON does
    /// not parse, matches no schema, or carries an unknown version/kind.
    pub fn from_json(text: &str) -> SwiftpmResult<Self> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|error| SwiftpmError::ResolvedInvalid {
                detail: format!("JSON parse failed: {error}"),
            })?;
        let schema_version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| SwiftpmError::ResolvedInvalid {
                detail: "the schema version marker must be 1, 2 or 3".to_owned(),
            })?;
        let origin_hash = match schema_version {
            1 | 2 => None,
            3 => value
                .get("originHash")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            other => {
                return Err(SwiftpmError::ResolvedInvalid {
                    detail: format!("unknown 'Package.resolved' version {other}"),
                });
            }
        };
        let resolved: ResolvedJson =
            serde_json::from_value(value).map_err(|error| SwiftpmError::ResolvedInvalid {
                detail: format!("neither the v1 nor the v2/v3 schema matches: {error}"),
            })?;
        // Dispatch by shape: `object.pins` is the v1 shape; `pins` covers
        // v2 and v3 (v3 = v2 + the optional originHash). A marker/shape
        // mismatch fails closed.
        let pins = match resolved {
            ResolvedJson::V2 { pins } => {
                if schema_version == 1 {
                    return Err(SwiftpmError::ResolvedInvalid {
                        detail: "version 1 declares the object.pins shape, found the pins shape"
                            .to_owned(),
                    });
                }
                pins.into_iter()
                    .map(|json| Pin::from_json(json, schema_version))
                    .collect::<SwiftpmResult<Vec<Pin>>>()?
            }
            ResolvedJson::V1 { object } => {
                if schema_version != 1 {
                    return Err(SwiftpmError::ResolvedInvalid {
                        detail: format!(
                            "version {schema_version} declares the pins shape, found \
                             object.pins"
                        ),
                    });
                }
                object
                    .pins
                    .into_iter()
                    .map(|json| Pin::from_json(json, schema_version))
                    .collect::<SwiftpmResult<Vec<Pin>>>()?
            }
        };
        // SwiftPM rejects duplicate identities on load
        // (`ResolvedPackagesStorage.load`); the model mirrors that.
        let mut seen = std::collections::BTreeSet::new();
        for pin in &pins {
            if !seen.insert(pin.identity.clone()) {
                return Err(SwiftpmError::ResolvedInvalid {
                    detail: format!("duplicated entry for package {:?}", pin.identity),
                });
            }
        }
        Ok(PackageResolved {
            version: Some(match schema_version {
                1 => ResolvedVersion::V1,
                2 => ResolvedVersion::V2,
                _ => ResolvedVersion::V3,
            }),
            origin_hash,
            pins,
        })
    }

    /// Looks a pin up by identity or by location URL.
    #[must_use]
    pub fn pin_for(&self, identity_or_location: &str) -> Option<&Pin> {
        self.pins.iter().find(|pin| {
            pin.identity == identity_or_location || pin.location == identity_or_location
        })
    }

    /// Recomputes the origin hash from the root manifest texts and the
    /// root dependency location strings and compares it with the stored
    /// v3 `originHash` (HM-22 scope: "originHash mismatch warns").
    ///
    /// Returns the warning diagnostic when the stored hash exists and
    /// differs; `None` when the file carries no hash (v1/v2, or a v3 file
    /// without the marker) or when the hashes match. The recipe mirrors
    /// `SwiftPM`'s `Workspace+Dependencies.swift`
    /// `computeResolvedFileOriginHash` function.
    #[must_use]
    pub fn check_origin_hash(
        &self,
        manifests: &[&str],
        dependency_locations: &[&str],
    ) -> Option<hbr_diag::Diagnostic> {
        let stored = self.origin_hash.as_deref()?;
        let computed = origin_hash(manifests, dependency_locations);
        if stored == computed {
            return None;
        }
        let error = SwiftpmError::OriginHashMismatch {
            detail: format!("stored {stored}, recomputed {computed}"),
        };
        Some(error.diagnostic())
    }
}

/// Computes the `SwiftPM` origin hash (HM-22 scope: "originHash mismatch
/// warns"): SHA-256 over the concatenated root manifest texts followed by
/// the concatenated root dependency location strings — the exact recipe of
/// the `SwiftPM` function `computeResolvedFileOriginHash` in
/// `Sources/Workspace/Workspace+Dependencies.swift` (`content.sha256Checksum`).
#[must_use]
pub fn origin_hash(manifests: &[&str], dependency_locations: &[&str]) -> String {
    let mut content = String::new();
    for manifest in manifests {
        content.push_str(manifest);
    }
    for location in dependency_locations {
        content.push_str(location);
    }
    let digest = Sha256::digest(content.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02x}"));
    }
    hex
}

impl Pin {
    fn from_json(json: PinJson, schema_version: u64) -> SwiftpmResult<Pin> {
        let kind = pin_kind(json.kind.as_deref(), schema_version)?;
        let state = match json.state {
            Some(StateView::Object(state)) => state.into_state(),
            Some(StateView::Array(entries)) => match entries.into_iter().next() {
                Some(state) => state.into_state(),
                None => {
                    return Err(SwiftpmError::ResolvedInvalid {
                        detail: "the pin state array is empty".to_owned(),
                    });
                }
            },
            None => (None, None, None),
        };
        let (revision, version, branch) = state;
        // The legacy v1 schema writes the package name; SwiftPM derives the
        // identity by lowercasing it (`PackageIdentity` of the legacy name).
        let identity = match (json.identity, json.package, schema_version) {
            (Some(identity), _, _) => identity,
            (None, Some(package), 1) => package.to_lowercase(),
            (None, Some(package), _) => package,
            (None, None, _) => String::new(),
        };
        Ok(Pin {
            identity,
            location: json.location.unwrap_or_default(),
            kind,
            revision,
            version,
            branch,
        })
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

/// Serializes one JSON string body with the escaping `JSONEncoder`
/// applies (quotes, backslashes and the C0 controls; non-ASCII
/// characters stay literal).
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = std::fmt::Write::write_fmt(&mut out, format_args!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl PackageResolved {
    /// Writes the v3 `Package.resolved` bytes (HM-51 A3): the
    /// `JSONEncoder` `.prettyPrinted + .sortedKeys` shape `SwiftPM`
    /// saves — two-space indent, `" : "` separators, keys sorted at
    /// every level (`identity`, `kind`, `location`, `state`; state keys
    /// sorted `branch`, `revision`, `version`), pins sorted by identity
    /// (`SwiftPM`'s save sorts the resolved list). The model round-trips:
    /// [`PackageResolved::from_json`] of these bytes is the identical
    /// model.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolvedInvalid`] (`HBR-0503`) when a pin carries
    /// no state at all — a pin with neither revision, version nor branch
    /// pins nothing and is refused instead of written hollow.
    pub fn to_json_v3(&self) -> SwiftpmResult<String> {
        let mut pins = self.pins.clone();
        pins.sort_by(|a, b| a.identity.cmp(&b.identity));
        let mut rendered = String::new();
        rendered.push_str("{\n");
        if let Some(hash) = &self.origin_hash {
            rendered.push_str("  \"originHash\" : ");
            rendered.push_str(&json_string(hash));
            rendered.push_str(",\n");
        }
        rendered.push_str("  \"pins\" : [");
        for pin in &pins {
            if pin.revision.is_none() && pin.version.is_none() && pin.branch.is_none() {
                return Err(SwiftpmError::ResolvedInvalid {
                    detail: format!(
                        "the pin for {} carries no revision, version or branch",
                        pin.identity
                    ),
                });
            }
            rendered.push_str("\n    {\n");
            rendered.push_str("      \"identity\" : ");
            rendered.push_str(&json_string(&pin.identity));
            rendered.push_str(",\n      \"kind\" : ");
            rendered.push_str(&json_string(pin.kind.as_str()));
            rendered.push_str(",\n      \"location\" : ");
            rendered.push_str(&json_string(&pin.location));
            rendered.push_str(",\n      \"state\" : {");
            let mut state = String::new();
            if let Some(branch) = &pin.branch {
                state.push_str("\n        \"branch\" : ");
                state.push_str(&json_string(branch));
            }
            if let Some(revision) = &pin.revision {
                if !state.is_empty() {
                    state.push(',');
                }
                state.push_str("\n        \"revision\" : ");
                state.push_str(&json_string(revision));
            }
            if let Some(version) = &pin.version {
                if !state.is_empty() {
                    state.push(',');
                }
                state.push_str("\n        \"version\" : ");
                state.push_str(&json_string(version));
            }
            if !state.is_empty() {
                rendered.push_str(&state);
                rendered.push_str("\n      ");
            }
            rendered.push_str("}\n    },");
        }
        if pins.is_empty() {
            rendered.push(' ');
        } else {
            rendered.pop();
        }
        rendered.push_str("\n  ],\n  \"version\" : 3\n}");
        Ok(rendered)
    }

    /// Bridges a resolution plan into the v3 resolved model (HM-51
    /// scope: "Package.resolved v3 writer"): one pin per selection —
    /// version pins carry version + revision, branch pins branch +
    /// revision, revision pins revision only — and the v3 origin hash
    /// computed over the root manifest texts and root dependency
    /// locations (the same recipe
    /// [`PackageResolved::check_origin_hash`] verifies). Path
    /// dependencies never become pins.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolvedInvalid`] (`HBR-0503`) when a version or
    /// branch selection carries no revision (the driving lane always
    /// records one from the tag listing; the pure T1 lane does not).
    pub fn from_resolution(
        plan: &crate::resolve::ResolutionPlan,
        manifests: &[&str],
        dependency_locations: &[&str],
    ) -> SwiftpmResult<Self> {
        let mut pins = Vec::new();
        for selection in plan.selections.values() {
            let (version, branch) = match (&selection.version, &selection.branch) {
                (Some(version), _) => (Some(version.to_string()), None),
                (None, Some(branch)) => (None, Some(branch.clone())),
                (None, None) => (None, None),
            };
            if selection.revision.is_empty() && version.is_none() {
                return Err(SwiftpmError::ResolvedInvalid {
                    detail: format!(
                        "the selection for {} carries no revision to pin",
                        selection.identity
                    ),
                });
            }
            pins.push(Pin {
                identity: selection.identity.clone(),
                location: selection.location.clone(),
                kind: PinKind::RemoteSourceControl,
                revision: Some(selection.revision.clone()).filter(|r| !r.is_empty()),
                version,
                branch,
            });
        }
        Ok(PackageResolved {
            version: Some(ResolvedVersion::V3),
            origin_hash: Some(origin_hash(manifests, dependency_locations)),
            pins,
        })
    }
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

    #[test]
    fn the_origin_hash_is_the_sha256_of_the_concatenation() {
        // The recipe: manifest texts, then dependency locations. The
        // expected digest is built independently over the preimage
        // "ABu1u2".
        let hash = origin_hash(&["A", "B"], &["u1", "u2"]);
        let mut preimage = String::new();
        preimage.push('A');
        preimage.push('B');
        preimage.push_str("u1");
        preimage.push_str("u2");
        let digest = Sha256::digest(preimage.as_bytes());
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02x}"));
        }
        assert_eq!(hash, hex);
    }
}
