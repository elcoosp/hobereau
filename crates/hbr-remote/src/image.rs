//! The reference worker image's declared-fingerprint contract (HM-129
//! slice d, A4): the checked-in manifest the golden VM image recipe
//! (`tools/worker-image/`) must reproduce, and the equality engine that
//! compares a real worker probe against it.
//!
//! The contract speaks the farm's own vocabulary: the manifest's
//! property names are the REAL wire constants
//! ([`PROPERTY_TOOLCHAIN_FINGERPRINT`] / [`PROPERTY_SDK_FINGERPRINT`],
//! HM-99 A2) — the same names a worker agent advertises — so the
//! declared side and the probed side are one contract by construction,
//! never two vocabularies a comparison has to translate.
//!
//! Honesty: the checked-in manifest ships UNRECORDED (empty digest
//! values) — the digests are recorded by the T4 lane
//! (`.github/workflows/worker-image.yml`), whose `packer build` runs the
//! recipe, whose in-guest enrollment probe posts the record, and whose
//! ignored pin enforces the equality. [`recipe_verdict`] refuses a
//! vacuous pass over an unrecorded declaration: the lane runs, or A4
//! stays open — never a simulated fingerprint standing in for the
//! image's.

use serde::Deserialize;

use crate::error::{RemoteError, RemoteResult};
use crate::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use crate::worker::WorkerAgent;

/// The manifest schema stamp; anything else refuses.
pub const DECLARED_FINGERPRINT_SCHEMA: &str = "worker-image-declared-v1";

/// The declared fingerprint manifest: the image identity the reference
/// recipe pins (the base image and the toolchain its properties are
/// computed from) plus the declared platform properties, sorted by
/// name — the exact advertisement shape [`WorkerAgent::advertises`]
/// emits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredFingerprint {
    image: String,
    base_image: String,
    toolchain: String,
    properties: Vec<(String, String)>,
}

/// The A4 verdict: the image's probe fingerprint compared to the
/// declared one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageVerdict {
    /// The probe's advertisement equals the declared properties — the
    /// image is the manifest's image.
    Equal,
    /// The manifest ships unrecorded (empty digest values): no equality
    /// claim is available until the T4 lane records the digests. Never
    /// a pass.
    Unrecorded {
        /// Which declared properties carry no recorded digest.
        detail: String,
    },
    /// The probe disagrees with the declaration (`HBR-1921`): the image
    /// is not the manifest's image.
    Mismatch {
        /// The declared and advertised digests that disagreed.
        detail: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestDoc {
    schema: String,
    image: String,
    base_image: String,
    toolchain: String,
    properties: Vec<PropertyDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PropertyDoc {
    name: String,
    value: String,
}

/// A BLAKE3 hex digest is 64 lowercase hex characters — the probe's
/// `to_hex` rendering. Empty means "not recorded yet".
fn is_recorded_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl DeclaredFingerprint {
    /// Parses the fail-closed manifest: the exact schema stamp, the
    /// real wire property names only, the toolchain fingerprint
    /// required, the properties strictly sorted (the REAPI canonical
    /// order — no duplicates), and every recorded value a 64-hex
    /// BLAKE3 digest.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WorkerImageInvalid`] (`HBR-1920`) naming the
    /// broken rule when the manifest is not the identity contract it
    /// claims to be.
    pub fn parse(body: &str) -> RemoteResult<Self> {
        let doc: ManifestDoc =
            serde_json::from_str(body).map_err(|error| RemoteError::WorkerImageInvalid {
                detail: format!("the JSON does not match {DECLARED_FINGERPRINT_SCHEMA}: {error}"),
            })?;
        if doc.schema != DECLARED_FINGERPRINT_SCHEMA {
            return Err(RemoteError::WorkerImageInvalid {
                detail: format!(
                    "the schema stamp is {:?}, expected {DECLARED_FINGERPRINT_SCHEMA:?}",
                    doc.schema
                ),
            });
        }
        for (field, value) in [
            ("image", doc.image.as_str()),
            ("base_image", doc.base_image.as_str()),
            ("toolchain", doc.toolchain.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(RemoteError::WorkerImageInvalid {
                    detail: format!("the {field} stamp is empty"),
                });
            }
        }
        if doc.properties.is_empty() {
            return Err(RemoteError::WorkerImageInvalid {
                detail: "the manifest declares no properties".to_owned(),
            });
        }
        let mut properties: Vec<(String, String)> = Vec::with_capacity(doc.properties.len());
        let mut saw_toolchain = false;
        for property in &doc.properties {
            if property.name != PROPERTY_TOOLCHAIN_FINGERPRINT
                && property.name != PROPERTY_SDK_FINGERPRINT
            {
                return Err(RemoteError::WorkerImageInvalid {
                    detail: format!(
                        "the property name {:?} is not one of the advertisement wire constants \
                         ({PROPERTY_TOOLCHAIN_FINGERPRINT}, {PROPERTY_SDK_FINGERPRINT})",
                        property.name
                    ),
                });
            }
            saw_toolchain |= property.name == PROPERTY_TOOLCHAIN_FINGERPRINT;
            if !property.value.is_empty() && !is_recorded_digest(&property.value) {
                return Err(RemoteError::WorkerImageInvalid {
                    detail: format!(
                        "the recorded {} value is not a 64-hex BLAKE3 digest",
                        property.name
                    ),
                });
            }
            properties.push((property.name.clone(), property.value.clone()));
        }
        if !saw_toolchain {
            return Err(RemoteError::WorkerImageInvalid {
                detail: format!("the required {PROPERTY_TOOLCHAIN_FINGERPRINT} is absent"),
            });
        }
        if !properties.windows(2).all(|pair| pair[0].0 < pair[1].0) {
            return Err(RemoteError::WorkerImageInvalid {
                detail: "the properties are not strictly sorted by name (duplicates are \
                         indistinguishable from unsorted lists)"
                    .to_owned(),
            });
        }
        Ok(Self {
            image: doc.image,
            base_image: doc.base_image,
            toolchain: doc.toolchain,
            properties,
        })
    }

    /// The image name the recipe builds.
    #[must_use]
    pub fn image(&self) -> &str {
        &self.image
    }

    /// The base image stamp the recipe clones (the pinned
    /// `vm_base_name`).
    #[must_use]
    pub fn base_image(&self) -> &str {
        &self.base_image
    }

    /// The toolchain stamp the manifest's digests were recorded against.
    #[must_use]
    pub fn toolchain_stamp(&self) -> &str {
        &self.toolchain
    }

    /// The declared properties, sorted by name; an empty value is an
    /// unrecorded digest.
    #[must_use]
    pub fn properties(&self) -> &[(String, String)] {
        &self.properties
    }

    /// Whether every declared property carries a recorded digest — the
    /// T4 lane records them; until then no equality claim is available.
    #[must_use]
    pub fn is_recorded(&self) -> bool {
        self.properties.iter().all(|(_, value)| !value.is_empty())
    }
}

/// The A4 equality: does the agent's real advertisement (the probe's
/// fingerprints) equal the declared one? The manifest ships unrecorded
/// until the T4 lane records the digests — an unrecorded declaration
/// never passes (`ImageVerdict::Unrecorded`), a recorded disagreement
/// refuses (`HBR-1921` through [`ImageVerdict::Mismatch`]).
#[must_use]
pub fn recipe_verdict(agent: &WorkerAgent, declared: &DeclaredFingerprint) -> ImageVerdict {
    let unrecorded: Vec<&str> = declared
        .properties()
        .iter()
        .filter(|(_, value)| value.is_empty())
        .map(|(name, _)| name.as_str())
        .collect();
    if !unrecorded.is_empty() {
        return ImageVerdict::Unrecorded {
            detail: format!(
                "the manifest declares {} with no recorded digest; the T4 lane records them",
                unrecorded.join(", ")
            ),
        };
    }
    let advertised = agent.advertises();
    if advertised == declared.properties() {
        return ImageVerdict::Equal;
    }
    let mut rows: Vec<String> = declared
        .properties()
        .iter()
        .map(|(name, value)| {
            let other = advertised
                .iter()
                .find(|(advertised_name, _)| advertised_name == name)
                .map_or("(absent)", |(_, value)| value.as_str());
            format!("{name}: declared {value}, advertised {other}")
        })
        .collect();
    for (name, value) in &advertised {
        if !declared
            .properties()
            .iter()
            .any(|(declared_name, _)| declared_name == name)
        {
            rows.push(format!("{name}: undeclared, advertised {value}"));
        }
    }
    ImageVerdict::Mismatch {
        detail: rows.join("; "),
    }
}
