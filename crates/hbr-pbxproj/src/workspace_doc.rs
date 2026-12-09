//! The `contents.xcworkspacedata` importer (HM-38 A1: "Workspace file refs
//! resolve to project paths for group, container, absolute and self
//! locations"; the scope's "nested groups").
//!
//! A workspace document is a `Workspace`-rooted XML file whose children
//! are `FileRef` and `Group` elements carrying a `location` attribute of
//! the form `schema:path` (the schema split at the first colon, the
//! `XcodeProj` `XCWorkspaceDataElementLocationType` contract). The mapped
//! schemas are exactly the scope's four:
//!
//! - `group:<path>` — relative to the workspace's directory (or the
//!   enclosing group's resolved directory, the "nested groups" case);
//! - `container:<path>` — relative to the container root (the `.xcodeproj`
//!   bundle that embeds the workspace, or the caller's chosen root for a
//!   standalone one);
//! - `absolute:<path>` — verbatim (legal data, never a hermetic build
//!   input, the HM-36 decision-5 rule; never tokenized);
//! - `self:<path>` — the container project itself (the empty path names
//!   it directly; the `XcodeProj` library's "single project workspace in
//!   xcodeproj directory" case).
//!
//! Unknown schemas (`developer:`, `skipped:`, anything else), `..`
//! escapes under the relative kinds and absolute text under them fail
//! closed with `HBR-0432` — the same policy the sourceTree resolution
//! pins (HM-36 decision 5): the pinned group roots do not climb. Real
//! files that rely on `group:../sibling` escapes surface as typed
//! diagnostics; multi-root workspaces are HM-54's import territory (PR
//! drift note). Unknown elements fail closed (`HBR-0431`); unknown
//! attributes on known elements are tolerated (Xcode UI metadata).

use std::path::{Path, PathBuf};

use crate::error::{PbxprojError, PbxprojResult};
use crate::xml::{XmlDocumentKind, parse_xml};

/// The location of one `FileRef` or `Group`, typed over the four mapped
/// schemas (HM-38 A1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceLocation {
    /// `group:<path>` — workspace- or group-relative.
    Group {
        /// The path text after the prefix.
        path: String,
    },
    /// `container:<path>` — container-root-relative.
    Container {
        /// The path text after the prefix.
        path: String,
    },
    /// `absolute:<path>` — verbatim.
    Absolute {
        /// The absolute path text.
        path: String,
    },
    /// `self:<path>` — the container project itself.
    SelfRef {
        /// The path text after the prefix (often empty).
        path: String,
    },
}

impl WorkspaceLocation {
    /// True for [`WorkspaceLocation::Absolute`] — legal data that never
    /// enters a hermetic key (A.6/P1).
    #[must_use]
    pub const fn is_absolute(&self) -> bool {
        matches!(self, WorkspaceLocation::Absolute { .. })
    }

    /// Parses one `location` attribute value into the typed kind.
    ///
    /// # Errors
    ///
    /// [`PbxprojError::WorkspaceLocationUnresolvable`] (`HBR-0432`) for a
    /// missing prefix, an unknown schema, an empty relative path or
    /// absolute text under a relative kind.
    pub fn parse(text: &str) -> PbxprojResult<Self> {
        let Some((schema, path)) = text.split_once(':') else {
            return Err(PbxprojError::WorkspaceLocationUnresolvable {
                detail: format!("location {text:?} carries no schema prefix"),
            });
        };
        let location = match schema {
            "group" => WorkspaceLocation::Group {
                path: path.to_owned(),
            },
            "container" => WorkspaceLocation::Container {
                path: path.to_owned(),
            },
            "self" => WorkspaceLocation::SelfRef {
                path: path.to_owned(),
            },
            "absolute" => {
                if !path.starts_with('/') {
                    return Err(PbxprojError::WorkspaceLocationUnresolvable {
                        detail: format!("absolute location {text:?} carries a relative path"),
                    });
                }
                WorkspaceLocation::Absolute {
                    path: path.to_owned(),
                }
            }
            other => {
                return Err(PbxprojError::WorkspaceLocationUnresolvable {
                    detail: format!(
                        "location schema {other:?} is outside the mapped set (group, \
                         container, absolute, self)"
                    ),
                });
            }
        };
        if matches!(
            location,
            WorkspaceLocation::Group { .. } | WorkspaceLocation::Container { .. }
        ) && location_path(&location).is_empty()
        {
            return Err(PbxprojError::WorkspaceLocationUnresolvable {
                detail: format!("location {text:?} carries an empty path"),
            });
        }
        reject_escape(&location)?;
        Ok(location)
    }
}

/// The path text of a location (the prefix stripped).
fn location_path(location: &WorkspaceLocation) -> &str {
    match location {
        WorkspaceLocation::Group { path }
        | WorkspaceLocation::Container { path }
        | WorkspaceLocation::Absolute { path }
        | WorkspaceLocation::SelfRef { path } => path,
    }
}

/// The relative kinds reject `..` climbs and absolute text — the
/// sourceTree rule (HM-36 decision 5) applied to the workspace roots.
fn reject_escape(location: &WorkspaceLocation) -> PbxprojResult<()> {
    if location.is_absolute() {
        return Ok(());
    }
    let path = location_path(location);
    if path.starts_with('/') {
        return Err(PbxprojError::WorkspaceLocationUnresolvable {
            detail: format!(
                "absolute path {path:?} under a relative location kind cannot render as a \
                 workspace-anchored path"
            ),
        });
    }
    if path.split('/').any(|component| component == "..") {
        return Err(PbxprojError::WorkspaceLocationUnresolvable {
            detail: format!("path {path:?} escapes its workspace root"),
        });
    }
    Ok(())
}

/// One resolved `FileRef` of the workspace document: its typed location and
/// the project path it resolves to (A1). Document order is kept (the
/// order Xcode lists the references is what the import step replays).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceFileRef {
    /// The typed location (`group:`, `container:`, `absolute:`, `self:`).
    pub location: WorkspaceLocation,
    /// The resolved path: joined against the workspace directory, the
    /// container root or verbatim (absolute).
    pub resolved: String,
}

/// The lowered workspace document: every `FileRef` in document order with
/// its resolution (HM-38 A1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceDocument {
    /// The `FileRef`s, document order.
    pub file_refs: Vec<WorkspaceFileRef>,
}

/// Imports a `contents.xcworkspacedata` document, resolving every `FileRef`
/// to its project path (HM-38 A1).
///
/// `workspace_dir` is the directory containing the `.xcworkspace`;
/// `container_dir` is the container root (the `.xcodeproj` bundle for an
/// embedded `project.xcworkspace`, the workspace's own directory for a
/// standalone one — pass the workspace dir itself).
///
/// # Errors
///
/// [`PbxprojError::WorkspaceDocumentInvalid`] (`HBR-0431`) for malformed
/// XML, a non-`Workspace` root or unknown elements;
/// [`PbxprojError::WorkspaceLocationUnresolvable`] (`HBR-0432`) for a
/// location outside the mapped prefixes, an escape, or a `container:` /
/// `self:` ref without a container root.
pub fn import_workspace(
    xml: &str,
    workspace_dir: &Path,
    container_dir: Option<&Path>,
) -> PbxprojResult<WorkspaceDocument> {
    let root = parse_xml(
        xml,
        "contents.xcworkspacedata",
        XmlDocumentKind::Workspace,
        &crate::error::ParseLimits::default(),
    )?;
    let mut document = WorkspaceDocument::default();
    walk_workspace_element(&root, container_dir, workspace_dir, &mut document)?;
    Ok(document)
}

/// Walks one `Workspace`/`Group` element: `FileRef`s resolve against the
/// element's base directory (the workspace dir or the group's resolved
/// dir); nested groups chain theirs.
fn walk_workspace_element(
    element: &crate::xml::XmlNode,
    container_dir: Option<&Path>,
    base_dir: &Path,
    document: &mut WorkspaceDocument,
) -> PbxprojResult<()> {
    // The element's own location decides the base of nested group: refs
    // (Groups carry locations exactly like FileRefs).
    let mut base = PathBuf::from(base_dir);
    if element.name == "Group" {
        let text =
            element
                .attr("location")
                .ok_or_else(|| PbxprojError::WorkspaceDocumentInvalid {
                    detail: "a Group element carries no location attribute".to_owned(),
                })?;
        let location = WorkspaceLocation::parse(text)?;
        base = resolve_location(&location, container_dir, base_dir)?;
    }
    for child in &element.children {
        match child.name.as_str() {
            "FileRef" => {
                let text = child.attr("location").ok_or_else(|| {
                    PbxprojError::WorkspaceDocumentInvalid {
                        detail: "a FileRef element carries no location attribute".to_owned(),
                    }
                })?;
                let location = WorkspaceLocation::parse(text)?;
                let resolved = resolve_location(&location, container_dir, &base)?;
                document.file_refs.push(WorkspaceFileRef {
                    location,
                    resolved: resolved.to_string_lossy().into_owned(),
                });
            }
            "Group" => {
                walk_workspace_element(child, container_dir, &base, document)?;
            }
            other => {
                return Err(PbxprojError::WorkspaceDocumentInvalid {
                    detail: format!("the Workspace element carries the unknown child {other:?}"),
                });
            }
        }
    }
    Ok(())
}

/// Resolves one typed location to a path (A1): `group:` anchors at the
/// current base (workspace dir or enclosing group), `container:`/`self:`
/// at the container root, `absolute:` rides verbatim.
fn resolve_location(
    location: &WorkspaceLocation,
    container_dir: Option<&Path>,
    base_dir: &Path,
) -> PbxprojResult<PathBuf> {
    let missing_container = || PbxprojError::WorkspaceLocationUnresolvable {
        detail: "a container:/self: location needs a container root; pass the embedding \
                 project's directory"
            .to_owned(),
    };
    match location {
        WorkspaceLocation::Group { path } => Ok(join_inside(base_dir, path)),
        WorkspaceLocation::Container { path } => {
            let root = container_dir.ok_or_else(missing_container)?;
            Ok(join_inside(root, path))
        }
        WorkspaceLocation::SelfRef { path } => {
            let root = container_dir.ok_or_else(missing_container)?;
            // The empty `self:` names the container project itself.
            if path.is_empty() {
                Ok(root.to_path_buf())
            } else {
                Ok(join_inside(root, path))
            }
        }
        WorkspaceLocation::Absolute { path } => Ok(PathBuf::from(path)),
    }
}

/// Joins a relative path onto its root (the escape checks ran in
/// [`WorkspaceLocation::parse`]; this only renders the joined path).
fn join_inside(root: &Path, path: &str) -> PathBuf {
    if path.is_empty() {
        root.to_path_buf()
    } else {
        root.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_dir() -> PathBuf {
        PathBuf::from("/repo/Demo.xcworkspace")
    }

    #[test]
    fn locations_parse_into_the_four_kinds() {
        assert_eq!(
            WorkspaceLocation::parse("group:App/App.xcodeproj"),
            Ok(WorkspaceLocation::Group {
                path: "App/App.xcodeproj".to_owned()
            })
        );
        assert_eq!(
            WorkspaceLocation::parse("self:"),
            Ok(WorkspaceLocation::SelfRef {
                path: String::new()
            })
        );
        assert!(WorkspaceLocation::parse("absolute:/opt/V.xcodeproj").is_ok());
        assert_eq!(
            WorkspaceLocation::parse("skipped:App.xcodeproj")
                .map_err(|error| error.diagnostic().code().to_string()),
            Err("HBR-0432".to_owned())
        );
        assert_eq!(
            WorkspaceLocation::parse("group:../escape")
                .map_err(|error| error.diagnostic().code().to_string()),
            Err("HBR-0432".to_owned())
        );
        assert_eq!(
            WorkspaceLocation::parse("absolute:relative")
                .map_err(|error| error.diagnostic().code().to_string()),
            Err("HBR-0432".to_owned())
        );
    }

    #[test]
    fn self_ref_with_empty_path_resolves_to_the_container() {
        let location = WorkspaceLocation::parse("self:").expect("parses");
        let resolved = resolve_location(
            &location,
            Some(Path::new("/repo/Self.xcodeproj")),
            workspace_dir().as_path(),
        )
        .expect("resolves");
        assert_eq!(resolved, PathBuf::from("/repo/Self.xcodeproj"));
    }

    #[test]
    fn container_without_a_root_refuses() {
        let location = WorkspaceLocation::parse("container:Lib/Lib.xcodeproj").expect("parses");
        let error = resolve_location(&location, None, workspace_dir().as_path())
            .expect_err("no container root refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0432");
    }
}
