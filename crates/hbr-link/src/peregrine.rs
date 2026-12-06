//! The [`PeregrineLinker`] (docs/ARCHITECTURE.md §5.5): peregrine's `pgr`
//! CLI subprocess, located via `[link].peregrine` config → `HBR_PGR` →
//! `PATH`, driven with ld64-shaped argv (§2 firewall: CLI only, no daemon
//! protocol, no `pgr-*` crate deps).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_fixtures::FixtureSet;
use hbr_toolchain::ToolDriver;

use crate::error::LinkError;
use crate::linker::{LinkOutput, Linker, LinkerCaps, LinkerId, link_request, probe_linker};
use crate::request::LinkRequest;

/// The peregrine `pgr` subprocess driver.
pub struct PeregrineLinker {
    pgr_path: PathBuf,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl PeregrineLinker {
    /// Builds the linker over an explicit `pgr` path.
    #[must_use]
    pub fn new(pgr_path: PathBuf, root: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        PeregrineLinker {
            pgr_path,
            root,
            driver,
        }
    }

    /// Locates `pgr` per §5.5: the explicit `[link].peregrine` config path
    /// first, then the `HBR_PGR` env var, then a scan of the constructed
    /// `PATH`. A located binary is verified to exist; nothing is spawned.
    ///
    /// # Errors
    ///
    /// [`LinkError::LinkerMissing`] (`HBR-0704`) when no candidate exists.
    pub fn locate(
        explicit: Option<&Path>,
        env: &BTreeMap<String, String>,
        driver: Arc<dyn ToolDriver>,
        root: PathBuf,
    ) -> Result<Self, LinkError> {
        if let Some(path) = explicit {
            if path.exists() {
                return Ok(PeregrineLinker::new(path.to_path_buf(), root, driver));
            }
            return Err(LinkError::LinkerMissing {
                detail: format!("configured pgr is missing: {}", path.display()),
            });
        }
        if let Some(from_env) = env.get("HBR_PGR") {
            let path = PathBuf::from(from_env);
            if path.exists() {
                return Ok(PeregrineLinker::new(path, root, driver));
            }
            return Err(LinkError::LinkerMissing {
                detail: format!("HBR_PGR points at a missing binary: {from_env}"),
            });
        }
        if let Some(path) = env.get("PATH").and_then(|path| scan_path(path)) {
            return Ok(PeregrineLinker::new(path, root, driver));
        }
        Err(LinkError::LinkerMissing {
            detail: "no [link].peregrine config, no HBR_PGR and no pgr on PATH".to_owned(),
        })
    }

    /// The `pgr` path this linker drives.
    #[must_use]
    pub fn pgr_path(&self) -> &PathBuf {
        &self.pgr_path
    }
}

/// Scans a `PATH` string for the first directory containing an executable
/// `pgr` entry.
fn scan_path(path_var: &str) -> Option<PathBuf> {
    for dir in path_var.split(':') {
        if dir.is_empty() {
            continue;
        }
        let candidate = Path::new(dir).join("pgr");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

impl Linker for PeregrineLinker {
    fn id(&self) -> LinkerId {
        LinkerId::Peregrine
    }

    fn probe(&self, fx: &FixtureSet) -> Result<LinkerCaps, Diagnostic> {
        probe_linker(
            LinkerId::Peregrine,
            &self.pgr_path,
            &[self.pgr_path.display().to_string(), "--version".to_owned()],
            &self.root,
            &*self.driver,
            fx,
        )
    }

    fn link(&self, req: &LinkRequest) -> Result<LinkOutput, Diagnostic> {
        link_request(&self.pgr_path, req, &self.root, &*self.driver)
    }
}
