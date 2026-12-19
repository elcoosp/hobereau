//! The canonical model (HM-110 A1's contract): the validated,
//! normalized form of a [`Project`] the generator serializes — the form
//! the real `hbr_pbxproj` import stack lowers a generated document back
//! into, exactly.
//!
//! Normalization is documented and reported, never silent: target order
//! becomes the imported name-sorted order, source paths carry the
//! `@repo/` anchor import renders, `MACOSX_DEPLOYMENT_TARGET` and
//! `SDKROOT` ride the settings import reads `min_os` and the platform
//! from, and targets without a script phase gain the generator's
//! `hobereau build` invocation. A model that carries anything the
//! synchronized-folder shape cannot represent refuses typed
//! (`HBR-2501`) — the generator never drops a fact silently.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_model::{
    BuildPhase, ImportProvenance, Importer, PhaseKind, Platform, Product, Project, ScriptPhase,
    Target,
};
use hbr_pbxproj::{SyncExceptions, SyncFileKind, enumerate as sync_enumerate};

use crate::error::{XcodegenError, XcodegenResult};

/// The external build target's reserved name: the generator synthesizes
/// the `PBXAggregateTarget` that batches `hobereau build` unless the
/// model already carries one (the round-trip regeneration case).
pub const EXTERNAL_BUILD_TARGET: &str = "Hobereau";

/// The default `hobereau` invocation the script phases carry.
pub const DEFAULT_INVOCATION: &str = "hobereau build";

/// What canonicalization normalized (reported, never silent).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Normalizations {
    /// The model's target order was not the imported name-sorted order.
    pub targets_sorted: bool,
    /// Source paths that lost their `@repo/` anchor on the way in.
    pub paths_repo_anchored: usize,
    /// The `OWNER:SETTING` pairs canonicalization added
    /// (`MACOSX_DEPLOYMENT_TARGET`/`SDKROOT` from `min_os`/platform).
    pub settings_added: Vec<String>,
    /// The targets whose script phase the generator synthesized (the
    /// model carried none).
    pub scripts_synthesized: Vec<String>,
    /// The external build target was synthesized (the model carried
    /// none).
    pub aggregate_synthesized: bool,
    /// On-disk files the synchronized folders exclude as membership
    /// exceptions (present on disk, unclaimed by the model).
    pub exceptions_planned: usize,
}

/// One planned synchronized folder: the group's path under the repo and
/// the membership exceptions (group-relative) the unclaimed on-disk
/// files become.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncGroupPlan {
    /// The group's repo-relative path (`Sources/App`).
    pub path: String,
    /// The group-relative exception paths, sorted.
    pub exceptions: Vec<String>,
}

/// One canonical target: the exact record the generated document lowers
/// back into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalTarget {
    /// The target name.
    pub name: String,
    /// The product (`Product::Aggregate` for the external build target).
    pub product: Product,
    /// `PBXNativeTarget` when the product type registry carries a
    /// `productType`, `PBXAggregateTarget` otherwise.
    pub native: bool,
    /// The settings the target's configurations carry (both, import
    /// merges them back to exactly this map).
    pub settings: BTreeMap<String, String>,
    /// The minimum deployment OS (`MACOSX_DEPLOYMENT_TARGET`'s value).
    pub min_os: String,
    /// The `@repo/`-anchored sources in enumeration order.
    pub sources: Vec<String>,
    /// The `@repo/`-anchored headers in enumeration order.
    pub headers: Vec<String>,
    /// The `@repo/`-anchored resources in enumeration order.
    pub resources: Vec<String>,
    /// The single script phase the target carries.
    pub script: ScriptPhase,
    /// The synchronized folders, sorted by path.
    pub groups: Vec<SyncGroupPlan>,
}

/// The canonical model of one project: name, project-level settings,
/// name-sorted targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalModel {
    /// The project name (the `PBXProject`'s `name`).
    pub name: String,
    /// The project-level settings (both configurations carry them; the
    /// import merge reproduces the map).
    pub settings: BTreeMap<String, String>,
    /// The targets, name-sorted (the imported order).
    pub targets: Vec<CanonicalTarget>,
    /// What canonicalization normalized.
    pub normalizations: Normalizations,
}

impl CanonicalModel {
    /// The `hbr_model::Project` the real import stack lowers a generated
    /// document into — the A1 round-trip equality's right-hand side.
    #[must_use]
    pub fn to_project(&self) -> Project {
        let mut project = Project::new(self.name.clone()).with_settings(self.settings.clone());
        for target in &self.targets {
            let mut model_target =
                Target::new(target.name.clone(), target.product, target.sources.clone())
                    .with_platforms(vec![Platform::MacOs])
                    .with_min_os(target.min_os.clone())
                    .with_settings(target.settings.clone())
                    .with_phase(BuildPhase::script(target.script.clone()));
            // The ordered lists ride the same fields import fills.
            model_target.headers.clone_from(&target.headers);
            model_target.resources.clone_from(&target.resources);
            project = project.with_target(model_target);
        }
        project.with_provenance(ImportProvenance::new(Importer::Pbxproj))
    }
}

/// Validates and normalizes a [`Project`] into the canonical form the
/// generator serializes.
///
/// # Errors
///
/// [`XcodegenError::ShapeRefused`] (`HBR-2501`) for anything the
/// synchronized-folder shape cannot represent: a file that is not on
/// disk, a classification disagreement with Xcode's synchronized
/// folders, a platform outside the phase-1 macOS set, build phases or
/// dependency edges the shape carries no object for, a product without
/// a registered `productType`, or a target that collides with the
/// reserved [`EXTERNAL_BUILD_TARGET`] name.
pub fn canonicalize(project: &Project, root: &Path) -> XcodegenResult<CanonicalModel> {
    canonicalize_with(project, root, DEFAULT_INVOCATION)
}

/// The option-carrying form of [`canonicalize`]: the script phases'
/// `hobereau` invocation is part of the canonical shape, so a
/// non-default [`crate::generate::GenerateOptions::hobereau_invocation`] canonicalizes
/// with it (the round-trip equality holds per options).
///
/// # Errors
///
/// The same [`XcodegenError`] variants as [`canonicalize`].
pub fn canonicalize_with(
    project: &Project,
    root: &Path,
    invocation: &str,
) -> XcodegenResult<CanonicalModel> {
    let mut normalizations = Normalizations::default();

    let mut input_targets: Vec<&Target> = project.targets.iter().collect();
    input_targets.sort_by(|left, right| left.name.cmp(&right.name));
    if input_targets
        .windows(2)
        .any(|pair| pair[0].name == pair[1].name)
    {
        return Err(XcodegenError::ShapeRefused {
            detail: "two targets share one name; the imported order is name-sorted and \
                     names are unique"
                .to_owned(),
        });
    }
    normalizations.targets_sorted = input_targets
        .iter()
        .zip(project.targets.iter())
        .any(|(sorted, input)| sorted.name != input.name);

    let mut targets = Vec::with_capacity(input_targets.len() + 1);
    let mut carries_external = false;
    for target in &input_targets {
        if target.name == EXTERNAL_BUILD_TARGET {
            carries_external = true;
        }
        targets.push(canonicalize_target(
            target,
            root,
            invocation,
            &mut normalizations,
        )?);
    }
    if !carries_external {
        targets.push(external_build_target(invocation));
        normalizations.aggregate_synthesized = true;
    }
    targets.sort_by(|left, right| left.name.cmp(&right.name));

    Ok(CanonicalModel {
        name: project.name.clone(),
        settings: project.settings.clone(),
        targets,
        normalizations,
    })
}

/// The synthesized external build target: a `PBXAggregateTarget` named
/// [`EXTERNAL_BUILD_TARGET`] whose script phase runs `hobereau build`
/// (the "Run uses hobereau output" posture; a `PBXLegacyTarget` is never
/// emitted — the real lowering refuses it, `HBR-0420`).
#[must_use]
fn external_build_target(invocation: &str) -> CanonicalTarget {
    CanonicalTarget {
        name: EXTERNAL_BUILD_TARGET.to_owned(),
        product: Product::Aggregate,
        native: false,
        // The same normalized pair canonicalize_target derives for a
        // model-carried aggregate: regeneration over the imported model
        // then reproduces the identical document (the idempotence pin).
        settings: BTreeMap::from([
            (
                String::from("MACOSX_DEPLOYMENT_TARGET"),
                String::from("13.0"),
            ),
            (String::from("SDKROOT"), String::from("macosx")),
        ]),
        min_os: String::from("13.0"),
        sources: Vec::new(),
        headers: Vec::new(),
        resources: Vec::new(),
        script: ScriptPhase {
            name: Some(String::from("Run hobereau")),
            shell_script: format!("exec {invocation}"),
            input_paths: Vec::new(),
            output_paths: Vec::new(),
            input_file_lists: None,
            output_file_lists: None,
            run_only_for_deployment_postprocessing: false,
            always_out_of_date: true,
            trusted: false,
        },
        groups: Vec::new(),
    }
}

/// The target's one script phase: the model's own when it carries
/// exactly one (the round-trip regeneration case), the generator's
/// `hobereau build` invocation synthesized otherwise. The synchronized
/// shape carries script phases only — any other phase kind refuses.
///
/// # Errors
///
/// [`XcodegenError::ShapeRefused`] for a non-script phase, more than
/// one script phase, a trusted script, or a script phase without its
/// record.
fn canonical_script(
    target: &Target,
    invocation: &str,
    normalizations: &mut Normalizations,
    refused: &dyn Fn(String) -> XcodegenError,
) -> XcodegenResult<ScriptPhase> {
    let name = &target.name;
    let mut scripts = Vec::new();
    for phase in &target.phases {
        match phase.kind {
            PhaseKind::Script => scripts.push(phase),
            other => {
                return Err(refused(format!(
                    "carries a {other} build phase; the synchronized shape carries the \
                     script phase only (Xcode builds nothing itself)"
                )));
            }
        }
    }
    match scripts.as_slice() {
        [] => {
            normalizations.scripts_synthesized.push(name.clone());
            Ok(ScriptPhase {
                name: Some(format!("Run hobereau ({name})")),
                shell_script: format!("exec {invocation} --target {name}"),
                input_paths: Vec::new(),
                output_paths: Vec::new(),
                input_file_lists: None,
                output_file_lists: None,
                run_only_for_deployment_postprocessing: false,
                // Freshness is hobereau's decision: the synthesized
                // phase is always out of date for Xcode.
                always_out_of_date: true,
                trusted: false,
            })
        }
        [phase] => {
            let hbr_model::PhasePayload::Script(payload_script) = &phase.payload else {
                return Err(refused(
                    "carries a script phase without a script record".to_owned(),
                ));
            };
            if payload_script.trusted {
                return Err(refused(
                    "carries a trusted script phase; generation emits untrusted scripts \
                     only (the trust model owns trust decisions)"
                        .to_owned(),
                ));
            }
            Ok(payload_script.clone())
        }
        _ => Err(refused(
            "carries more than one script phase; the synchronized shape carries one".to_owned(),
        )),
    }
}

/// Canonicalizes one target: the product/platform/settings shape, the
/// script phase and the disk-backed synchronized folders.
///
/// # Errors
///
/// [`XcodegenError::ShapeRefused`] — the same variants as
/// [`canonicalize`], with the target named.
fn canonicalize_target(
    target: &Target,
    root: &Path,
    invocation: &str,
    normalizations: &mut Normalizations,
) -> XcodegenResult<CanonicalTarget> {
    let name = &target.name;
    let refused = |detail: String| XcodegenError::ShapeRefused {
        detail: format!("target {name}: {detail}"),
    };

    // The external build target's name is reserved: the generator
    // synthesizes that aggregate, so a model target carrying the name
    // must be exactly one (an empty PBXAggregateTarget — the
    // round-trip regeneration case).
    if *name == EXTERNAL_BUILD_TARGET {
        if target.product != Product::Aggregate {
            return Err(refused(format!(
                "the name {EXTERNAL_BUILD_TARGET} is reserved for the external build \
                 target the generator synthesizes; only an empty aggregate may carry it"
            )));
        }
        if !target.sources.is_empty() || !target.headers.is_empty() || !target.resources.is_empty()
        {
            return Err(refused(format!(
                "the aggregate named {EXTERNAL_BUILD_TARGET} carries files; the external \
                 build target carries none"
            )));
        }
    }

    // The product must be one the generated document can name: the
    // registry consult (HM-70 A1) decides native (a registered
    // productType) versus aggregate.
    let spec = hbr_model::spec(target.product).ok_or_else(|| {
        refused(format!(
            "product {} is not in the product-type registry",
            target.product
        ))
    })?;
    let native = spec.product_type.is_some();
    if !native && target.product != Product::Aggregate {
        return Err(refused(format!(
            "product {} carries no pbxproj productType; only the external build target \
             lowers as a PBXAggregateTarget",
            target.product
        )));
    }

    // Platforms: the generated document sets SDKROOT = macosx (the
    // phase-1 platform set the real lowering maps).
    if target
        .platforms
        .iter()
        .any(|platform| *platform != Platform::MacOs)
    {
        return Err(refused(
            "carries a platform outside the phase-1 macOS set; the generated document \
             sets SDKROOT = macosx"
                .to_owned(),
        ));
    }

    // Facts the synchronized shape carries no object for refuse instead
    // of being dropped.
    if !target.deps.is_empty() {
        return Err(refused(
            "carries dependency edges; the synchronized shape carries no \
             PBXTargetDependency objects"
                .to_owned(),
        ));
    }
    if !target.build_rules.is_empty() {
        return Err(refused(
            "carries build rules; the synchronized shape carries no PBXBuildRule objects"
                .to_owned(),
        ));
    }

    // Settings: the two keys import reads min_os and the platform from
    // ride the settings, added from the typed fields when absent.
    let mut settings = target.settings.clone();
    for (key, value) in [
        ("MACOSX_DEPLOYMENT_TARGET", target.min_os.as_str()),
        ("SDKROOT", "macosx"),
    ] {
        match settings.get(key) {
            Some(carried) if carried != value => {
                return Err(refused(format!(
                    "settings carry {key} = {carried:?}, which disagrees with the typed \
                     field ({value:?})"
                )));
            }
            Some(_) => {}
            None => {
                settings.insert((*key).to_owned(), value.to_owned());
                normalizations.settings_added.push(format!("{name}:{key}"));
            }
        }
    }

    let script = canonical_script(target, invocation, normalizations, &refused)?;

    // The disk-backed synchronized folders. Every claimed file must be
    // on disk and classify the way Xcode classifies it; every on-disk
    // file the model does not claim becomes a membership exception.
    let sources = normalize_paths(&target.sources, name, normalizations)?;
    let headers = normalize_paths(&target.headers, name, normalizations)?;
    let resources = normalize_paths(&target.resources, name, normalizations)?;
    if native && sources.is_empty() && headers.is_empty() && resources.is_empty() {
        return Err(refused(
            "carries no files; a native target's synchronized folders need at least one".to_owned(),
        ));
    }

    let mut claimed: BTreeMap<&str, SyncFileKind> = BTreeMap::new();
    for (paths, kind) in [
        (sources.iter(), SyncFileKind::Source),
        (headers.iter(), SyncFileKind::Header),
        (resources.iter(), SyncFileKind::Resource),
    ] {
        for path in paths {
            if claimed.contains_key(path.as_str()) {
                return Err(refused(format!(
                    "classifies {path:?} twice (it appears in more than one file list)"
                )));
            }
            claimed.insert(path.as_str(), kind);
        }
    }

    // The minimal covering set of synchronized folders: the top-most
    // ancestor directories of every claimed file's parent.
    let mut parents: BTreeSet<&str> = BTreeSet::new();
    for path in claimed.keys() {
        let parent = path.rsplit_once('/').map(|(dir, _)| dir).ok_or_else(|| {
            refused(format!(
                "file {path:?} sits at the repository root; a synchronized folder \
                     needs a parent directory"
            ))
        })?;
        parents.insert(parent);
    }
    let groups_dirs: Vec<&str> = parents
        .iter()
        .copied()
        .filter(|dir| {
            !parents
                .iter()
                .any(|other| *other != *dir && dir.starts_with(&format!("{other}/")))
        })
        .collect();

    let mut groups = Vec::new();
    let mut canonical_sources = Vec::new();
    let mut canonical_headers = Vec::new();
    let mut canonical_resources = Vec::new();
    for dir in &groups_dirs {
        let enumerated =
            sync_enumerate(root, dir, &SyncExceptions::default()).map_err(|error| {
                refused(format!(
                    "synchronized folder {dir:?} does not enumerate: {error}"
                ))
            })?;
        let mut exceptions = Vec::new();
        for file in &enumerated {
            if let Some(&kind) = claimed.get(file.rel.as_str()) {
                if kind != file.kind {
                    return Err(refused(format!(
                        "classifies {} as {:?}, but Xcode's synchronized folders classify \
                         it as {:?}; generation cannot represent the disagreement",
                        file.rel,
                        kind.as_str(),
                        file.kind.as_str()
                    )));
                }
                let anchored = format!("@repo/{}", file.rel);
                match kind {
                    SyncFileKind::Source => canonical_sources.push(anchored),
                    SyncFileKind::Header => canonical_headers.push(anchored),
                    SyncFileKind::Resource => canonical_resources.push(anchored),
                }
            } else {
                let relative = file
                    .rel
                    .strip_prefix(&format!("{dir}/"))
                    .unwrap_or(&file.rel);
                exceptions.push(relative.to_owned());
            }
        }
        normalizations.exceptions_planned += exceptions.len();
        groups.push(SyncGroupPlan {
            path: (*dir).to_owned(),
            exceptions,
        });
    }
    // A claimed file the enumeration never yielded is not on disk (the
    // same disk-backed rule the import enforces).
    for path in claimed.keys() {
        let anchored = format!("@repo/{path}");
        let landed = canonical_sources.contains(&anchored)
            || canonical_headers.contains(&anchored)
            || canonical_resources.contains(&anchored);
        if !landed {
            return Err(refused(format!(
                "claims {path:?}, which is not on disk; synchronized membership is \
                 disk-backed and cannot be faked"
            )));
        }
    }

    Ok(CanonicalTarget {
        name: name.clone(),
        product: target.product,
        native,
        settings,
        min_os: target.min_os.clone(),
        sources: canonical_sources,
        headers: canonical_headers,
        resources: canonical_resources,
        script,
        groups,
    })
}

/// Strips the `@repo/` anchor from a model path and validates the
/// relative shape (`..` escapes refuse; the disk walk would too).
fn normalize_paths(
    paths: &[String],
    target: &str,
    normalizations: &mut Normalizations,
) -> XcodegenResult<Vec<String>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let rel = match path.strip_prefix("@repo/") {
            Some(rest) => {
                normalizations.paths_repo_anchored += 1;
                rest
            }
            None => path.as_str(),
        };
        if rel.is_empty()
            || rel.starts_with('/')
            || rel
                .split('/')
                .any(|component| component == ".." || component.is_empty())
        {
            return Err(XcodegenError::ShapeRefused {
                detail: format!(
                    "target {target}: file path {path:?} is not a relative path under the \
                     repository root"
                ),
            });
        }
        out.push(rel.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hbr-xcodegen-canonical-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn put(root: &Path, rel: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        fs::write(path, "x\n").expect("file");
    }

    #[test]
    fn the_external_build_target_is_synthesized_and_reserved() {
        let root = scratch("external");
        put(&root, "Sources/App/main.swift");
        let target = Target::new(
            "App",
            Product::Application,
            vec!["Sources/App/main.swift".to_owned()],
        );
        let model =
            canonicalize(&Project::new("Demo").with_target(target), &root).expect("canonicalizes");
        assert!(model.normalizations.aggregate_synthesized);
        let external = model
            .targets
            .iter()
            .find(|target| target.name == EXTERNAL_BUILD_TARGET)
            .expect("the external build target is synthesized");
        assert!(!external.native);
        assert_eq!(external.script.shell_script, "exec hobereau build");
        assert!(external.script.always_out_of_date);

        // A model target named Hobereau that is NOT an empty aggregate
        // refuses (the name is reserved).
        let impostor = Target::new(
            EXTERNAL_BUILD_TARGET,
            Product::Application,
            vec!["Sources/App/main.swift".to_owned()],
        );
        let error = canonicalize(&Project::new("Demo").with_target(impostor), &root)
            .expect_err("the impostor refuses");
        assert!(error.to_string().contains("Hobereau"), "{error}");
    }

    #[test]
    fn an_aggregate_target_round_trips_without_files() {
        let root = scratch("aggregate");
        put(&root, "Sources/App/main.swift");
        let app = Target::new(
            "App",
            Product::Application,
            vec!["Sources/App/main.swift".to_owned()],
        );
        let aggregate = Target::new("Helper", Product::Aggregate, Vec::new()).with_phase(
            BuildPhase::script(ScriptPhase {
                name: Some(String::from("Helper script")),
                shell_script: String::from("echo helper"),
                input_paths: Vec::new(),
                output_paths: Vec::new(),
                input_file_lists: None,
                output_file_lists: None,
                run_only_for_deployment_postprocessing: false,
                always_out_of_date: false,
                trusted: false,
            }),
        );
        let model = canonicalize(
            &Project::new("Demo").with_target(app).with_target(aggregate),
            &root,
        )
        .expect("canonicalizes");
        let helper = model
            .targets
            .iter()
            .find(|target| target.name == "Helper")
            .expect("the aggregate survives");
        assert!(!helper.native);
        assert_eq!(helper.script.shell_script, "echo helper");
        assert_eq!(helper.groups, Vec::<SyncGroupPlan>::new());
    }

    #[test]
    fn a_dependency_edge_refuses_instead_of_being_dropped() {
        let root = scratch("deps");
        put(&root, "Sources/App/main.swift");
        let target = Target::new(
            "App",
            Product::Application,
            vec!["Sources/App/main.swift".to_owned()],
        )
        .with_dep(hbr_model::Dependency::target("Other"));
        let error = canonicalize(&Project::new("Demo").with_target(target), &root)
            .expect_err("the dependency edge refuses");
        assert!(error.to_string().contains("dependency"), "{error}");
    }

    #[test]
    fn a_classification_disagreement_refuses() {
        let root = scratch("classify");
        // A `.png` claimed as a source: Xcode's folders classify it as a
        // resource; the disagreement cannot be represented.
        put(&root, "Sources/App/picture.png");
        let target = Target::new(
            "App",
            Product::Application,
            vec!["Sources/App/picture.png".to_owned()],
        );
        let error = canonicalize(&Project::new("Demo").with_target(target), &root)
            .expect_err("the disagreement refuses");
        assert!(error.to_string().contains("classifies"), "{error}");
    }

    #[test]
    fn min_os_disagreement_refuses() {
        let root = scratch("minos");
        put(&root, "Sources/App/main.swift");
        let target = Target::new(
            "App",
            Product::Application,
            vec!["Sources/App/main.swift".to_owned()],
        )
        .with_min_os("14.0")
        .with_settings(BTreeMap::from([(
            "MACOSX_DEPLOYMENT_TARGET".to_owned(),
            "13.0".to_owned(),
        )]));
        let error = canonicalize(&Project::new("Demo").with_target(target), &root)
            .expect_err("the disagreement refuses");
        assert!(
            error.to_string().contains("MACOSX_DEPLOYMENT_TARGET"),
            "{error}"
        );
    }
}
