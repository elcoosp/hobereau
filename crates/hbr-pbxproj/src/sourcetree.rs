//! sourceTree resolution (HM-36 scope: "groups and file refs with
//! sourceTree (`SOURCE_ROOT`, group, `BUILT_PRODUCTS_DIR`, `SDKROOT`,
//! `DEVELOPER_DIR`, absolute) to `PathTokens`"; pin A3: "sourceTree
//! resolution matches the fixture goldens for every sourceTree kind").
//!
//! ADR-0017 decision 5: the five renderings are the A.6 token namespaces —
//! group-relative and `SOURCE_ROOT` → `@repo/<rel>`, `SDKROOT` →
//! `@sdk/<rel>`, `DEVELOPER_DIR` → `@toolchain/<rel>`,
//! `BUILT_PRODUCTS_DIR` → `@products/<rel>` (a pbxproj-level namespace for
//! build products; consumers map it onto the configured build dir) — and
//! `"<absolute>"` stays a verbatim absolute path, never rendered as a
//! hermetic token (A.6: tokens never contain absolute paths). Unknown
//! kinds and non-hermetic paths (`..`, absolute text under a relative
//! kind) fail closed with `HBR-0421`.
//!
//! Exception — the system framework roots: an absolute path under
//! `/System/Library/Frameworks/` or `/System/Library/PrivateFrameworks/`
//! names an OS framework the macOS SDK mirrors (iina's `PIP.framework` and
//! `CoreDisplay.framework`), so it resolves into the hermetic `@sdk`
//! namespace rather than leaking a host absolute path into the plan.

use std::fmt;

use crate::error::{PbxprojError, PbxprojResult};

/// The OS framework roots the macOS SDK mirrors under `SDKROOT`. An
/// absolute path under one of them is an SDK-rooted system framework, not
/// a host file.
const SYSTEM_FRAMEWORK_ROOTS: &[&str] = &[
    "/System/Library/Frameworks/",
    "/System/Library/PrivateFrameworks/",
];

/// The known sourceTree kinds (the closed set the resolver accepts).
const KNOWN_KINDS: &[&str] = &[
    "",
    "<group>",
    "SOURCE_ROOT",
    "BUILT_PRODUCTS_DIR",
    "SDKROOT",
    "DEVELOPER_DIR",
    "<absolute>",
];

fn source_tree_error(detail: impl Into<String>) -> PbxprojError {
    PbxprojError::SourceTreeUnresolvable {
        detail: detail.into(),
    }
}

/// The SDK-relative rendering (`System/Library/...`) of an absolute path
/// under a [`SYSTEM_FRAMEWORK_ROOTS`] prefix, when the remainder is a
/// plain non-empty path (no `.`, `..` or empty segments).
fn system_framework_rel(path: &str) -> Option<&str> {
    let rest = SYSTEM_FRAMEWORK_ROOTS
        .iter()
        .find_map(|root| path.strip_prefix(root))?;
    if rest.is_empty()
        || rest
            .split('/')
            .any(|component| matches!(component, "" | "." | ".."))
    {
        return None;
    }
    // Drop the leading `/`: `@sdk/System/Library/...` is SDK-rooted.
    path.get(1..)
}

/// A resolved source-tree path: one of the hermetic token namespaces or a
/// verbatim absolute path (ADR-0017 decision 5).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolvedPath {
    /// A repo-relative path, rendered `@repo/<rel>` (group-relative and
    /// `SOURCE_ROOT` kinds).
    Repo(String),
    /// An SDK-relative path, rendered `@sdk/<rel>` (`SDKROOT`).
    Sdk(String),
    /// A toolchain-relative path, rendered `@toolchain/<rel>`
    /// (`DEVELOPER_DIR`).
    Toolchain(String),
    /// A build-products-relative path, rendered `@products/<rel>`
    /// (`BUILT_PRODUCTS_DIR`).
    Products(String),
    /// A verbatim absolute path (`"<absolute>"`). Never rendered as a
    /// token; consumers that key on paths reject it (A.6).
    Absolute(String),
}

impl ResolvedPath {
    /// Resolves one `sourceTree` kind + path against the parent group's
    /// resolved directory (`group_dir`, repo-relative; the project root is
    /// `""`).
    ///
    /// # Errors
    ///
    /// [`PbxprojError::SourceTreeUnresolvable`] (`HBR-0421`) for an unknown
    /// kind, absolute or `..`-carrying path text under a relative kind, an
    /// empty path, or an absolute kind with a non-absolute path. An
    /// absolute system-framework path (under `/System/Library/Frameworks/`
    /// or `/System/Library/PrivateFrameworks/`) resolves to its `@sdk`
    /// rendering under every known kind.
    pub fn resolve(kind: &str, path: &str, group_dir: Option<&str>) -> PbxprojResult<Self> {
        if path.is_empty() {
            return Err(source_tree_error(format!(
                "sourceTree {kind:?} has an empty path"
            )));
        }
        if let Some(rel) = system_framework_rel(path).filter(|_| KNOWN_KINDS.contains(&kind)) {
            return Ok(ResolvedPath::Sdk(rel.to_owned()));
        }
        match kind {
            "" | "<group>" | "SOURCE_ROOT" => {
                if path.starts_with('/') {
                    return Err(source_tree_error(format!(
                        "absolute path {path:?} under sourceTree {kind:?} cannot render as a \
                         hermetic token"
                    )));
                }
                let base = match kind {
                    "SOURCE_ROOT" => "",
                    // Group-relative: anchored at the parent group's
                    // directory; an orphaned group anchors at the root.
                    _ => group_dir.unwrap_or(""),
                };
                let joined = join_rel(base, path)?;
                Ok(ResolvedPath::Repo(joined))
            }
            "BUILT_PRODUCTS_DIR" => {
                reject_relative_escape(path, kind)?;
                Ok(ResolvedPath::Products(path.to_owned()))
            }
            "SDKROOT" => {
                reject_relative_escape(path, kind)?;
                Ok(ResolvedPath::Sdk(path.to_owned()))
            }
            "DEVELOPER_DIR" => {
                reject_relative_escape(path, kind)?;
                Ok(ResolvedPath::Toolchain(path.to_owned()))
            }
            "<absolute>" => {
                if !path.starts_with('/') {
                    return Err(source_tree_error(format!(
                        "sourceTree \"<absolute>\" requires an absolute path, got {path:?}"
                    )));
                }
                Ok(ResolvedPath::Absolute(path.to_owned()))
            }
            other => Err(source_tree_error(format!(
                "unknown sourceTree {other:?} (expected \"\", \"<group>\", SOURCE_ROOT, \
                 BUILT_PRODUCTS_DIR, SDKROOT, DEVELOPER_DIR or \"<absolute>\")"
            ))),
        }
    }

    /// The repo-relative path, when this resolution anchors inside the
    /// repository (`@repo`). Filesystem-backed lowering (synchronized
    /// enumeration, xcconfig loading) joins this against the project root.
    #[must_use]
    pub fn as_repo_rel(&self) -> Option<&str> {
        match self {
            ResolvedPath::Repo(rel) => Some(rel),
            _ => None,
        }
    }

    /// True when the resolution is a verbatim absolute path — legal data,
    /// but never a hermetic build input (A.6/P1).
    #[must_use]
    pub const fn is_absolute(&self) -> bool {
        matches!(self, ResolvedPath::Absolute(_))
    }
}

impl fmt::Display for ResolvedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolvedPath::Repo(rel) => write!(f, "@repo/{rel}"),
            ResolvedPath::Sdk(rel) => write!(f, "@sdk/{rel}"),
            ResolvedPath::Toolchain(rel) => write!(f, "@toolchain/{rel}"),
            ResolvedPath::Products(rel) => write!(f, "@products/{rel}"),
            ResolvedPath::Absolute(path) => f.write_str(path),
        }
    }
}

/// Joins a group-relative path onto the parent group's directory,
/// normalizing `.` and `..` segments lexically (wikipedia-ios nests a
/// group with `path = ".."` inside the project tree). A `..` that climbs
/// past the repository root is refused (P1: no path escape).
fn join_rel(base: &str, path: &str) -> PbxprojResult<String> {
    let mut components: Vec<&str> = Vec::new();
    for component in base
        .split('/')
        .chain(path.split('/'))
        .filter(|component| !component.is_empty() && *component != ".")
    {
        if component == ".." {
            if components.pop().is_none() {
                return Err(source_tree_error(format!(
                    "path {path:?} escapes the repository root"
                )));
            }
        } else {
            components.push(component);
        }
    }
    // An empty result is the repository root itself (a group with
    // `path = ".."` directly under a top-level group), represented as
    // the empty repo-relative path.
    Ok(components.join("/"))
}

/// The product/sdk/toolchain kinds reject absolute text the same way the
/// repo kinds do (their consumers join against fixed roots).
fn reject_relative_escape(path: &str, kind: &str) -> PbxprojResult<()> {
    if path.starts_with('/') {
        return Err(source_tree_error(format!(
            "absolute path {path:?} under sourceTree {kind:?} cannot render as a hermetic token"
        )));
    }
    if path.split('/').any(|component| component == "..") {
        return Err(source_tree_error(format!(
            "path {path:?} escapes its sourceTree root"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_resolves_to_its_namespace() {
        assert_eq!(
            ResolvedPath::resolve("", "main.swift", Some("src")),
            Ok(ResolvedPath::Repo("src/main.swift".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "main.swift", Some("")),
            Ok(ResolvedPath::Repo("main.swift".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("SOURCE_ROOT", "lib.swift", None),
            Ok(ResolvedPath::Repo("lib.swift".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("BUILT_PRODUCTS_DIR", "App.app", None),
            Ok(ResolvedPath::Products("App.app".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("SDKROOT", "usr/lib/libz.dylib", None),
            Ok(ResolvedPath::Sdk("usr/lib/libz.dylib".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("DEVELOPER_DIR", "usr/bin/clang", None),
            Ok(ResolvedPath::Toolchain("usr/bin/clang".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("<absolute>", "/opt/X.framework", None),
            Ok(ResolvedPath::Absolute("/opt/X.framework".to_owned()))
        );
    }

    #[test]
    fn system_framework_roots_resolve_into_the_sdk_namespace() {
        assert_eq!(
            ResolvedPath::resolve(
                "<group>",
                "/System/Library/PrivateFrameworks/PIP.framework",
                Some("iina")
            ),
            Ok(ResolvedPath::Sdk(
                "System/Library/PrivateFrameworks/PIP.framework".to_owned()
            ))
        );
        assert_eq!(
            ResolvedPath::resolve(
                "<group>",
                "/System/Library/Frameworks/CoreDisplay.framework",
                Some("")
            ),
            Ok(ResolvedPath::Sdk(
                "System/Library/Frameworks/CoreDisplay.framework".to_owned()
            ))
        );
        assert_eq!(
            ResolvedPath::resolve(
                "<absolute>",
                "/System/Library/Frameworks/Cocoa.framework",
                None
            )
            .map(|path| path.to_string()),
            Ok("@sdk/System/Library/Frameworks/Cocoa.framework".to_owned())
        );
        // Traversal inside a system root and non-system absolute paths
        // still fail closed.
        assert_eq!(
            ResolvedPath::resolve(
                "<group>",
                "/System/Library/Frameworks/../PrivateFrameworks/PIP.framework",
                Some("")
            )
            .map_err(|error| error.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "/opt/local/X.framework", Some(""))
                .map_err(|error| error.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
    }

    #[test]
    fn group_parent_segments_normalize_and_root_escapes_fail_closed() {
        assert_eq!(
            ResolvedPath::resolve("<group>", "..", Some("Wikipedia/Code/Application")),
            Ok(ResolvedPath::Repo("Wikipedia/Code".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "../outside", Some("src")),
            Ok(ResolvedPath::Repo("outside".to_owned()))
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "..", Some("NotificationServiceExtension")),
            Ok(ResolvedPath::Repo(String::new())),
            "a `..` group directly under a top-level group anchors at the repository root"
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "../../outside", Some("src"))
                .map_err(|e| e.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
        assert_eq!(
            ResolvedPath::resolve("<group>", "/abs", Some(""))
                .map_err(|e| e.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
        assert_eq!(
            ResolvedPath::resolve("BUILT_PRODUCTS_DIR", "/abs", None)
                .map_err(|e| e.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
        assert_eq!(
            ResolvedPath::resolve("SOME_DIR", "x", None)
                .map_err(|e| e.diagnostic().code().to_string()),
            Err("HBR-0421".to_owned())
        );
    }
}
