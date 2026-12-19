//! Framework bundle planning and assembly (HM-47): the versioned macOS
//! layout (`Versions/A`, `Versions/Current`, the top-level symlink web
//! through `Versions/Current`) and the flat iOS-family layout, the
//! `Headers`/`PrivateHeaders`/`Modules`/`Resources` content directories,
//! the synthesized framework `Info.plist`, and the mode-and-mtime
//! normalization under the fixed bundle clock. Assembly is pure file
//! orchestration over the hbr-fs materialization seam — no tool is ever
//! invoked — and the tree digest is the mode-and-symlink-aware
//! [`bundle_digest`](crate::bundle_digest), so every symlink target is
//! part of the digest (A1; the HM-47 risk table: "store symlinks as data
//! in digests").

use std::path::PathBuf;

use hbr_fs::{FileCopy, PathToken};
use hbr_model::{Product, Target};

use crate::assemble::{bundle_digest, normalize_tree};
use crate::error::{BundleError, BundleResult};
use crate::plan::InfoPlist;

/// The framework layout shape (HM-47 scope: "macOS versioned framework
/// layout (Versions/A, Current, top-level symlinks) vs flat iOS layout").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FrameworkLayout {
    /// The macOS shape: the binary and every content directory live under
    /// `Versions/A`, `Versions/Current` is a symlink to `A`, and the
    /// top-level `Name`/`Headers`/`PrivateHeaders`/`Modules`/`Resources`
    /// entries are symlinks through `Versions/Current`.
    #[default]
    Versioned,
    /// The iOS-family shape: the binary and content directories sit at
    /// the framework root with no `Versions` web and no symlinks.
    Flat,
}

/// The install plan for one framework bundle (HM-47): what goes into
/// `build/<Name>.framework`, where the linked dylib comes from, which
/// install name the link stage recorded and which content directories
/// ride along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkPlan {
    /// The framework name — also the binary's name under `Versions/A`
    /// and the top-level symlink name.
    pub name: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The layout shape: `Versioned` for macOS, `Flat` for the
    /// iOS-family platforms (an explicit plan decision — the phase-1
    /// platform model only lowers macOS, so an iOS lowering arrives with
    /// its owning milestone and states the layout explicitly).
    pub layout: FrameworkLayout,
    /// The linked dylib's repo-relative source path
    /// (`build/bin/FruitKit.dylib`).
    pub binary_source: String,
    /// The install name the link stage recorded
    /// (`-install_name @rpath/FruitKit.framework/FruitKit`). The embed
    /// stage resolves the executable's `@rpath` lookups against it.
    pub install_name: String,
    /// Repo-relative header paths, copied to
    /// `Versions/A/Headers/<rel>` (or the flat `Headers/<rel>`); sorted
    /// at construction.
    pub headers: Vec<String>,
    /// Repo-relative private-header paths, copied to
    /// `Versions/A/PrivateHeaders/<rel>`; sorted at construction.
    pub private_headers: Vec<String>,
    /// Repo-relative module-interface paths (`.swiftmodule` trees and
    /// the synthesized module map), copied to
    /// `Versions/A/Modules/<rel>`; sorted at construction.
    pub modules: Vec<String>,
    /// Repo-relative resource paths, copied to
    /// `Versions/A/Resources/<rel>`; sorted at construction.
    pub resources: Vec<String>,
    /// Repo-relative `SwiftPM` resource-bundle directories
    /// (`<Pkg>_<Target>.bundle`), copied whole into
    /// `Versions/A/Resources/<basename>`; sorted at construction.
    pub resource_bundles: Vec<String>,
    /// The synthesized framework Info.plist (package type `FMWK`).
    pub info_plist: InfoPlist,
}

impl FrameworkPlan {
    /// Lowers a canonical framework [`Target`] into a plan: the plist
    /// synthesizes from the target (package type `FMWK`), the macOS
    /// platform lowers to the `Versioned` layout, and every path list
    /// sorts deterministically.
    ///
    /// # Errors
    ///
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) when the product is
    /// not a framework, [`BundleError::PlanInvalid`] (`HBR-0801`) for a
    /// missing platform, an empty name or a non-token path.
    pub fn for_target(
        target: &Target,
        binary_source: impl Into<String>,
        install_name: impl Into<String>,
    ) -> BundleResult<Self> {
        if target.product != Product::Framework {
            return Err(BundleError::ProductNotBundle {
                product: target.product.to_string(),
            });
        }
        let platform = target
            .primary_platform()
            .ok_or(BundleError::PlanInvalid {
                detail: format!("target {} declares no platform to bundle for", target.name),
            })?
            .as_str()
            .to_owned();
        let info_plist = InfoPlist::synthesized(target)?;
        // The phase-1 platform model lowers macOS only, so the lowering
        // always proposes the versioned shape; an iOS-family plan states
        // its flat layout explicitly through with_layout — never a
        // silent guess.
        let layout = FrameworkLayout::Versioned;
        let plan = FrameworkPlan {
            name: target.name.clone(),
            platform,
            min_os: target.min_os.clone(),
            layout,
            binary_source: binary_source.into(),
            install_name: install_name.into(),
            headers: target.headers.clone(),
            private_headers: Vec::new(),
            modules: Vec::new(),
            resources: target.resources.clone(),
            resource_bundles: Vec::new(),
            info_plist,
        };
        plan.normalized()
    }

    /// Overrides the layout shape (the iOS-family lowering's explicit
    /// decision point).
    #[must_use]
    pub fn with_layout(mut self, layout: FrameworkLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Replaces the private-header list (sorted).
    #[must_use]
    pub fn with_private_headers(mut self, paths: Vec<String>) -> Self {
        let mut paths = paths;
        paths.sort();
        self.private_headers = paths;
        self
    }

    /// Replaces the module-interface list (sorted).
    #[must_use]
    pub fn with_modules(mut self, paths: Vec<String>) -> Self {
        let mut paths = paths;
        paths.sort();
        self.modules = paths;
        self
    }

    /// Replaces the resource-bundle directory list (sorted).
    #[must_use]
    pub fn with_resource_bundles(mut self, dirs: Vec<String>) -> Self {
        let mut dirs = dirs;
        dirs.sort();
        self.resource_bundles = dirs;
        self
    }

    /// Sorts every path list and validates the plan (the shared tail of
    /// every construction path).
    fn normalized(mut self) -> BundleResult<Self> {
        self.headers.sort();
        self.resources.sort();
        self.validate()?;
        Ok(self)
    }

    /// The framework directory name (`FruitKit.framework`).
    #[must_use]
    pub fn framework_dir_name(&self) -> String {
        format!("{}.framework", self.name)
    }

    /// The binary's tree-relative installed path under the framework
    /// directory (`Versions/A/FruitKit` for the versioned layout,
    /// `FruitKit` for the flat one) — also the top-level symlink target
    /// path the `@rpath` install name resolves through.
    #[must_use]
    pub fn binary_tree_path(&self) -> String {
        match self.layout {
            FrameworkLayout::Versioned => format!("Versions/A/{}", self.name),
            FrameworkLayout::Flat => self.name.clone(),
        }
    }

    /// Validates the plan: non-empty name and install name, token-shaped
    /// paths, and the plist's required keys.
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) or
    /// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`).
    pub fn validate(&self) -> BundleResult<()> {
        if self.name.is_empty() {
            return Err(BundleError::PlanInvalid {
                detail: "the framework name must not be empty".to_owned(),
            });
        }
        if self.install_name.is_empty() {
            return Err(BundleError::PlanInvalid {
                detail: "the framework install name must not be empty; record the \
                         -install_name the link stage ran with"
                    .to_owned(),
            });
        }
        PathToken::new(&self.binary_source).map_err(|_| BundleError::PlanInvalid {
            detail: format!(
                "binary source {:?} is not a repo-relative token",
                self.binary_source
            ),
        })?;
        for path in self.headers.iter().chain(&self.private_headers) {
            PathToken::new(path).map_err(|_| BundleError::PlanInvalid {
                detail: format!("header {path:?} is not a repo-relative token"),
            })?;
        }
        for path in self.modules.iter().chain(&self.resources) {
            PathToken::new(path).map_err(|_| BundleError::PlanInvalid {
                detail: format!("framework input {path:?} is not a repo-relative token"),
            })?;
        }
        for dir in &self.resource_bundles {
            crate::embed::validate_resource_bundle_dir(dir)?;
        }
        self.info_plist.validate()
    }
}

/// The assembled framework: its tree root, the state digest and the
/// symlink set it created (the data the embed stage stores and replays —
/// the HM-47 risk mitigation: "store symlinks as data").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkOutput {
    /// The framework directory (`<root>/build/FruitKit.framework`).
    pub framework_dir: PathBuf,
    /// The BLAKE3 tree digest over the sorted walk — symlink targets
    /// included (A1).
    pub digest: String,
    /// Every symlink the assembly created: `(tree-relative path, literal
    /// target)` pairs, in path-sorted order. The embed stage carries
    /// these as data so a cached replay can recreate the link web.
    pub symlinks: Vec<(String, String)>,
}

/// Assembles `plan` under `root` (HM-47): rebuilds
/// `<root>/build/<Name>.framework` from scratch (idempotent), copies the
/// linked dylib and every content input to the layout's location,
/// writes the synthesized Info.plist, creates the layout's symlink web
/// (versioned only), normalizes every mode and mtime (the fixed bundle
/// clock), and returns the tree digest with the symlink set as data (A1).
///
/// # Errors
///
/// [`BundleError::PlanInvalid`] (`HBR-0801`) for a bad plan,
/// [`BundleError::AssembleFailed`] (`HBR-0803`) when a copy or write
/// fails, [`BundleError::TreeUnreadable`] (`HBR-0805`) when the assembled
/// tree cannot be re-read.
pub fn assemble_framework(
    plan: &FrameworkPlan,
    root: &std::path::Path,
    copy: &FileCopy,
) -> BundleResult<FrameworkOutput> {
    plan.validate()?;
    let framework_dir = root.join("build").join(plan.framework_dir_name());
    crate::assemble::clean_tree(&framework_dir)?;
    std::fs::create_dir_all(&framework_dir).map_err(|e| BundleError::AssembleFailed {
        path: framework_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    copy_framework_content(plan, root, &framework_dir, copy)?;
    write_framework_plist(plan, &framework_dir)?;
    let symlinks = create_layout_web(plan, &framework_dir)?;
    normalize_tree(&framework_dir, &[plan.binary_tree_path()])?;
    let digest = bundle_digest(&framework_dir)?;
    Ok(FrameworkOutput {
        framework_dir,
        digest,
        symlinks,
    })
}

/// Copies the linked dylib and every content input into the assembled
/// framework tree (the layout decides each list's location and whether
/// the entries flatten to their basenames).
fn copy_framework_content(
    plan: &FrameworkPlan,
    root: &std::path::Path,
    framework_dir: &std::path::Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    // The linked dylib.
    let binary = framework_dir.join(plan.binary_tree_path());
    if let Some(parent) = binary.parent() {
        std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    crate::assemble::copy_file(root, &plan.binary_source, &binary, copy)?;

    // The content directories: headers, private headers and module
    // interfaces flatten to their basenames (the real Copy Headers
    // semantics — a framework's Headers/ carries `FruitKit.h`, not the
    // source tree); an input that is a source directory (a
    // `.swiftmodule` tree) copies whole under its basename. Resources
    // keep the HM-29 source-relative path convention (folder-reference
    // semantics — never flattened).
    let content: [(&str, &Vec<String>, bool); 4] = [
        ("Versions/A/Headers", &plan.headers, true),
        ("Versions/A/PrivateHeaders", &plan.private_headers, true),
        ("Versions/A/Modules", &plan.modules, true),
        ("Versions/A/Resources", &plan.resources, false),
    ];
    let flat: [(&str, &Vec<String>, bool); 4] = [
        ("Headers", &plan.headers, true),
        ("PrivateHeaders", &plan.private_headers, true),
        ("Modules", &plan.modules, true),
        ("Resources", &plan.resources, false),
    ];
    for (location, inputs, flatten) in match plan.layout {
        FrameworkLayout::Versioned => content,
        FrameworkLayout::Flat => flat,
    } {
        for relative in inputs {
            let destination = if flatten {
                let basename = relative.rsplit('/').next().unwrap_or(relative);
                framework_dir.join(location).join(basename)
            } else {
                framework_dir.join(location).join(relative)
            };
            let parent = destination.parent().ok_or(BundleError::PlanInvalid {
                detail: format!("framework input {relative:?} has no parent directory"),
            })?;
            std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
                path: parent.display().to_string(),
                detail: e.to_string(),
            })?;
            let source = root.join(relative);
            if source.is_dir() {
                crate::embed::copy_tree(&source, &destination, copy)?;
            } else {
                crate::assemble::copy_file(root, relative, &destination, copy)?;
            }
        }
    }
    // SwiftPM resource bundles install whole (never flattened).
    for bundle in &plan.resource_bundles {
        let source = root.join(bundle);
        let basename = bundle.rsplit('/').next().unwrap_or(bundle);
        let destination = framework_dir.join(resource_location(plan)).join(basename);
        std::fs::create_dir_all(destination.parent().ok_or(BundleError::PlanInvalid {
            detail: format!("resource bundle {bundle:?} has no parent directory"),
        })?)
        .map_err(|e| BundleError::AssembleFailed {
            path: destination.display().to_string(),
            detail: e.to_string(),
        })?;
        crate::embed::copy_tree(&source, &destination, copy).map_err(|e| {
            BundleError::AssembleFailed {
                path: destination.display().to_string(),
                detail: e.to_string(),
            }
        })?;
    }
    Ok(())
}

/// The tree-relative resources location for the plan's layout.
fn resource_location(plan: &FrameworkPlan) -> &'static str {
    match plan.layout {
        FrameworkLayout::Versioned => "Versions/A/Resources",
        FrameworkLayout::Flat => "Resources",
    }
}

/// Writes the synthesized Info.plist under the resources location.
fn write_framework_plist(
    plan: &FrameworkPlan,
    framework_dir: &std::path::Path,
) -> BundleResult<()> {
    let plist_path = framework_dir
        .join(resource_location(plan))
        .join("Info.plist");
    hbr_fs::write_atomic(&plist_path, plan.info_plist.to_xml()?.as_bytes()).map_err(|e| {
        BundleError::AssembleFailed {
            path: plist_path.display().to_string(),
            detail: e.to_string(),
        }
    })
}

/// Creates the layout's symlink web and returns it as data (versioned
/// only): `Current` first, then the top-level entries through
/// `Versions/Current` (only for content that exists).
fn create_layout_web(
    plan: &FrameworkPlan,
    framework_dir: &std::path::Path,
) -> BundleResult<Vec<(String, String)>> {
    if plan.layout == FrameworkLayout::Flat {
        return Ok(Vec::new());
    }
    let mut symlinks = Vec::new();
    create_link(framework_dir, "Versions/Current", "A", true, &mut symlinks)?;
    create_link(
        framework_dir,
        &plan.name,
        &format!("Versions/Current/{}", plan.name),
        true,
        &mut symlinks,
    )?;
    create_link(
        framework_dir,
        "Headers",
        "Versions/Current/Headers",
        !plan.headers.is_empty(),
        &mut symlinks,
    )?;
    create_link(
        framework_dir,
        "PrivateHeaders",
        "Versions/Current/PrivateHeaders",
        !plan.private_headers.is_empty(),
        &mut symlinks,
    )?;
    create_link(
        framework_dir,
        "Modules",
        "Versions/Current/Modules",
        !plan.modules.is_empty(),
        &mut symlinks,
    )?;
    create_link(
        framework_dir,
        "Resources",
        "Versions/Current/Resources",
        true,
        &mut symlinks,
    )?;
    symlinks.sort();
    Ok(symlinks)
}

/// Creates one symlink inside the framework tree, recording it as data.
/// `when` gates the content-conditional links (a framework without
/// headers carries no top-level Headers link).
fn create_link(
    framework_dir: &std::path::Path,
    relative: &str,
    target: &str,
    when: bool,
    symlinks: &mut Vec<(String, String)>,
) -> BundleResult<()> {
    if !when {
        return Ok(());
    }
    let path = framework_dir.join(relative);
    std::os::unix::fs::symlink(target, &path).map_err(|e| BundleError::AssembleFailed {
        path: path.display().to_string(),
        detail: e.to_string(),
    })?;
    symlinks.push((relative.to_owned(), target.to_owned()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_tree_path_follows_the_layout() {
        let base = FrameworkPlan {
            name: "FruitKit".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            layout: FrameworkLayout::Versioned,
            binary_source: "build/bin/FruitKit.dylib".to_owned(),
            install_name: "@rpath/FruitKit.framework/FruitKit".to_owned(),
            headers: Vec::new(),
            private_headers: Vec::new(),
            modules: Vec::new(),
            resources: Vec::new(),
            resource_bundles: Vec::new(),
            info_plist: InfoPlist::default(),
        };
        assert_eq!(base.binary_tree_path(), "Versions/A/FruitKit");
        assert_eq!(
            base.clone()
                .with_layout(FrameworkLayout::Flat)
                .binary_tree_path(),
            "FruitKit"
        );
    }
}
