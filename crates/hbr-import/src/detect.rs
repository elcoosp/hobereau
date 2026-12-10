//! The deterministic input detection (HM-54 A1's "init detects
//! Package.swift/xcodeproj/xcworkspace" and the report's input stage):
//! one root directory, a fixed detection order, sorted results.

use std::fs;
use std::path::Path;

use crate::error::{ImportError, ImportResult};

/// The kind of a detected legacy-ecosystem project input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    /// A `SwiftPM` package (`Package.swift`).
    SwiftPackage,
    /// An Xcode project directory (`*.xcodeproj`).
    XcodeProject,
    /// An Xcode workspace directory (`*.xcworkspace`).
    XcodeWorkspace,
}

impl ProjectKind {
    /// The canonical lowercase name (`"swiftpm"`, `"xcodeproj"`,
    /// `"xcworkspace"`), stable in the report JSON (A3 determinism).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SwiftPackage => "swiftpm",
            Self::XcodeProject => "xcodeproj",
            Self::XcodeWorkspace => "xcworkspace",
        }
    }
}

impl std::fmt::Display for ProjectKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One detected project input: its kind, its root-relative path and its
/// short name (the stem the manifest generator and the report render).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    /// The input kind.
    pub kind: ProjectKind,
    /// The path relative to the analysis root (`"Package.swift"`,
    /// `"Hello.xcodeproj"`); `/`-separated, never absolute (P1).
    pub path: String,
    /// The short name (`"Hello"` from `Hello.xcodeproj`; the directory
    /// name for a package — the parsed manifest's name refines it in the
    /// report).
    pub name: String,
}

/// Scans `root` for the HM-54 input set, in a fixed order: the
/// `Package.swift` file, then the `*.xcodeproj` directories, then the
/// `*.xcworkspace` directories, each set sorted by path so directory
/// read order never leaks into the output (A3).
///
/// # Errors
///
/// [`ImportError::NoProject`] when nothing matches;
/// [`ImportError::InputUnreadable`] when the root is not a readable
/// directory.
pub fn detect(root: &Path) -> ImportResult<Vec<Detection>> {
    let entries = fs::read_dir(root).map_err(|source| ImportError::InputUnreadable {
        detail: format!("cannot read {}: {source}", root.display()),
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| ImportError::InputUnreadable {
            detail: format!("cannot enumerate {}: {source}", root.display()),
        })?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();

    let mut detected = Vec::new();
    if names.iter().any(|name| name == "Package.swift") {
        detected.push(Detection {
            kind: ProjectKind::SwiftPackage,
            path: "Package.swift".to_owned(),
            name: dir_name(root),
        });
    }
    for name in &names {
        if name.ends_with(".xcodeproj") {
            detected.push(Detection {
                kind: ProjectKind::XcodeProject,
                path: name.clone(),
                name: name.trim_end_matches(".xcodeproj").to_owned(),
            });
        }
    }
    for name in &names {
        if name.ends_with(".xcworkspace") {
            detected.push(Detection {
                kind: ProjectKind::XcodeWorkspace,
                path: name.clone(),
                name: name.trim_end_matches(".xcworkspace").to_owned(),
            });
        }
    }
    if detected.is_empty() {
        return Err(ImportError::NoProject {
            root: root.display().to_string(),
        });
    }
    Ok(detected)
}

/// The root's directory name, falling back to the root as rendered when
/// the filesystem does not name it (the filesystem root).
fn dir_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}
