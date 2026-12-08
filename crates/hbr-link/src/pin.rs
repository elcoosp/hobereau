//! The `peregrine.lock` pin file (HM-27): the repository's pinned
//! peregrine release, checked against the probed `pgr` version at probe
//! time. Drift is typed (`HBR-0712`): `backend=auto` falls back to ld64
//! with the drift as its reason, `backend=peregrine` fails closed — the
//! same fail-closed contract a red probe has (A1).

use std::path::Path;

use crate::error::LinkError;

/// The pinned peregrine release, loaded from `<root>/peregrine.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeregrinePin {
    /// The pinned peregrine release version (e.g. `0.22.0`).
    pub version: String,
}

impl PeregrinePin {
    /// Loads `<root>/peregrine.lock`: comment lines (`# …`) and blank
    /// lines are skipped, and the first remaining line is the pinned
    /// version. A missing file is not an error — an unpinned repo probes
    /// against the contract minimum only.
    ///
    /// # Errors
    ///
    /// [`LinkError::PeregrinePinDrift`] (`HBR-0712`) when the file is
    /// unreadable or carries no (or more than one) version line.
    pub fn load(root: &Path) -> Result<Option<Self>, LinkError> {
        let path = root.join("peregrine.lock");
        let Ok(text) = std::fs::read_to_string(&path) else {
            // A missing pin is the unpinned default, not drift.
            return Ok(None);
        };
        let versions: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        match versions.as_slice() {
            [] => Err(LinkError::PeregrinePinDrift {
                detail: "peregrine.lock carries no version line".to_owned(),
            }),
            [version] => Ok(Some(PeregrinePin {
                version: (*version).to_owned(),
            })),
            _ => Err(LinkError::PeregrinePinDrift {
                detail: "peregrine.lock carries more than one version line".to_owned(),
            }),
        }
    }

    /// Whether the probed version string matches the pin exactly (the
    /// pin is the release tag; the probe reports that tag).
    #[must_use]
    pub fn matches(&self, probed: &str) -> bool {
        self.version == probed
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
