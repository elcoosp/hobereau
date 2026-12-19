//! The `peregrine.lock` pin file (HM-27, extended by HM-59): the
//! repository's pinned peregrine contract, checked against the probed `pgr`
//! version at probe time. Drift is typed (`HBR-0712`): `backend=auto` falls
//! back to ld64 with the drift as its reason, `backend=peregrine` fails
//! closed — the same fail-closed contract a red probe has (A1). HM-59
//! extends the pin with the resident-daemon contract surface — the wire
//! `PROTO_VERSION` the independent codec speaks and the recorded sha256 of
//! the pinned `pgr` binary the T3 conformance gate targets — as optional
//! `key = value` lines after the version line (ADR-0022).

use std::path::Path;

use crate::error::LinkError;

/// The pinned peregrine release, loaded from `<root>/peregrine.lock`. The
/// first non-comment line is the pinned release tag (HM-27); optional
/// `key = value` lines after it carry the HM-59 resident-daemon contract
/// surface (`proto_version`, `checksum`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeregrinePin {
    /// The pinned peregrine release version (e.g. `0.22.0`).
    pub version: String,
    /// The pinned wire `PROTO_VERSION` the `pgrd` codec speaks (HM-59);
    /// `None` when the pin carries no `proto_version` line (the unpinned
    /// default still hard-gates on the codec constant).
    pub proto_version: Option<u32>,
    /// The recorded sha256 of the pinned `pgr` binary (HM-59 T3 target);
    /// `None` when the pin carries no `checksum` line.
    pub checksum: Option<String>,
}

impl PeregrinePin {
    /// Loads `<root>/peregrine.lock`: comment lines (`# …`) and blank
    /// lines are skipped, and the first remaining line is the pinned
    /// version. Optional `key = value` lines after it carry the HM-59
    /// contract surface (`proto_version = <u32>`, `checksum = <hex>`). A
    /// line after the version that is not a `key = value` pair is a second
    /// version line and refuses typed. A missing file is not an error — an
    /// unpinned repo probes against the contract minimum only.
    ///
    /// # Errors
    ///
    /// [`LinkError::PeregrinePinDrift`] (`HBR-0712`) when the file is
    /// unreadable, carries no version line, carries a second version line,
    /// or carries an unparseable `proto_version` value.
    pub fn load(root: &Path) -> Result<Option<Self>, LinkError> {
        let path = root.join("peregrine.lock");
        let Ok(text) = std::fs::read_to_string(&path) else {
            // A missing pin is the unpinned default, not drift.
            return Ok(None);
        };
        let mut version: Option<String> = None;
        let mut proto_version: Option<u32> = None;
        let mut checksum: Option<String> = None;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if version.is_some() {
                // After the version line, only `key = value` metadata is
                // accepted; anything else is a second version line.
                let Some((key, value)) = line.split_once('=') else {
                    return Err(LinkError::PeregrinePinDrift {
                        detail: "peregrine.lock carries more than one version line".to_owned(),
                    });
                };
                match key.trim() {
                    "proto_version" => {
                        proto_version = Some(value.trim().parse::<u32>().map_err(|_| {
                            LinkError::PeregrinePinDrift {
                                detail: format!(
                                    "peregrine.lock proto_version is not a u32: {value}"
                                ),
                            }
                        })?);
                    }
                    "checksum" => checksum = Some(value.trim().to_owned()),
                    _ => {
                        return Err(LinkError::PeregrinePinDrift {
                            detail: format!("peregrine.lock carries an unknown key: {key}"),
                        });
                    }
                }
            } else {
                version = Some(line.to_owned());
            }
        }
        match version {
            None => Err(LinkError::PeregrinePinDrift {
                detail: "peregrine.lock carries no version line".to_owned(),
            }),
            Some(version) => Ok(Some(PeregrinePin {
                version,
                proto_version,
                checksum,
            })),
        }
    }

    /// Whether the probed version string matches the pin exactly (the
    /// pin is the release tag; the probe reports that tag).
    #[must_use]
    pub fn matches(&self, probed: &str) -> bool {
        self.version == probed
    }

    /// Whether a daemon's announced `PROTO_VERSION` matches the pinned
    /// contract (HM-59 A1). When the pin carries no `proto_version`, the
    /// codec constant is the contract.
    #[must_use]
    pub fn matches_proto(&self, daemon_proto: u32, codec_proto: u32) -> bool {
        match self.proto_version {
            Some(pinned) => pinned == daemon_proto,
            None => codec_proto == daemon_proto,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hbr-link-pin-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
        dir
    }

    #[test]
    fn a_pin_file_loads_its_version() {
        let root = scratch("load");
        std::fs::write(
            root.join("peregrine.lock"),
            "# pinned by the release train\n0.22.0\n",
        )
        .expect("pin writable");
        let pin = PeregrinePin::load(&root)
            .expect("loads")
            .expect("a pin exists");
        assert_eq!(pin.version, "0.22.0");
        assert!(pin.matches("0.22.0"));
        assert!(!pin.matches("0.21.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_pin_is_not_drift() {
        let root = scratch("missing");
        assert!(PeregrinePin::load(&root).expect("loads").is_none());
    }

    #[test]
    fn malformed_pins_are_typed_refusals() {
        let root = scratch("empty");
        std::fs::write(root.join("peregrine.lock"), "# only a comment\n").expect("pin writable");
        let error = PeregrinePin::load(&root).expect_err("no version line");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0712");
        std::fs::write(root.join("peregrine.lock"), "0.22.0\n0.21.0\n").expect("pin writable");
        let error = PeregrinePin::load(&root).expect_err("two version lines");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0712");
        let _ = std::fs::remove_dir_all(&root);
    }
}
