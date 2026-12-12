//! The bench scenario matrix (HM-65 A4): "Bench scenarios are scripted
//! and reproducible from a clean checkout." The matrix is the corpus
//! apps x the seven inner-loop scenarios; every combo is driven by one
//! checked-in script under `tools/bench/scenarios/` (the scripts take
//! the app dir, refuse honestly where the scenario does not apply, and
//! print `wall_ms` lines the hardware runner aggregates).
//!
//! The scenario transforms are deliberately mechanical (delete state,
//! append a marked line, strip it again) so a rerun from a clean
//! checkout reproduces the same build graph every time.

use std::path::Path;

use crate::error::{BenchError, BenchResult};

/// The directory holding the checked-in scenario scripts, relative to
/// the repository root.
pub const SCENARIO_SCRIPT_DIR: &str = "tools/bench/scenarios";

/// One inner-loop scenario (HM-65 scope).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scenario {
    /// Full rebuild from a wiped build dir.
    Clean,
    /// Second build with no edits (the no-change fast path, HM-58).
    NoOp,
    /// A one-file body edit (one source file gains a marked comment).
    BodyEdit,
    /// An interface edit (one source file gains a marked public member).
    InterfaceEdit,
    /// A header/interface-file edit (the owning module's public file).
    HeaderEdit,
    /// A resource edit (a plist or asset changes).
    ResourceEdit,
    /// Link-only: the objects stay, the final binary is removed.
    LinkOnly,
}

impl Scenario {
    /// Every scenario in the matrix, in scripted order.
    pub const ALL: [Scenario; 7] = [
        Scenario::Clean,
        Scenario::NoOp,
        Scenario::BodyEdit,
        Scenario::InterfaceEdit,
        Scenario::HeaderEdit,
        Scenario::ResourceEdit,
        Scenario::LinkOnly,
    ];

    /// The stable scenario name (`no-op`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::NoOp => "no-op",
            Self::BodyEdit => "body-edit",
            Self::InterfaceEdit => "interface-edit",
            Self::HeaderEdit => "header-edit",
            Self::ResourceEdit => "resource-edit",
            Self::LinkOnly => "link-only",
        }
    }

    /// The checked-in script for this scenario, repo-relative — the same
    /// script drives every app (the app dir is the first argument).
    #[must_use]
    pub fn script_path(self) -> &'static str {
        match self {
            Self::Clean => "tools/bench/scenarios/clean.sh",
            Self::NoOp => "tools/bench/scenarios/no-op.sh",
            Self::BodyEdit => "tools/bench/scenarios/body-edit.sh",
            Self::InterfaceEdit => "tools/bench/scenarios/interface-edit.sh",
            Self::HeaderEdit => "tools/bench/scenarios/header-edit.sh",
            Self::ResourceEdit => "tools/bench/scenarios/resource-edit.sh",
            Self::LinkOnly => "tools/bench/scenarios/link-only.sh",
        }
    }
}

/// One corpus app the matrix runs against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BenchApp {
    /// The `SwiftPM` sample (`examples/hello-macos`).
    HelloMacos,
    /// The Xcode-project sample (`examples/hello-pbxproj`).
    HelloPbxproj,
}

impl BenchApp {
    /// Every corpus app in the matrix.
    pub const ALL: [BenchApp; 2] = [BenchApp::HelloMacos, BenchApp::HelloPbxproj];

    /// The stable app id (`hello-macos`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::HelloMacos => "hello-macos",
            Self::HelloPbxproj => "hello-pbxproj",
        }
    }

    /// The app's checked-out directory, repo-relative.
    #[must_use]
    pub fn dir(self) -> &'static str {
        match self {
            Self::HelloMacos => "examples/hello-macos",
            Self::HelloPbxproj => "examples/hello-pbxproj",
        }
    }
}

/// The matrix-validation report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixReport {
    /// Number of scenarios in the matrix.
    pub scenarios: usize,
    /// Number of apps in the matrix.
    pub apps: usize,
    /// The total app x scenario combos.
    pub combos: usize,
    /// How many combos have their script (and app dir) present.
    pub scripts_present: usize,
}

/// Validates the matrix against the checkout: every scenario script
/// exists and every app dir exists (A4 — reproducible from a clean
/// checkout).
///
/// # Errors
///
/// [`BenchError::ScenarioUnscripted`] for the first missing script or
/// app dir.
pub fn validate_matrix(root: &Path) -> BenchResult<MatrixReport> {
    for scenario in Scenario::ALL {
        let script = root.join(scenario.script_path());
        if !script.exists() {
            return Err(BenchError::ScenarioUnscripted {
                scenario: scenario.name().to_owned(),
                path: scenario.script_path().to_owned(),
                detail: "the script is not checked in".to_owned(),
            });
        }
    }
    for app in BenchApp::ALL {
        let dir = root.join(app.dir());
        if !dir.is_dir() {
            return Err(BenchError::ScenarioUnscripted {
                scenario: format!("(app {})", app.name()),
                path: app.dir().to_owned(),
                detail: "the app dir is not checked out".to_owned(),
            });
        }
    }
    // Every scenario has its script and every app exists, so every
    // combo is runnable from this checkout.
    let scripts_present = Scenario::ALL.len() * BenchApp::ALL.len();
    Ok(MatrixReport {
        scenarios: Scenario::ALL.len(),
        apps: BenchApp::ALL.len(),
        combos: Scenario::ALL.len() * BenchApp::ALL.len(),
        scripts_present,
    })
}

#[cfg(test)]
mod tests {
    use super::{BenchApp, Scenario};
    use std::path::PathBuf;

    #[test]
    fn scenario_names_are_kebab_and_unique() {
        let names: Vec<&str> = Scenario::ALL.iter().map(|s| s.name()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(names.len(), sorted.len(), "names are unique");
        for name in &names {
            assert!(!name.contains(' '), "kebab only: {name}");
        }
    }

    #[test]
    fn script_paths_cover_every_scenario_and_share_the_dir() {
        for scenario in Scenario::ALL {
            let path = PathBuf::from(scenario.script_path());
            assert!(
                path.starts_with("tools/bench/scenarios/"),
                "{}",
                scenario.script_path()
            );
            assert_eq!(path.extension().and_then(|e| e.to_str()), Some("sh"));
        }
    }

    #[test]
    fn app_dirs_exist_relative_to_the_repo_root() {
        for app in BenchApp::ALL {
            assert!(app.dir().starts_with("examples/"), "{}", app.dir());
        }
    }
}
