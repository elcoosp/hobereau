//! The HM-36 lowering: the pbxproj object graph into the canonical
//! `hbr-model` [`Project`] (milestones/HM-36.md; ADR-0017 pins the
//! decisions).
//!
//! The lowering rides the canonical AST view (`Cst::to_ast` /
//! [`PlistValue`]) per ADR-0017 decision 1; lowering errors name the
//! offending object id instead of carrying source spans. Lowering rules:
//!
//! - behavior gates on object shape, `objectVersion` (46-77) gates only
//!   acceptance (decision 2; outside the matrix fails closed, `HBR-0425`);
//! - unknown isa kinds are recorded in [`LoweringReport::unknown_isas`],
//!   never fatal (decision 3); unknown *product types* stay the closed
//!   A1 set (`HBR-0408`);
//! - native targets map the seven §5.6 products; `PBXAggregateTarget`
//!   lowers with the additive [`Product::Aggregate`] kind; `PBXLegacyTarget`
//!   is rejected with `HBR-0420` (decision 4);
//! - file references resolve through the group ancestry and the sourceTree
//!   kinds into the five [`ResolvedPath`] renderings (decision 5, goldens
//!   in `tests/golden/hm36_sourcetree_v1.json`);
//! - synchronized root groups enumerate the real directory at import
//!   (decision 6, A2) — classification follows Xcode's on-disk behavior:
//!   compiler sources, headers, everything else resources;
//! - cross-project container proxies resolve through `remoteInfo` into
//!   [`DependencyKind::Product`] edges; broken proxies fail closed with
//!   `HBR-0423` (decision 7, A4);
//! - Swift package references lower into [`DependencyKind::Package`] edges
//!   and the report's `packages`; unknown requirement kinds fail closed
//!   with `HBR-0422` (decision 8);
//! - base configuration references load through the real `hbr-xcconfig`
//!   loader when a project root is available; filesystem-backed lowering
//!   without a root fails closed with `HBR-0424`;
//! - targets are returned sorted by name (the v1 convention).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_model::{
    Dependency, DependencyKind, ImportProvenance, Importer, Platform, Product, Project,
    SettingsStack, Target,
};

use crate::error::{PbxprojError, PbxprojResult};
use crate::graph::{ObjectGraph, PbxObject};
use crate::plist::{PlistValue, parse_document};
use crate::sourcetree::ResolvedPath;
use crate::sync::{self, SyncExceptions, SyncFileKind};

/// The depth cap on group-ancestry walks (a defensive bound against
/// adversarial `children` cycles; the same order of magnitude as the
/// parser's depth limit).
const ANCESTRY_CAP: u32 = 128;

/// The requirement of an `XCRemoteSwiftPackageReference` (ADR-0017
/// decision 8). Fetch and lock resolution stay HM-22's; this milestone
/// parses and represents.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PackageRequirement {
    /// `kind = exactVersion` with `version`.
    Exact(String),
    /// `kind = range` with `minimumVersion`..`maximumVersion`.
    Range(String, String),
    /// `kind = branch` with `branch`.
    Branch(String),
    /// `kind = upToNextMajorVersion` with `minimumVersion`.
    UpToNextMajor(String),
    /// `kind = upToNextMinorVersion` with `minimumVersion`.
    UpToNextMinor(String),
    /// `kind = minimumVersion` with `minimumVersion`.
    Minimum(String),
}

impl PackageRequirement {
    /// Parses the `requirement` dictionary of a remote package reference.
    ///
    /// # Errors
    ///
    /// [`PbxprojError::PackageRequirementInvalid`] (`HBR-0422`) for a
    /// missing kind, a kind whose version field is missing, or an unknown
    /// kind — fail closed, never a silent skip.
    pub fn parse(fields: &BTreeMap<String, PlistValue>) -> PbxprojResult<Self> {
        let kind = fields
            .get("kind")
            .and_then(PlistValue::as_str)
            .ok_or_else(|| PbxprojError::PackageRequirementInvalid {
                detail: "the requirement carries no kind".to_owned(),
            })?;
        let version = |field: &str| -> PbxprojResult<String> {
            fields
                .get(field)
                .and_then(PlistValue::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| PbxprojError::PackageRequirementInvalid {
                    detail: format!("requirement kind {kind:?} carries no {field}"),
                })
        };
        match kind {
            "exactVersion" => Ok(PackageRequirement::Exact(version("version")?)),
            "range" => Ok(PackageRequirement::Range(
                version("minimumVersion")?,
                version("maximumVersion")?,
            )),
            "branch" => Ok(PackageRequirement::Branch(version("branch")?)),
            "upToNextMajorVersion" => Ok(PackageRequirement::UpToNextMajor(version(
                "minimumVersion",
            )?)),
            "upToNextMinorVersion" => Ok(PackageRequirement::UpToNextMinor(version(
                "minimumVersion",
            )?)),
            "minimumVersion" => Ok(PackageRequirement::Minimum(version("minimumVersion")?)),
            other => Err(PbxprojError::PackageRequirementInvalid {
                detail: format!("unknown requirement kind {other:?}"),
            }),
        }
    }

    /// A short rendering (`"exact 1.2.0"`, `"up-to-next-major 1.2.0"`, …).
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            PackageRequirement::Exact(v) => format!("exact {v}"),
            PackageRequirement::Range(min, max) => format!("range {min}..{max}"),
            PackageRequirement::Branch(b) => format!("branch {b}"),
            PackageRequirement::UpToNextMajor(v) => format!("up-to-next-major {v}"),
            PackageRequirement::UpToNextMinor(v) => format!("up-to-next-minor {v}"),
            PackageRequirement::Minimum(v) => format!("minimum {v}"),
        }
    }
}

/// One Swift package reference of the document (remote or local), recorded
/// in [`LoweringReport::packages`] for the resolver milestones (HM-22).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PackageRef {
    /// An `XCRemoteSwiftPackageReference`: the repository URL and its
    /// parsed requirement.
    Remote {
        /// The `repositoryURL`.
        url: String,
        /// The parsed `requirement`.
        requirement: PackageRequirement,
    },
    /// An `XCLocalSwiftPackageReference`: the `relativePath`.
    Local {
        /// The package's path relative to the project.
        path: String,
    },
}

/// What the lowering recorded beyond the model: unknown isa kinds
/// (ADR-0017 decision 3) and the package references (decision 8).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoweringReport {
    /// isa kinds outside the known set, sorted and deduped — recorded, not
    /// fatal.
    pub unknown_isas: BTreeSet<String>,
    /// The document's Swift package references, sorted.
    pub packages: Vec<PackageRef>,
}

/// Lowers the first (and only) `PBXProject` of a document into the
/// canonical model, with a project root for the filesystem-backed nouns
/// (synchronized enumeration, xcconfig base configurations).
///
/// # Errors
///
/// The registered [`PbxprojError`] variants: parse/document shape
/// (`HBR-0405`/`0406`), unmapped `objectVersion` (`HBR-0425`), broken
/// object references (`HBR-0407`), unknown product types (`HBR-0408`),
/// legacy targets (`HBR-0420`), sourceTree (`HBR-0421`), package
/// requirements (`HBR-0422`), container proxies (`HBR-0423`), filesystem
/// availability (`HBR-0424`) and the model platform code `HBR-0404`.
pub fn import_project(text: &str, root: &Path) -> PbxprojResult<Project> {
    import_project_report(text, Some(root)).map(|(project, _)| project)
}

/// Lowers a document with no project root: everything except the
/// filesystem-backed nouns (synchronized enumeration, xcconfig loading).
/// Documents that carry those nouns fail closed (`HBR-0424`).
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_project`].
pub fn import_project_str(text: &str) -> PbxprojResult<Project> {
    import_project_report(text, None).map(|(project, _)| project)
}

/// Lowers a document and returns the model plus the lowering report.
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_project`].
pub fn import_project_report(
    text: &str,
    root: Option<&Path>,
) -> PbxprojResult<(Project, LoweringReport)> {
    let ast = parse_document(text)?;
    import_project_ast_report(&ast, root)
}

/// Lowers an already-parsed document AST.
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_project`], minus the
/// parse error.
pub fn import_project_ast(ast: &PlistValue, root: Option<&Path>) -> PbxprojResult<Project> {
    import_project_ast_report(ast, root).map(|(project, _)| project)
}

/// The report-carrying form of [`import_project_ast`].
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_project`].
pub fn import_project_ast_report(
    ast: &PlistValue,
    root: Option<&Path>,
) -> PbxprojResult<(Project, LoweringReport)> {
    let graph = ObjectGraph::from_ast(ast)?;
    let project_object = graph.project()?;
    let name = project_object
        .str_field("name")
        .ok_or_else(|| PbxprojError::InvalidDocument {
            detail: "the PBXProject object has no name".to_owned(),
        })?;

    // Legacy targets are rejected outright (ADR-0017 decision 4): an
    // external build tool in a project file is a non-hermetic input P1
    // forbids by default (the trust model, HM-52, owns that territory).
    if let Some(legacy) = graph.objects_of_isa("PBXLegacyTarget").next() {
        return Err(PbxprojError::LegacyTargetRejected {
            detail: format!(
                "target {} ({:?}) is a PBXLegacyTarget with buildToolPath {:?}; external build \
                 tools are outside the hermetic model",
                legacy.id,
                legacy.str_field("name").unwrap_or("unnamed"),
                legacy.str_field("buildToolPath").unwrap_or("unset")
            ),
        });
    }

    let mut ctx = LoweringContext {
        graph: &graph,
        root,
        report: LoweringReport::default(),
    };

    let settings = ctx.config_list_settings(project_object.id_field("buildConfigurationList"))?;

    let mut targets = Vec::new();
    for object in graph.objects_of_isa("PBXNativeTarget") {
        targets.push(ctx.lower_target(object)?);
    }
    for object in graph.objects_of_isa("PBXAggregateTarget") {
        targets.push(ctx.lower_aggregate(object)?);
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));

    ctx.report.unknown_isas.clone_from(graph.unknown_isas());
    ctx.collect_package_references(project_object)?;

    let mut project = Project::new(name);
    for target in targets {
        project = project.with_target(target);
    }
    let project = project
        .with_settings(settings)
        .with_provenance(ImportProvenance::new(Importer::Pbxproj));
    Ok((project, ctx.report))
}

/// The per-document lowering state: `'g` is the graph borrow (the graph
/// itself is a local of the import), `'doc` the document lifetime.
struct LoweringContext<'g, 'doc> {
    graph: &'g ObjectGraph<'doc>,
    root: Option<&'g Path>,
    report: LoweringReport,
}

/// A shape-level `HBR-0407` detail (a free function: no context state).
fn invalid_object(detail: impl Into<String>) -> PbxprojError {
    PbxprojError::InvalidObject {
        detail: detail.into(),
    }
}

impl<'doc> LoweringContext<'_, 'doc> {
    /// The merged settings of one `XCConfigurationList`: configurations
    /// sorted by name (later names override earlier ones), each
    /// configuration's base xcconfig entries under its own buildSettings.
    fn config_list_settings(
        &mut self,
        list_id: Option<&str>,
    ) -> PbxprojResult<BTreeMap<String, String>> {
        let Some(list_id) = list_id else {
            return Ok(BTreeMap::new());
        };
        let context = format!("configuration list {list_id}");
        let list = self
            .graph
            .resolve(list_id, "XCConfigurationList", &context)?;
        let config_ids = {
            let ids = list.strict_id_list("buildConfigurations").map_err(|_| {
                invalid_object(format!(
                    "XCConfigurationList {list_id} has no buildConfigurations array"
                ))
            })?;
            if ids.is_empty() {
                return Err(invalid_object(format!(
                    "XCConfigurationList {list_id} has no buildConfigurations"
                )));
            }
            ids
        };

        let mut configs = Vec::new();
        for id in config_ids {
            let config = self.graph.resolve(
                id,
                "XCBuildConfiguration",
                &format!("configuration list {list_id}"),
            )?;
            let name = config
                .str_field("name")
                .ok_or_else(|| invalid_object(format!("XCBuildConfiguration {id} has no name")))?;
            let base = self.base_configuration_settings(config, &format!("configuration {id}"))?;
            let settings = Self::string_settings(config, id)?;
            configs.push((name.to_owned(), base, settings));
        }
        configs.sort_by(|a, b| a.0.cmp(&b.0));

        let mut merged = BTreeMap::new();
        for (_, base, settings) in configs {
            // The base configuration's xcconfig entries sit UNDER the
            // configuration's own buildSettings (buildSettings override).
            for (key, value) in base {
                merged.insert(key, value);
            }
            for (key, value) in settings {
                merged.insert(key, value);
            }
        }
        Ok(merged)
    }

    /// The string-valued `buildSettings` of one configuration (non-string
    /// values fail closed, the v1 rule).
    fn string_settings(
        config: &PbxObject<'doc>,
        id: &str,
    ) -> PbxprojResult<BTreeMap<String, String>> {
        let mut settings = BTreeMap::new();
        if let Some(dict) = config
            .fields
            .get("buildSettings")
            .and_then(PlistValue::as_dict)
        {
            for (key, value) in dict {
                let Some(value) = value.as_str() else {
                    return Err(invalid_object(format!(
                        "build setting {key:?} of configuration {id} is not a string"
                    )));
                };
                settings.insert(key.clone(), value.to_owned());
            }
        }
        Ok(settings)
    }

    /// The entries of a configuration's `baseConfigurationReference`,
    /// lowered through the real `hbr-xcconfig` loader (ADR-0017 decision
    /// 6). Requires a project root unless the reference is absolute.
    fn base_configuration_settings(
        &mut self,
        config: &PbxObject<'doc>,
        context: &str,
    ) -> PbxprojResult<BTreeMap<String, String>> {
        let Some(file_ref_id) = config.id_field("baseConfigurationReference") else {
            return Ok(BTreeMap::new());
        };
        let file_ref = self
            .graph
            .resolve(file_ref_id, "PBXFileReference", context)?;
        let resolved = self.resolve_file_ref(file_ref, context)?;
        let path: std::path::PathBuf = match &resolved {
            ResolvedPath::Repo(rel) => {
                let Some(root) = self.root else {
                    return Err(PbxprojError::FilesystemLoweringUnavailable {
                        detail: format!(
                            "{context} carries a baseConfigurationReference ({rel}); loading it \
                             needs a project root"
                        ),
                    });
                };
                root.join(rel)
            }
            ResolvedPath::Absolute(path) => std::path::PathBuf::from(path),
            other => {
                return Err(PbxprojError::SourceTreeUnresolvable {
                    detail: format!(
                        "{context} anchors its base configuration at {other}, which is not an \
                         on-disk repository or absolute path"
                    ),
                });
            }
        };
        let document = hbr_xcconfig::load_file(&path, &hbr_xcconfig::LoadOptions::default())
            .map_err(|error| {
                invalid_object(format!(
                    "{context} references the unreadable or broken configuration {}: {error}",
                    path.display()
                ))
            })?;
        // The real HM-34 lowering: one layer per assignment in push order
        // (the chain semantics); flattening ascending layers keeps the
        // last-assignment-wins rule.
        let mut stack = SettingsStack::new();
        hbr_xcconfig::lower_into(&document, &mut stack, "pbxproj-base-configuration");
        let mut entries = BTreeMap::new();
        for layer in stack.layers() {
            for (key, value) in layer.values() {
                entries.insert(key.clone(), value.clone());
            }
        }
        Ok(entries)
    }

    /// The resolved directory of one group, repo-relative (`""` = the
    /// project root). Orphaned groups anchor at the root.
    fn group_dir(&self, group_id: &str, depth: u32) -> PbxprojResult<String> {
        if depth > ANCESTRY_CAP {
            return Err(invalid_object(format!(
                "the group ancestry of {group_id} is deeper than {ANCESTRY_CAP} levels"
            )));
        }
        let Some(object) = self.graph.get(group_id) else {
            return Err(invalid_object(format!(
                "the group ancestry of {group_id} references missing object {group_id}"
            )));
        };
        if !matches!(
            object.isa,
            "PBXGroup" | "PBXVariantGroup" | "PBXFileSystemSynchronizedRootGroup"
        ) {
            return Err(invalid_object(format!(
                "object {group_id} in a group ancestry has isa {:?}, expected a group",
                object.isa
            )));
        }
        let parent_dir = match self.graph.parent_of(group_id) {
            Some(parent_id) if parent_id != group_id => self.group_dir(parent_id, depth + 1)?,
            // Orphaned groups (the main group among them) anchor at the
            // project root.
            _ => String::new(),
        };
        let Some(path) = object.str_field("path") else {
            // A group without a path IS its parent's directory.
            return Ok(parent_dir);
        };
        let kind = object.str_field("sourceTree").unwrap_or("");
        let resolved = ResolvedPath::resolve(kind, path, Some(&parent_dir))?;
        match resolved.as_repo_rel() {
            Some(rel) => Ok(rel.to_owned()),
            None => Err(PbxprojError::SourceTreeUnresolvable {
                detail: format!(
                    "group {group_id} anchors at {resolved}, outside the repository root"
                ),
            }),
        }
    }

    /// Resolves one `PBXFileReference` into its [`ResolvedPath`] through
    /// the sourceTree kind and the parent group's directory. File refs
    /// without a `sourceTree` field resolve group-relative (the implicit
    /// `""` kind real documents omit).
    fn resolve_file_ref(
        &self,
        file_ref: &PbxObject<'doc>,
        context: &str,
    ) -> PbxprojResult<ResolvedPath> {
        let path = file_ref
            .str_field("path")
            .or_else(|| file_ref.str_field("name"))
            .ok_or_else(|| invalid_object(format!("file reference {} has no path", file_ref.id)))?;
        let kind = file_ref.str_field("sourceTree").unwrap_or("");
        let group_dir = match self.graph.parent_of(file_ref.id) {
            Some(parent_id) => Some(self.group_dir(parent_id, 0)?),
            None => None,
        };
        ResolvedPath::resolve(kind, path, group_dir.as_deref())
            .map_err(|error| invalid_object(format!("{context}: {error}")))
    }

    /// One phase's build files, resolved in document order.
    fn phase_files(
        &mut self,
        phase_id: &str,
        expected_isa: &str,
        context: &str,
    ) -> PbxprojResult<Vec<ResolvedPath>> {
        let phase = self.graph.resolve(phase_id, expected_isa, context)?;
        let files = phase
            .strict_id_list("files")
            .map_err(|_| invalid_object(format!("{expected_isa} {phase_id} has no files array")))?;
        let mut paths = Vec::with_capacity(files.len());
        for file_id in files {
            let build_file = self.graph.resolve(
                file_id,
                "PBXBuildFile",
                &format!("{context} build file {file_id}"),
            )?;
            let Some(file_ref_id) = build_file.id_field("fileRef") else {
                return Err(invalid_object(format!(
                    "build file {file_id} has no fileRef"
                )));
            };
            let file_ref = self.graph.resolve(
                file_ref_id,
                "PBXFileReference",
                &format!("build file {file_id}"),
            )?;
            paths.push(self.resolve_file_ref(file_ref, context)?);
        }
        Ok(paths)
    }

    /// The exception sets of one synchronized group that apply to
    /// `target_id`: file sets remove exact relative paths, folder sets
    /// remove subtrees (ADR-0017 decision 6).
    fn sync_exceptions_for(
        &self,
        group: &PbxObject<'doc>,
        target_id: &str,
    ) -> PbxprojResult<SyncExceptions> {
        let mut exceptions = SyncExceptions::default();
        for set_id in group.id_list("exceptions") {
            let set = self.graph.get(set_id).ok_or_else(|| {
                invalid_object(format!(
                    "synchronized group {} references missing exception set {set_id}",
                    group.id
                ))
            })?;
            match set.isa {
                "PBXFileSystemSynchronizedBuildFileExceptionSet" => {
                    if set.id_field("target") != Some(target_id) {
                        continue;
                    }
                    for file in set.strict_id_list("membershipExceptions")? {
                        exceptions.files.insert(file.to_owned());
                    }
                }
                "PBXFileSystemSynchronizedFolderExceptionSet" => {
                    if set.id_field("target") != Some(target_id) {
                        continue;
                    }
                    for folder in set.strict_id_list("membershipExceptions")? {
                        exceptions.folders.insert(folder.to_owned());
                    }
                }
                other => {
                    return Err(invalid_object(format!(
                        "exception set {set_id} has isa {other:?}, expected a synchronized \
                         exception set"
                    )));
                }
            }
        }
        Ok(exceptions)
    }

    /// The synchronized groups of one target, enumerated from the real
    /// directory (A2) and appended to the target's lists.
    fn lower_synchronized(
        &mut self,
        target_id: &str,
        group_ids: &[&str],
        target: &mut Target,
    ) -> PbxprojResult<()> {
        for group_id in group_ids {
            let group = self.graph.resolve(
                group_id,
                "PBXFileSystemSynchronizedRootGroup",
                &format!("target {target_id}"),
            )?;
            let dir = self.group_dir(group_id, 0)?;
            let exceptions = self.sync_exceptions_for(group, target_id)?;
            let Some(root) = self.root else {
                return Err(PbxprojError::FilesystemLoweringUnavailable {
                    detail: format!(
                        "target {target_id} attaches the synchronized folder {dir:?}; \
                         enumerating it needs a project root"
                    ),
                });
            };
            for file in sync::enumerate(root, &dir, &exceptions)? {
                let path = format!("@repo/{}", file.rel);
                match file.kind {
                    SyncFileKind::Source => target.sources.push(path),
                    SyncFileKind::Header => target.headers.push(path),
                    SyncFileKind::Resource => target.resources.push(path),
                }
            }
        }
        Ok(())
    }

    /// The dependencies of one target: local target edges, cross-project
    /// container proxies (A4) and package product dependencies.
    fn lower_dependencies(
        &mut self,
        target_id: &str,
        target_name: &str,
    ) -> PbxprojResult<Vec<Dependency>> {
        let mut deps = Vec::new();
        let target_object = self
            .graph
            .get(target_id)
            .ok_or_else(|| invalid_object(format!("target {target_id} vanished")))?;
        for dep_id in target_object.strict_id_list("dependencies")? {
            let context = format!("target {target_id} ({target_name})");
            let dependency = self
                .graph
                .resolve(dep_id, "PBXTargetDependency", &context)?;
            if let Some(dep_target_id) = dependency.str_field("target") {
                let dep_object = self.graph.get(dep_target_id).ok_or_else(|| {
                    invalid_object(format!(
                        "dependency {dep_id} references missing target {dep_target_id}"
                    ))
                })?;
                if !matches!(dep_object.isa, "PBXNativeTarget" | "PBXAggregateTarget") {
                    return Err(invalid_object(format!(
                        "dependency {dep_id} references {dep_target_id} with isa {:?}, expected \
                         a target",
                        dep_object.isa
                    )));
                }
                let dep_name = dep_object.str_field("name").ok_or_else(|| {
                    invalid_object(format!("dependency target {dep_target_id} has no name"))
                })?;
                deps.push(Dependency::target(dep_name));
            } else if let Some(proxy_id) = dependency.str_field("targetProxy") {
                deps.push(self.lower_container_proxy(proxy_id, &context)?);
            } else {
                return Err(invalid_object(format!(
                    "dependency {dep_id} has neither a local target nor a targetProxy"
                )));
            }
        }
        Ok(deps)
    }

    /// One cross-project `PBXContainerItemProxy` (A4: "Cross-project
    /// container proxies resolve or yield a typed diagnostic"): the
    /// remote target's id lives in the other document's namespace and is
    /// unresolvable by construction, so the edge names `remoteInfo` as a
    /// [`DependencyKind::Product`]; a proxy with a broken field or a
    /// dangling `containerPortal` fails closed with `HBR-0423`.
    fn lower_container_proxy(&self, proxy_id: &str, context: &str) -> PbxprojResult<Dependency> {
        let proxy = self
            .graph
            .resolve(proxy_id, "PBXContainerItemProxy", context)?;
        let broken = |detail: String| PbxprojError::ContainerProxyUnresolvable {
            detail: format!("container proxy {proxy_id}: {detail}"),
        };
        let portal = proxy
            .str_field("containerPortal")
            .ok_or_else(|| broken("carries no containerPortal".to_owned()))?;
        match self.graph.get(portal) {
            Some(object) if matches!(object.isa, "PBXFileReference" | "PBXProject") => {}
            Some(object) => {
                return Err(broken(format!(
                    "containerPortal {portal} has isa {:?}, expected the referenced project's \
                     PBXFileReference",
                    object.isa
                )));
            }
            None => {
                return Err(broken(format!(
                    "containerPortal {portal} does not resolve in this document"
                )));
            }
        }
        if proxy.str_field("remoteGlobalIDString").is_none() {
            return Err(broken("carries no remoteGlobalIDString".to_owned()));
        }
        let remote_info = proxy
            .str_field("remoteInfo")
            .ok_or_else(|| broken("carries no remoteInfo".to_owned()))?;
        Ok(Dependency::from_kind(DependencyKind::Product, remote_info))
    }

    /// The package product dependencies of one target
    /// (`packageProductDependencies`), as [`DependencyKind::Package`]
    /// edges; the backing package references land in the report.
    fn lower_package_dependencies(
        &mut self,
        target_id: &str,
        target: &mut Target,
    ) -> PbxprojResult<()> {
        let target_object = self
            .graph
            .get(target_id)
            .ok_or_else(|| invalid_object(format!("target {target_id} vanished")))?;
        for pd_id in target_object.id_list("packageProductDependencies") {
            let pd = self.graph.resolve(
                pd_id,
                "XCSwiftPackageProductDependency",
                &format!("target {target_id}"),
            )?;
            let product_name = pd.str_field("productName").ok_or_else(|| {
                invalid_object(format!(
                    "package product dependency {pd_id} has no productName"
                ))
            })?;
            target
                .deps
                .push(Dependency::from_kind(DependencyKind::Package, product_name));
            if let Some(pkg_id) = pd.id_field("package") {
                self.record_package_reference(pkg_id, &format!("package product {pd_id}"))?;
            }
        }
        Ok(())
    }

    /// Records one Swift package reference (`XCRemoteSwiftPackageReference`
    /// or `XCLocalSwiftPackageReference`) into the report.
    fn record_package_reference(&mut self, pkg_id: &str, context: &str) -> PbxprojResult<()> {
        let package = self.graph.get(pkg_id).ok_or_else(|| {
            invalid_object(format!("{context} references missing package {pkg_id}"))
        })?;
        match package.isa {
            "XCRemoteSwiftPackageReference" => {
                let url = package.str_field("repositoryURL").ok_or_else(|| {
                    invalid_object(format!("package {pkg_id} has no repositoryURL"))
                })?;
                let requirement_fields = package
                    .fields
                    .get("requirement")
                    .and_then(PlistValue::as_dict)
                    .ok_or_else(|| {
                        invalid_object(format!("package {pkg_id} has no requirement"))
                    })?;
                let requirement = PackageRequirement::parse(requirement_fields)?;
                self.report.packages.push(PackageRef::Remote {
                    url: url.to_owned(),
                    requirement,
                });
            }
            "XCLocalSwiftPackageReference" => {
                let path = package.str_field("relativePath").ok_or_else(|| {
                    invalid_object(format!("package {pkg_id} has no relativePath"))
                })?;
                self.report.packages.push(PackageRef::Local {
                    path: path.to_owned(),
                });
            }
            other => {
                return Err(invalid_object(format!(
                    "package {pkg_id} has isa {other:?}, expected a Swift package reference"
                )));
            }
        }
        Ok(())
    }

    /// Sweeps the whole graph for package references the target edges did
    /// not already record (targets may declare references without products).
    fn collect_package_references(&mut self, _project: &PbxObject<'doc>) -> PbxprojResult<()> {
        for package in self.graph.objects_of_isa("XCRemoteSwiftPackageReference") {
            let url = package.str_field("repositoryURL").ok_or_else(|| {
                invalid_object(format!("package {} has no repositoryURL", package.id))
            })?;
            let requirement_fields = package
                .fields
                .get("requirement")
                .and_then(PlistValue::as_dict)
                .ok_or_else(|| {
                    invalid_object(format!("package {} has no requirement", package.id))
                })?;
            let requirement = PackageRequirement::parse(requirement_fields)?;
            self.report.packages.push(PackageRef::Remote {
                url: url.to_owned(),
                requirement,
            });
        }
        for package in self.graph.objects_of_isa("XCLocalSwiftPackageReference") {
            let path = package.str_field("relativePath").ok_or_else(|| {
                invalid_object(format!("package {} has no relativePath", package.id))
            })?;
            self.report.packages.push(PackageRef::Local {
                path: path.to_owned(),
            });
        }
        // Requirement kinds validate even when no target consumes them.
        self.report.packages.sort();
        self.report.packages.dedup();
        Ok(())
    }

    /// Lowers one `PBXNativeTarget`.
    fn lower_target(&mut self, object: &PbxObject<'doc>) -> PbxprojResult<Target> {
        let target_id = object.id;
        let name = object
            .str_field("name")
            .ok_or_else(|| invalid_object(format!("target {target_id} has no name")))?;

        let product_type = object.str_field("productType").ok_or_else(|| {
            PbxprojError::UnsupportedProductType {
                detail: format!("target {target_id} ({name}) has no productType"),
            }
        })?;
        let product = product_from_type(product_type)?;

        let mut target = Target::new(name, product, Vec::new());
        self.lower_shared(object, &mut target)?;
        self.lower_package_dependencies(target_id, &mut target)?;
        target.deps = dedupe_deps(target.deps);
        Ok(target)
    }

    /// Lowers one `PBXAggregateTarget` (no product of its own; the
    /// additive [`Product::Aggregate`] kind, ADR-0017 decision 4).
    fn lower_aggregate(&mut self, object: &PbxObject<'doc>) -> PbxprojResult<Target> {
        let target_id = object.id;
        let name = object
            .str_field("name")
            .ok_or_else(|| invalid_object(format!("aggregate target {target_id} has no name")))?;
        let mut target = Target::new(name, Product::Aggregate, Vec::new());
        self.lower_shared(object, &mut target)?;
        target.deps = dedupe_deps(target.deps);
        Ok(target)
    }

    /// The lowering shared by native and aggregate targets: settings,
    /// phases, synchronized groups, dependencies, platform.
    fn lower_shared(&mut self, object: &PbxObject<'doc>, target: &mut Target) -> PbxprojResult<()> {
        let target_id = object.id;
        let target_name = target.name.clone();
        let context = format!("target {target_id} ({target_name})");

        let settings = self.config_list_settings(object.id_field("buildConfigurationList"))?;
        let sdk_root = settings
            .get("SDKROOT")
            .cloned()
            .unwrap_or_else(|| "macosx".to_owned());
        let min_os = settings
            .get("MACOSX_DEPLOYMENT_TARGET")
            .cloned()
            .unwrap_or_else(|| "13.0".to_owned());
        target.settings = settings;
        target.min_os = min_os;

        for phase_id in object.strict_id_list("buildPhases")? {
            let Some(phase) = self.graph.get(phase_id) else {
                return Err(invalid_object(format!(
                    "{context} references missing build phase {phase_id}"
                )));
            };
            match phase.isa {
                "PBXSourcesBuildPhase" => {
                    for path in self.phase_files(phase_id, "PBXSourcesBuildPhase", &context)? {
                        target.sources.push(path.to_string());
                    }
                }
                "PBXResourcesBuildPhase" => {
                    for path in self.phase_files(phase_id, "PBXResourcesBuildPhase", &context)? {
                        target.resources.push(path.to_string());
                    }
                }
                "PBXHeadersBuildPhase" => {
                    for path in self.phase_files(phase_id, "PBXHeadersBuildPhase", &context)? {
                        target.headers.push(path.to_string());
                    }
                }
                // Frameworks/copy/script phases and friends are recorded
                // objects the phase-1 lowering does not consume (HM-37
                // lowers the phases themselves).
                _ => {}
            }
        }

        self.lower_synchronized(
            target_id,
            &object.id_list("fileSystemSynchronizedGroups"),
            target,
        )?;
        target.deps = self.lower_dependencies(target_id, &target_name)?;

        target.platforms = vec![platform_from_sdkroot(&sdk_root)?];
        Ok(())
    }
}

/// Deduplicates dependency edges by (kind, name), preserving the first
/// occurrence (package products can appear both via
/// `packageProductDependencies` and build files' `productRef`).
fn dedupe_deps(deps: Vec<Dependency>) -> Vec<Dependency> {
    let mut seen = BTreeSet::new();
    let mut kept = Vec::with_capacity(deps.len());
    for dep in deps {
        if seen.insert((dep.kind, dep.name.clone())) {
            kept.push(dep);
        }
    }
    kept
}

/// Maps the seven §5.6 `productType` strings; everything else fails closed.
fn product_from_type(product_type: &str) -> PbxprojResult<Product> {
    match product_type {
        "com.apple.product-type.application" => Ok(Product::Application),
        "com.apple.product-type.framework" => Ok(Product::Framework),
        "com.apple.product-type.library.static" => Ok(Product::StaticLib),
        "com.apple.product-type.library.dynamic" => Ok(Product::DynamicLib),
        "com.apple.product-type.bundle" => Ok(Product::Bundle),
        "com.apple.product-type.app-extension" => Ok(Product::AppExtension),
        "com.apple.product-type.bundle.unit-test" => Ok(Product::TestBundle),
        other => Err(PbxprojError::UnsupportedProductType {
            detail: format!("productType {other:?} is not one of the lowered products"),
        }),
    }
}

/// Maps the phase-1 SDK root; anything but `macosx` fails closed.
fn platform_from_sdkroot(sdk_root: &str) -> PbxprojResult<Platform> {
    match sdk_root {
        "macosx" => Ok(Platform::MacOs),
        other => Err(PbxprojError::UnsupportedPlatform {
            detail: format!("SDKROOT {other:?} is outside the phase-1 platform set"),
        }),
    }
}
