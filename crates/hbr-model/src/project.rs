//! The IR [`Project`] node (HM-18): a named group of targets with its own
//! settings layer and provenance. One workspace carries one or more
//! projects; the legacy manifest's `[project]` *section* is a different
//! thing (the `hobereau.toml` schema, renamed
//! [`crate::ProjectSection`]).

use std::collections::BTreeMap;

use crate::provenance::ImportProvenance;
use crate::target::Target;

/// One project of the canonical IR (HM-18 scope: "Workspace, Project,
/// Target {…}"): the importers lower a document (manifest, pbxproj,
/// package) into one project; the workspace collects them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    /// The project name, unique within its workspace (validation
    /// enforces it).
    pub name: String,
    /// The project's targets, in importer order (dumps sort them by name).
    pub targets: Vec<Target>,
    /// The project-level settings layer (the base layer target settings
    /// resolve against).
    pub settings: BTreeMap<String, String>,
    /// Where the project was lowered from.
    pub provenance: Option<ImportProvenance>,
}

impl Project {
    /// A project with a name and no targets yet.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Project {
            name: name.into(),
            targets: Vec::new(),
            settings: BTreeMap::new(),
            provenance: None,
        }
    }

    /// Appends one target.
    #[must_use]
    pub fn with_target(mut self, target: Target) -> Self {
        self.targets.push(target);
        self
    }

    /// Sets the project-level settings layer.
    #[must_use]
    pub fn with_settings(mut self, settings: BTreeMap<String, String>) -> Self {
        self.settings = settings;
        self
    }

    /// Sets the project's provenance.
    #[must_use]
    pub fn with_provenance(mut self, provenance: ImportProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// The named target, if the project carries one.
    #[must_use]
    pub fn target(&self, name: &str) -> Option<&Target> {
        self.targets.iter().find(|target| target.name == name)
    }
}
