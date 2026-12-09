//! The `.xcscheme` importer and the scheme semantics (HM-38 A2/A4: "A
//! scheme's `BuildAction` orders targets by the dependency graph and honors
//! buildFor flags", "Implicit schemes match Xcode's autocreation rules for
//! the fixtures").
//!
//! Lowering rules (documented decisions, fixture-pinned where behavior is
//! observable):
//!
//! - the root must be `Scheme` and must carry a `BuildAction`
//!   (`HBR-0433`); the actions lower into the typed `hbr-model::Scheme`
//!   records — `BuildAction` entries with their five `buildFor*` flags,
//!   `TestAction` testables/args/env/coverage/sanitizers, `LaunchAction`
//!   runnable/args/env, `ArchiveAction`;
//! - an action element the lowering does not consume (`ProfileAction`,
//!   `AnalyzeAction`, `MacroExpansion` under a known action, …) is
//!   *recorded* in [`SchemeReport::unknown_actions`], never fatal — the
//!   ADR-0017 decision-3 precedent (unknown isa kinds are recorded, not
//!   fatal) applied to scheme actions;
//! - unknown attributes on known elements are tolerated (Xcode writes UI
//!   metadata — debugger identifiers, launch styles — that grows with
//!   every release); a boolean attribute that is present but not YES/NO
//!   fails closed (`HBR-0434`), and so does a missing required element
//!   (a `BuildableReference`) or a missing load-bearing attribute (a
//!   `buildFor*` flag);
//! - non-load-bearing attributes default to Xcode's documented values
//!   (a missing `buildConfiguration` reads `Debug`/`Release` per action,
//!   a missing `isEnabled` reads enabled, a missing `skipped` reads NO);
//! - `xcuserdata` is ignored by default (the scope): only
//!   `xcshareddata/xcschemes/*.xcscheme` imports;
//! - the build plan ([`scheme_build_order`]) resolves the entries for one
//!   action through the flags, closes over the project's target-kind
//!   dependency edges (implicit dependencies build with the scheme even
//!   when their own flag is off), and orders by the graph — dependencies
//!   first (Kahn's algorithm over a sorted ready set, deterministic) —
//!   failing closed on an unknown entry (`HBR-0429`) or a cycle
//!   (`HBR-0430`);
//! - implicit schemes ([`implicit_schemes`]) apply Xcode's autocreation
//!   rules to a lowered project: one scheme per target, named after it,
//!   the single all-flags entry; a unit-test bundle's own scheme tests
//!   the bundle ("Xcode creates a scheme configured to run the unit tests
//!   in that target" — archived Apple `UnitTesting` guide); a test bundle
//!   whose `TEST_HOST` names another target's product is grafted into the
//!   host's `TestAction` (hosted-testables rule, fixture-pinned); an
//!   application gains a `LaunchAction` (runnable = the target); every
//!   target gains an `ArchiveAction` (`Release`). Derived references carry
//!   empty blueprint/container fields — the model `Target` knows neither
//!   the pbxproj id nor the product file name.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_model::{
    ArchiveAction, BuildAction, BuildFor, BuildableRef, CommandLineArgument, DependencyKind,
    EnvironmentVariable, LaunchAction, Product, Project, SanitizerKind, Sanitizers, Scheme,
    SchemeAction, SchemeBuildEntry, Target, TestAction, Testable,
};

use crate::error::{PbxprojError, PbxprojResult};
use crate::xml::{XmlDocumentKind, XmlNode, parse_xml};

/// What the scheme lowering recorded beyond the typed record:
/// unconsumed action elements (recorded, not fatal).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemeReport {
    /// The element names (or `parent/child` paths inside known actions)
    /// the lowering recorded without consuming, sorted.
    pub unknown_actions: BTreeSet<String>,
}

/// Imports one `.xcscheme` document by name.
///
/// # Errors
///
/// [`PbxprojError::SchemeDocumentInvalid`] (`HBR-0433`) for malformed XML,
/// a non-`Scheme` root or a missing `BuildAction`;
/// [`PbxprojError::SchemeObjectInvalid`] (`HBR-0434`) for a broken scheme
/// object (missing reference, bad boolean).
pub fn import_scheme(name: &str, xml: &str) -> PbxprojResult<(Scheme, SchemeReport)> {
    let root = parse_xml(
        xml,
        &format!("{name}.xcscheme"),
        XmlDocumentKind::Scheme,
        &crate::error::ParseLimits::default(),
    )?;
    lower_scheme(name, &root)
}

/// Imports one `.xcscheme` file; the scheme name is the file stem.
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_scheme`], plus a
/// filesystem error mapped through `HBR-0433`.
pub fn import_scheme_file(path: &Path) -> PbxprojResult<(Scheme, SchemeReport)> {
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .ok_or_else(|| PbxprojError::SchemeDocumentInvalid {
            detail: format!("{} does not name an .xcscheme file", path.display()),
        })?;
    let xml =
        std::fs::read_to_string(path).map_err(|error| PbxprojError::SchemeDocumentInvalid {
            detail: format!("{} is unreadable: {error}", path.display()),
        })?;
    import_scheme(&name, &xml)
}

/// Imports every shared scheme of one `.xcodeproj` bundle, sorted by name.
/// `xcuserdata` is ignored by default (the scope): only
/// `xcshareddata/xcschemes/*.xcscheme` files import; other entries in the
/// schemes directory are skipped (stray files are not schemes).
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_scheme`]; a missing
/// schemes directory lowers to an empty list (a project without schemes).
pub fn import_schemes_in(project_dir: &Path) -> PbxprojResult<Vec<(Scheme, SchemeReport)>> {
    let schemes_dir = project_dir.join("xcshareddata").join("xcschemes");
    let mut imported = Vec::new();
    let Ok(entries) = std::fs::read_dir(&schemes_dir) else {
        return Ok(imported);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "xcscheme")
        {
            imported.push(import_scheme_file(&path)?);
        }
    }
    imported.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Ok(imported)
}

/// Lowers one parsed `Scheme` root element into the typed record.
fn lower_scheme(name: &str, root: &XmlNode) -> PbxprojResult<(Scheme, SchemeReport)> {
    let mut report = SchemeReport::default();
    let mut scheme = Scheme {
        name: name.to_owned(),
        version: root.attr("version").map(ToOwned::to_owned),
        last_upgrade_version: root.attr("LastUpgradeVersion").map(ToOwned::to_owned),
        implicit: false,
        build: BuildAction::default(),
        test: None,
        launch: None,
        archive: None,
    };
    let mut build_seen = false;
    for child in &root.children {
        match child.name.as_str() {
            "BuildAction" => {
                build_seen = true;
                scheme.build = lower_build_action(child)?;
            }
            "TestAction" => {
                scheme.test = Some(lower_test_action(child, &mut report)?);
            }
            "LaunchAction" => {
                scheme.launch = Some(lower_launch_action(child, &mut report)?);
            }
            "ArchiveAction" => {
                scheme.archive = Some(lower_archive_action(child)?);
            }
            other => {
                report.unknown_actions.insert(other.to_owned());
            }
        }
    }
    if !build_seen {
        return Err(PbxprojError::SchemeDocumentInvalid {
            detail: "the Scheme carries no BuildAction".to_owned(),
        });
    }
    Ok((scheme, report))
}

/// The `YES`/`NO` contract for Xcode boolean attributes: present but
/// off-grammar fails closed; absent takes the documented default.
fn bool_attr(element: &XmlNode, name: &str, default: bool) -> PbxprojResult<bool> {
    match element.attr(name) {
        Some("YES") => Ok(true),
        Some("NO") => Ok(false),
        Some(other) => Err(PbxprojError::SchemeObjectInvalid {
            detail: format!(
                "attribute {name:?} of element {:?} is {other:?}, expected YES or NO",
                element.name
            ),
        }),
        None => Ok(default),
    }
}

/// The `BuildAction`: entries with their buildFor flags plus the two
/// execution-mode flags (load-bearing: present-but-bad values fail
/// closed, absent values take Xcode's YES defaults).
fn lower_build_action(element: &XmlNode) -> PbxprojResult<BuildAction> {
    let parallelize = bool_attr(element, "parallelizeBuildables", true)?;
    let implicit = bool_attr(element, "buildImplicitDependencies", true)?;
    let entries_element =
        element
            .child("BuildActionEntries")
            .ok_or_else(|| PbxprojError::SchemeObjectInvalid {
                detail: "the BuildAction carries no BuildActionEntries".to_owned(),
            })?;
    let mut entries = Vec::new();
    for entry_element in &entries_element.children {
        if entry_element.name != "BuildActionEntry" {
            return Err(PbxprojError::SchemeObjectInvalid {
                detail: format!(
                    "the BuildActionEntries carry the unknown child {:?}",
                    entry_element.name
                ),
            });
        }
        let mut build_for = BuildFor::default();
        for action in [
            SchemeAction::Testing,
            SchemeAction::Running,
            SchemeAction::Profiling,
            SchemeAction::Archiving,
            SchemeAction::Analyzing,
        ] {
            match entry_element.attr(action.build_for_attr()) {
                Some("YES") => build_for.set(action, true),
                Some("NO") => build_for.set(action, false),
                Some(other) => {
                    return Err(PbxprojError::SchemeObjectInvalid {
                        detail: format!(
                            "attribute {:?} of a BuildActionEntry is {other:?}, expected YES \
                             or NO",
                            action.build_for_attr()
                        ),
                    });
                }
                None => {
                    return Err(PbxprojError::SchemeObjectInvalid {
                        detail: format!(
                            "a BuildActionEntry carries no {:?} attribute",
                            action.build_for_attr()
                        ),
                    });
                }
            }
        }
        let reference_element = entry_element.child("BuildableReference").ok_or_else(|| {
            PbxprojError::SchemeObjectInvalid {
                detail: "a BuildActionEntry carries no BuildableReference".to_owned(),
            }
        })?;
        entries.push(SchemeBuildEntry {
            reference: lower_buildable_reference(reference_element)?,
            build_for,
        });
    }
    Ok(BuildAction {
        entries,
        parallelize_buildables: parallelize,
        build_implicit_dependencies: implicit,
    })
}

/// The `BuildableReference`: all four attributes are required (the record
/// is the scheme's handle on a target; a partial one is broken data).
fn lower_buildable_reference(element: &XmlNode) -> PbxprojResult<BuildableRef> {
    let required = |name: &str| -> PbxprojResult<String> {
        element
            .attr(name)
            .map(ToOwned::to_owned)
            .ok_or_else(|| PbxprojError::SchemeObjectInvalid {
                detail: format!("a BuildableReference carries no {name:?}"),
            })
    };
    let referenced_container = required("ReferencedContainer")?;
    Ok(BuildableRef {
        blueprint: required("BlueprintIdentifier")?,
        buildable_name: required("BuildableName")?,
        blueprint_name: required("BlueprintName")?,
        referenced_container: referenced_container
            .strip_prefix("container:")
            .unwrap_or(&referenced_container)
            .to_owned(),
    })
}

/// The command-line arguments of a Test/Launch action.
fn lower_arguments(element: &XmlNode) -> PbxprojResult<Vec<CommandLineArgument>> {
    let mut arguments = Vec::new();
    if let Some(list) = element.child("CommandLineArguments") {
        for argument_element in &list.children {
            if argument_element.name != "CommandLineArgument" {
                return Err(PbxprojError::SchemeObjectInvalid {
                    detail: format!(
                        "the CommandLineArguments carry the unknown child {:?}",
                        argument_element.name
                    ),
                });
            }
            let Some(argument) = argument_element.attr("argument") else {
                return Err(PbxprojError::SchemeObjectInvalid {
                    detail: "a CommandLineArgument carries no argument".to_owned(),
                });
            };
            arguments.push(CommandLineArgument {
                argument: argument.to_owned(),
                enabled: bool_attr(argument_element, "isEnabled", true)?,
            });
        }
    }
    Ok(arguments)
}

/// The environment variables of a Test/Launch action.
fn lower_environment(element: &XmlNode) -> PbxprojResult<Vec<EnvironmentVariable>> {
    let mut variables = Vec::new();
    if let Some(list) = element.child("EnvironmentVariables") {
        for variable_element in &list.children {
            if variable_element.name != "EnvironmentVariable" {
                return Err(PbxprojError::SchemeObjectInvalid {
                    detail: format!(
                        "the EnvironmentVariables carry the unknown child {:?}",
                        variable_element.name
                    ),
                });
            }
            let Some(key) = variable_element.attr("key") else {
                return Err(PbxprojError::SchemeObjectInvalid {
                    detail: "an EnvironmentVariable carries no key".to_owned(),
                });
            };
            let Some(value) = variable_element.attr("value") else {
                return Err(PbxprojError::SchemeObjectInvalid {
                    detail: "an EnvironmentVariable carries no value".to_owned(),
                });
            };
            variables.push(EnvironmentVariable {
                key: key.to_owned(),
                value: value.to_owned(),
                enabled: bool_attr(variable_element, "isEnabled", true)?,
            });
        }
    }
    Ok(variables)
}

/// The sanitizer toggles of a Test/Launch action (absent reads false —
/// the sanitizer-off default).
fn lower_sanitizers(element: &XmlNode) -> PbxprojResult<Sanitizers> {
    let mut sanitizers = Sanitizers::default();
    sanitizers.set(
        SanitizerKind::Address,
        bool_attr(element, "enableAddressSanitizer", false)?,
    );
    sanitizers.set(
        SanitizerKind::AddressStackUseAfterReturn,
        bool_attr(element, "enableASanStackUseAfterReturn", false)?,
    );
    sanitizers.set(
        SanitizerKind::Thread,
        bool_attr(element, "enableThreadSanitizer", false)?,
    );
    sanitizers.set(
        SanitizerKind::UndefinedBehavior,
        bool_attr(element, "enableUBSanitizer", false)?,
    );
    sanitizers.set(
        SanitizerKind::ZombieObjects,
        bool_attr(element, "enableZombieObjects", false)?,
    );
    Ok(sanitizers)
}

/// Unknown child elements inside a known action land in the report as
/// `parent/child` paths (recorded, not fatal).
fn record_unknown(report: &mut SchemeReport, parent: &XmlNode, child: &XmlNode) {
    report
        .unknown_actions
        .insert(format!("{}/{}", parent.name, child.name));
}

/// The `TestAction` (HM-38 scope: "`TestAction` testables/args/env/coverage/
/// sanitizers").
fn lower_test_action(element: &XmlNode, report: &mut SchemeReport) -> PbxprojResult<TestAction> {
    let mut action = TestAction {
        build_configuration: element
            .attr("buildConfiguration")
            .unwrap_or("Debug")
            .to_owned(),
        coverage: bool_attr(element, "codeCoverageEnabled", false)?,
        should_use_launch_scheme_args_env: bool_attr(
            element,
            "shouldUseLaunchSchemeArgsEnv",
            false,
        )?,
        sanitizers: lower_sanitizers(element)?,
        ..TestAction::default()
    };
    if let Some(testables_element) = element.child("Testables") {
        for testable_element in &testables_element.children {
            if testable_element.name != "TestableReference" {
                record_unknown(report, testables_element, testable_element);
                continue;
            }
            let reference_element =
                testable_element
                    .child("BuildableReference")
                    .ok_or_else(|| PbxprojError::SchemeObjectInvalid {
                        detail: "a TestableReference carries no BuildableReference".to_owned(),
                    })?;
            action.testables.push(Testable {
                reference: lower_buildable_reference(reference_element)?,
                skipped: bool_attr(testable_element, "skipped", false)?,
            });
        }
    }
    action.arguments = lower_arguments(element)?;
    action.environment = lower_environment(element)?;
    for child in &element.children {
        if !matches!(
            child.name.as_str(),
            "Testables" | "CommandLineArguments" | "EnvironmentVariables"
        ) {
            record_unknown(report, element, child);
        }
    }
    Ok(action)
}

/// The `LaunchAction` (HM-38 scope: "`LaunchAction` runnable/args/env").
fn lower_launch_action(
    element: &XmlNode,
    report: &mut SchemeReport,
) -> PbxprojResult<LaunchAction> {
    let mut action = LaunchAction {
        build_configuration: element
            .attr("buildConfiguration")
            .unwrap_or("Debug")
            .to_owned(),
        sanitizers: lower_sanitizers(element)?,
        ..LaunchAction::default()
    };
    for child in &element.children {
        match child.name.as_str() {
            "BuildableProductRunnable" => {
                let reference_element = child.child("BuildableReference").ok_or_else(|| {
                    PbxprojError::SchemeObjectInvalid {
                        detail: "a BuildableProductRunnable carries no BuildableReference"
                            .to_owned(),
                    }
                })?;
                action.runnable = Some(lower_buildable_reference(reference_element)?);
            }
            "MacroExpansion" => {
                let reference_element = child.child("BuildableReference").ok_or_else(|| {
                    PbxprojError::SchemeObjectInvalid {
                        detail: "a MacroExpansion carries no BuildableReference".to_owned(),
                    }
                })?;
                action.macro_expansion = Some(lower_buildable_reference(reference_element)?);
            }
            "CommandLineArguments" | "EnvironmentVariables" => {}
            _ => record_unknown(report, element, child),
        }
    }
    action.arguments = lower_arguments(element)?;
    action.environment = lower_environment(element)?;
    Ok(action)
}

/// The `ArchiveAction` (HM-38 scope: "`ArchiveAction`").
fn lower_archive_action(element: &XmlNode) -> PbxprojResult<ArchiveAction> {
    Ok(ArchiveAction {
        build_configuration: element
            .attr("buildConfiguration")
            .unwrap_or("Release")
            .to_owned(),
        reveal_archive_in_organizer: bool_attr(element, "revealArchiveInOrganizer", true)?,
        custom_archive_name: element.attr("customArchiveName").map(ToOwned::to_owned),
    })
}

/// Orders one action's build plan by the project's dependency graph (HM-38
/// A2). The entries passing `action`'s `buildFor` flag resolve against the
/// project's targets; the closure over target-kind dependency edges joins
/// the plan (implicit dependencies build even when their own flag is
/// off); Kahn's algorithm over a sorted ready set orders dependencies
/// first, deterministically.
///
/// # Errors
///
/// [`PbxprojError::SchemeEntryUnknown`] (`HBR-0429`) when an entry (or a
/// closure edge) names no target of the project;
/// [`PbxprojError::SchemeOrderCycle`] (`HBR-0430`) when the closure
/// carries a cycle (the never-resolved targets name it).
///
/// # Panics
///
/// Never in practice: the closure walk resolves every member before the
/// topological sort consumes it, so the sort's `expect` — the closure
/// members resolve — is unreachable by construction (the walk refuses a
/// closure member that names no target).
pub fn scheme_build_order<'p>(
    scheme: &Scheme,
    action: SchemeAction,
    project: &'p Project,
) -> PbxprojResult<Vec<&'p Target>> {
    let mut wanted: Vec<&'p str> = Vec::new();
    for reference in scheme.targets_for(action) {
        let Some(target) = project.target(&reference.blueprint_name) else {
            return Err(PbxprojError::SchemeEntryUnknown {
                detail: format!(
                    "the scheme {:?} names the entry {:?}, which is no target of the project \
                     {:?}",
                    scheme.name, reference.blueprint_name, project.name
                ),
            });
        };
        wanted.push(target.name.as_str());
    }

    // The transitive target-kind closure (each member's own flag is
    // irrelevant: an implicit dependency builds with the scheme).
    let mut closure: BTreeSet<&'p str> = BTreeSet::new();
    let mut queue: Vec<&'p str> = wanted;
    while let Some(name) = queue.pop() {
        if !closure.insert(name) {
            continue;
        }
        let Some(target) = project.target(name) else {
            return Err(PbxprojError::SchemeEntryUnknown {
                detail: format!(
                    "the closure of scheme {:?} reaches {name:?} through a dependency edge, \
                     which is no target of the project {:?}",
                    scheme.name, project.name
                ),
            });
        };
        for dep in &target.deps {
            if dep.kind == DependencyKind::Target {
                queue.push(dep.name.as_str());
            }
        }
    }

    // Kahn's algorithm with a sorted ready set (deterministic order).
    let mut deps_left: BTreeMap<&'p str, BTreeSet<&'p str>> = BTreeMap::new();
    let mut dependents: BTreeMap<&'p str, Vec<&'p str>> = BTreeMap::new();
    for name in &closure {
        let target = project
            .target(name)
            .expect("closure members resolve (checked above)");
        let mut direct = BTreeSet::new();
        for dep in &target.deps {
            if dep.kind == DependencyKind::Target && closure.contains(dep.name.as_str()) {
                direct.insert(dep.name.as_str());
                dependents
                    .entry(dep.name.as_str())
                    .or_default()
                    .push(target.name.as_str());
            }
        }
        deps_left.insert(name, direct);
    }
    let mut ready: Vec<&'p str> = closure
        .iter()
        .copied()
        .filter(|name| {
            deps_left
                .get(name)
                .is_some_and(std::collections::BTreeSet::is_empty)
        })
        .collect();
    // Descending sort + pop(): the smallest name first (deterministic).
    ready.sort_unstable_by(|a, b| b.cmp(a));
    let mut ordered: Vec<&'p Target> = Vec::with_capacity(closure.len());
    while let Some(name) = ready.pop() {
        if let Some(target) = project.target(name) {
            ordered.push(target);
        }
        for dependent in dependents.get(name).into_iter().flatten() {
            if let Some(direct) = deps_left.get_mut(dependent) {
                direct.remove(name);
                if direct.is_empty() && !ordered.iter().any(|target| target.name == *dependent) {
                    ready.push(dependent);
                    ready.sort_unstable_by(|a, b| b.cmp(a));
                }
            }
        }
    }
    if ordered.len() != closure.len() {
        let stuck: Vec<&str> = closure
            .iter()
            .copied()
            .filter(|name| !ordered.iter().any(|target| target.name == *name))
            .collect();
        return Err(PbxprojError::SchemeOrderCycle {
            detail: format!(
                "the targets {stuck:?} never resolve in the build plan of scheme {:?} (a \
                 dependency cycle)",
                scheme.name
            ),
        });
    }
    Ok(ordered)
}

/// Derives Xcode's autocreation (implicit) schemes for a lowered project
/// (HM-38 A4). The rules, each fixture-pinned or web-evidenced:
///
/// 1. one scheme per target, named after the target ("When you add a
///    target to your project, you'll automatically be given a scheme for
///    that target"), with a single `BuildAction` entry carrying all five
///    buildFor flags;
/// 2. a unit-test bundle's own scheme tests the bundle (the archived
///    Apple `UnitTesting` guide's autocreation statement);
/// 3. a test bundle whose `TEST_HOST` setting names another target's
///    product (the `.app` segment of the `TEST_HOST` path) lands as a
///    testable of the host's scheme — the hosted-testables rule; a
///    test bundle without `TEST_HOST` never appears in another scheme;
/// 4. an application gains a `LaunchAction` running itself; nothing else
///    gains a runnable;
/// 5. every target gains an `ArchiveAction` with the `Release`
///    configuration.
///
/// The schemes return sorted by name (deterministic); `implicit` is true
/// on every derived record.
#[must_use]
pub fn implicit_schemes(project: &Project) -> Vec<Scheme> {
    // The hosted-testables map: host target name -> sorted test bundles.
    let mut hosted: BTreeMap<&str, Vec<&Target>> = BTreeMap::new();
    let mut self_testing: BTreeSet<&str> = BTreeSet::new();
    for target in &project.targets {
        if target.product != Product::TestBundle {
            continue;
        }
        self_testing.insert(target.name.as_str());
        if let Some(host) = test_host_name(target) {
            hosted.entry(host).or_default().push(target);
        }
    }
    for testables in hosted.values_mut() {
        testables.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let mut schemes = Vec::new();
    for target in &project.targets {
        let reference = BuildableRef {
            blueprint: String::new(),
            buildable_name: String::new(),
            blueprint_name: target.name.clone(),
            referenced_container: String::new(),
        };
        let entry = SchemeBuildEntry {
            reference: reference.clone(),
            build_for: BuildFor::all(),
        };
        let testables = hosted
            .get(target.name.as_str())
            .cloned()
            .unwrap_or_default();
        let is_self_testing = self_testing.contains(target.name.as_str());
        let test = if is_self_testing || !testables.is_empty() {
            let mut test = TestAction {
                build_configuration: "Debug".to_owned(),
                ..TestAction::default()
            };
            if is_self_testing {
                test.testables.push(Testable {
                    reference: reference.clone(),
                    skipped: false,
                });
            }
            for testable in testables {
                test.testables.push(Testable {
                    reference: BuildableRef {
                        blueprint: String::new(),
                        buildable_name: String::new(),
                        blueprint_name: testable.name.clone(),
                        referenced_container: String::new(),
                    },
                    skipped: false,
                });
            }
            Some(test)
        } else {
            None
        };
        let launch = if target.product == Product::Application {
            Some(LaunchAction {
                build_configuration: "Debug".to_owned(),
                runnable: Some(reference.clone()),
                ..LaunchAction::default()
            })
        } else {
            None
        };
        schemes.push(Scheme {
            name: target.name.clone(),
            version: None,
            last_upgrade_version: None,
            implicit: true,
            build: BuildAction {
                entries: vec![entry],
                parallelize_buildables: true,
                build_implicit_dependencies: true,
            },
            test,
            launch,
            archive: Some(ArchiveAction {
                build_configuration: "Release".to_owned(),
                reveal_archive_in_organizer: true,
                custom_archive_name: None,
            }),
        });
    }
    schemes.sort_by(|a, b| a.name.cmp(&b.name));
    schemes
}

/// The host product name of a test bundle's `TEST_HOST` setting: the path
/// segment ending in `.app` with the extension stripped
/// (`$(BUILT_PRODUCTS_DIR)/App.app/Contents/MacOS/App` names `App`).
fn test_host_name(target: &Target) -> Option<&str> {
    let test_host = target.settings.get("TEST_HOST")?;
    test_host
        .split('/')
        .find(|segment| {
            segment.len() >= 4 && segment[segment.len() - 4..].eq_ignore_ascii_case(".app")
        })
        .map(|segment| &segment[..segment.len() - 4])
}
