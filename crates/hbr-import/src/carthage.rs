//! The Carthage import and the Tuist guidance (HM-113 A4): prebuilt
//! xcframeworks under `Carthage/Build/` discover from the real on-disk
//! layout, validate against their `Info.plist` (`HBR-2911` refuses a
//! shell without one) and apply to a target as the typed link flag, the
//! framework search path and the Frameworks copy phase that embeds the
//! product. Tuist manifests (`Project.swift` / `Workspace.swift` at the
//! root or under `Tuist/`) are detected with guidance (`HBR-2912`):
//! hobereau imports the project `tuist generate` produces, never the
//! manifest itself.

use std::path::Path;

use hbr_model::{BuildPhase, CopyDestination, CopyToken, PhaseKind, PhasePayload, Target};

use crate::error::{ImportError, ImportResult};

/// One discovered prebuilt xcframework: its name (the directory stem)
/// and its repo-relative path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarthageFramework {
    /// The framework name the linker flags use (`Alamofire`).
    pub name: String,
    /// The repo-relative xcframework path
    /// (`Carthage/Build/Alamofire.xcframework`).
    pub path: String,
}

/// Discovers the prebuilt xcframeworks under `root`/`Carthage/Build`
/// (the real Carthage layout, including the platform-subdirectory
/// shape). Sorted by path so directory read order never leaks.
///
/// # Errors
///
/// [`ImportError::CarthageXcframeworkInvalid`] (`HBR-2911`) when a
/// `*.xcframework` directory carries no readable `Info.plist` — the
/// validation is real, never a name-pattern pass.
pub fn discover_xcframeworks(root: &Path) -> ImportResult<Vec<CarthageFramework>> {
    let build_dir = root.join("Carthage").join("Build");
    if !build_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut frameworks = Vec::new();
    let mut stack = vec![build_dir.clone()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).map_err(|source| ImportError::CarthageXcframeworkInvalid {
                detail: format!("cannot enumerate {}: {source}", dir.display()),
            })?;
        for entry in entries {
            let entry = entry.map_err(|source| ImportError::CarthageXcframeworkInvalid {
                detail: format!("cannot enumerate {}: {source}", dir.display()),
            })?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            }
        }
        // The directory itself may be an xcframework shell.
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(stem) = name.strip_suffix(".xcframework") {
            let plist = dir.join("Info.plist");
            let valid = std::fs::metadata(&plist).is_ok_and(|meta| meta.len() > 0);
            if !valid {
                return Err(ImportError::CarthageXcframeworkInvalid {
                    detail: format!(
                        "{} carries no readable Info.plist; a prebuilt xcframework validates \
                         against one",
                        dir.display()
                    ),
                });
            }
            let rel = path_strip_root(&dir, root);
            frameworks.push(CarthageFramework {
                name: stem.to_owned(),
                path: rel,
            });
        }
    }
    frameworks.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(frameworks)
}

/// Applies the discovered frameworks to one target: the `-framework`
/// link flag and the `Carthage/Build` search path ride the settings
/// (the `$(inherited)` anchor leads, exactly the Pods layer shape the
/// typed `LinkFlags` carry), and the Frameworks copy phase embeds the
/// prebuilt products.
///
/// # Errors
///
/// [`ImportError::CarthageXcframeworkInvalid`] when a framework path is
/// empty (the discovery contract broke).
pub fn apply_carthage_linkage(
    target: &mut Target,
    frameworks: &[CarthageFramework],
) -> ImportResult<()> {
    for framework in frameworks {
        if framework.path.is_empty() || framework.name.is_empty() {
            return Err(ImportError::CarthageXcframeworkInvalid {
                detail: "the discovery contract produced an empty name or path".to_owned(),
            });
        }
    }
    if frameworks.is_empty() {
        return Ok(());
    }
    let flag = format!(
        "$(inherited) {}",
        frameworks
            .iter()
            .map(|framework| format!("-framework {}", framework.name))
            .collect::<Vec<String>>()
            .join(" ")
    );
    target.settings.insert("OTHER_LDFLAGS".to_owned(), flag);
    target.settings.insert(
        "FRAMEWORK_SEARCH_PATHS".to_owned(),
        "$(inherited) Carthage/Build".to_owned(),
    );
    target.phases.push(BuildPhase {
        kind: PhaseKind::Frameworks,
        inputs: frameworks
            .iter()
            .map(|framework| framework.path.clone())
            .collect(),
        payload: PhasePayload::Copy(CopyDestination {
            token: CopyToken::Frameworks,
            subpath: String::new(),
        }),
    });
    Ok(())
}

/// Detects the Tuist manifests at `root` (`Project.swift`,
/// `Workspace.swift`, `Tuist.swift` and the `Tuist/` variants) and
/// refuses with guidance (`HBR-2912`) naming the first one.
///
/// # Errors
///
/// [`ImportError::TuistDetected`] when a manifest exists.
pub fn refuse_if_tuist(root: &Path) -> ImportResult<()> {
    const MANIFESTS: &[&str] = &[
        "Project.swift",
        "Workspace.swift",
        "Tuist.swift",
        "Tuist/Project.swift",
        "Tuist/Workspace.swift",
        "Tuist/Config.swift",
    ];
    for manifest in MANIFESTS {
        let path = root.join(manifest);
        if path.is_file() {
            return Err(ImportError::TuistDetected {
                path: (*manifest).to_owned(),
            });
        }
    }
    Ok(())
}

/// The repo-relative rendering of `path` under `root` (the discovery
/// contract: `/`-separated, never absolute, P1).
fn path_strip_root(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |rel| rel.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The discovery walk finds nested platform-layout frameworks too
    /// and sorts them.
    #[test]
    fn nested_layouts_discover_sorted() {
        let dir = std::env::temp_dir().join(format!("hbr-carthage-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for rel in [
            "Carthage/Build/iOS/Alamofire.xcframework/Info.plist",
            "Carthage/Build/Zlib.xcframework/Info.plist",
        ] {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(&path, b"plist").expect("plist");
        }
        let frameworks = discover_xcframeworks(&dir).expect("discover");
        assert_eq!(
            frameworks
                .iter()
                .map(|framework| framework.name.as_str())
                .collect::<Vec<&str>>(),
            vec!["Zlib", "Alamofire"],
            "the nested platform layout discovers, byte-order sorted by path (uppercase \
             before lowercase, the repo determinism norm)"
        );
        assert_eq!(
            frameworks[1].path,
            "Carthage/Build/iOS/Alamofire.xcframework"
        );
    }

    /// No Carthage tree discovers empty, and never errors.
    #[test]
    fn no_carthage_tree_discovers_empty() {
        let dir = std::env::temp_dir().join(format!("hbr-carthage-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("root");
        assert_eq!(
            discover_xcframeworks(&dir).expect("empty").len(),
            0,
            "a tree without a Carthage build dir discovers nothing",
        );
    }
}
