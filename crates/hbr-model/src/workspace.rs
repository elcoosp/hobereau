//! The [`Workspace`]: the root of the canonical IR (HM-18 scope:
//! "Workspace, Project, Target {…}"), with the plan's validation
//! (dependency cycles, duplicate names, missing sources) and the
//! deterministic, schema-versioned JSON dump (HM-18 A3/A4).
//!
//! The dump sorts every name-keyed collection (projects, targets) so two
//! runs — and two checkout roots — render identical bytes; order-sensitive
//! collections (sources, resources, headers, deps, phases) keep importer
//! order because the order is semantic. The dump never contains absolute
//! paths (A.6: nothing keyed or dumped may).

use std::collections::{BTreeMap, BTreeSet};

use crate::dependency::DependencyKind;
use crate::error::{ModelError, ModelResult};
use crate::phase::PhasePayload;
use crate::platform::Platform;
use crate::product::Product;
use crate::project::Project;
use crate::provenance::ImportProvenance;
use crate::scheme::Scheme;
use crate::target::{BuildPhase, Target};

/// The dump's schema version (HM-18 A3: "`schema_version`"). Additive field
/// changes bump the minor segment; any breaking shape change is a new
/// major and a docs milestone.
pub const WORKSPACE_SCHEMA: &str = "hbr-model-workspace/v1";

/// The root of the canonical IR: one or more named projects and their
/// targets, plus the validation and dump contracts. HM-38 adds the
/// workspace's schemes (lowered `.xcscheme` documents or the implicit
/// autocreation output) as an additive collection that appears in the
/// dump only when non-empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workspace {
    /// The projects of the workspace, in lowering order (dumps sort by
    /// name).
    pub projects: Vec<Project>,
    /// The workspace's schemes, in lowering order (dumps sort by name)
    /// (HM-38).
    pub schemes: Vec<Scheme>,
}

impl Workspace {
    /// An empty workspace.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one project.
    #[must_use]
    pub fn with_project(mut self, project: Project) -> Self {
        self.projects.push(project);
        self
    }

    /// Appends one scheme (HM-38).
    #[must_use]
    pub fn with_scheme(mut self, scheme: Scheme) -> Self {
        self.schemes.push(scheme);
        self
    }

    /// Validates the workspace against the HM-18 invariants:
    ///
    /// 1. project names are unique across the workspace (`HBR-0410`);
    /// 2. target names are unique within their project (`HBR-0410`);
    /// 3. every target has at least one source (`HBR-0411`);
    /// 4. every [`DependencyKind::Target`] edge names a target of the same
    ///    project (`HBR-0412`);
    /// 5. the target graph is acyclic, and a cycle is reported with its
    ///    path (`HBR-0409`, HM-18 A4).
    ///
    /// # Errors
    ///
    /// The first violated invariant in the order above, as its registered
    /// [`ModelError`].
    pub fn validate(&self) -> ModelResult<()> {
        let mut seen_projects = BTreeSet::new();
        for project in &self.projects {
            if !seen_projects.insert(&project.name) {
                return Err(ModelError::DuplicateName {
                    detail: format!("project {:?} appears twice in the workspace", project.name),
                });
            }
            let mut seen_targets = BTreeSet::new();
            for target in &project.targets {
                if !seen_targets.insert(&target.name) {
                    return Err(ModelError::DuplicateName {
                        detail: format!(
                            "target {:?} appears twice in project {:?}",
                            target.name, project.name
                        ),
                    });
                }
                // HM-36: aggregate targets batch dependency edges and carry
                // no sources of their own; the invariant applies to targets
                // that build a product. HM-55: an `XCFramework` product is
                // a prebuilt binary target (consumed, not rebuilt), which
                // carries no source tree by construction.
                if target.product != Product::Aggregate
                    && target.product != Product::XCFramework
                    && target.sources.is_empty()
                {
                    return Err(ModelError::SourcesMissing {
                        target: target.name.clone(),
                    });
                }
                for dep in &target.deps {
                    if dep.kind == DependencyKind::Target && project.target(&dep.name).is_none() {
                        return Err(ModelError::DependencyUnknown {
                            target: target.name.clone(),
                            dependency: dep.name.clone(),
                        });
                    }
                }
            }
            Self::check_acyclic(project)?;
        }
        Ok(())
    }

    /// DFS cycle detection over the `Target`-kind edges of one project;
    /// the error carries the cycle path (`App -> Lib -> Tool -> App`).
    fn check_acyclic(project: &Project) -> ModelResult<()> {
        let mut marks: BTreeMap<&str, Mark> = BTreeMap::new();
        let mut stack: Vec<&str> = Vec::new();
        for target in &project.targets {
            visit(&target.name, project, &mut marks, &mut stack)?;
        }
        Ok(())
    }

    /// The deterministic JSON dump (HM-18 A3): `schema_version` first,
    /// projects and targets sorted by name, everything else in importer
    /// order. Rendered with `serde_json`'s two-space pretty printer, so
    /// the bytes are golden-stable across runs and checkout roots.
    ///
    /// # Panics
    ///
    /// Never in practice: the value is built from plain strings and
    /// numbers; serialization failure would be a `serde_json` defect.
    #[must_use]
    pub fn dump_json(&self) -> String {
        let value = self.dump_value();
        serde_json::to_string_pretty(&value).expect("workspace dump cannot fail to serialize")
    }

    /// The dump as a `serde_json::Value` (the golden test and future
    /// `--json` consumers reuse it). The `schemes` field appears only when
    /// the workspace carries schemes — the additive-schema rule a workspace
    /// without one dumps byte-identically to the pre-HM-38 shape.
    #[must_use]
    pub fn dump_value(&self) -> serde_json::Value {
        let mut projects: Vec<&Project> = self.projects.iter().collect();
        projects.sort_by(|a, b| a.name.cmp(&b.name));
        let mut value = serde_json::json!({
            "schema_version": WORKSPACE_SCHEMA,
            "projects": projects.iter().map(|project| {
                let mut targets: Vec<&Target> = project.targets.iter().collect();
                targets.sort_by(|a, b| a.name.cmp(&b.name));
                serde_json::json!({
                    "name": project.name,
                    "settings": project.settings,
                    "provenance": provenance_json(project.provenance.as_ref()),
                    "targets": targets.iter().map(|target| target_json(target)).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        });
        if !self.schemes.is_empty() {
            let mut schemes: Vec<&Scheme> = self.schemes.iter().collect();
            schemes.sort_by(|a, b| a.name.cmp(&b.name));
            value["schemes"] = schemes
                .iter()
                .map(|scheme| scheme_json(scheme))
                .collect::<Vec<_>>()
                .into();
        }
        value
    }
}

/// Renders one target as plain JSON: the ordered collections keep importer
/// order, the phase payloads render through [`phase_json`], and the
/// `build_rules` field appears only when the target carries rules (the
/// additive-schema rule: a target without rules dumps exactly as it did
/// before HM-37).
fn target_json(target: &Target) -> serde_json::Value {
    let mut value = serde_json::json!({
        "name": target.name,
        "product": target.product.to_string(),
        "platforms": target.platforms.iter().map(Platform::to_string).collect::<Vec<_>>(),
        "min_os": target.min_os,
        "sources": target.sources,
        "resources": target.resources,
        "headers": target.headers,
        "deps": target.deps.iter().map(|dep| serde_json::json!({
            "name": dep.name,
            "kind": dep.kind.to_string(),
        })).collect::<Vec<_>>(),
        "settings": target.settings,
        "phases": target.phases.iter().map(phase_json).collect::<Vec<_>>(),
        "provenance": provenance_json(target.provenance.as_ref()),
    });
    if !target.build_rules.is_empty() {
        value["build_rules"] = target
            .build_rules
            .iter()
            .map(rule_json)
            .collect::<Vec<_>>()
            .into();
    }
    value
}

/// The DFS node state for [`visit`].
enum Mark {
    /// The node is on the current DFS path.
    InProgress,
    /// The node and everything below it is cycle-free.
    Done,
}

/// The iterative DFS worker of [`Workspace::check_acyclic`].
fn visit<'a>(
    name: &'a str,
    project: &'a Project,
    marks: &mut BTreeMap<&'a str, Mark>,
    stack: &mut Vec<&'a str>,
) -> ModelResult<()> {
    match marks.get(name) {
        Some(Mark::Done) => return Ok(()),
        Some(Mark::InProgress) => {
            let start = stack
                .iter()
                .position(|entry| *entry == name)
                .unwrap_or_default();
            let mut path: Vec<String> = stack[start..].iter().map(ToString::to_string).collect();
            path.push(name.to_owned());
            return Err(ModelError::DependencyCycle {
                path: path.join(" -> "),
            });
        }
        None => {}
    }
    marks.insert(name, Mark::InProgress);
    stack.push(name);
    if let Some(target) = project.target(name) {
        for dep in &target.deps {
            if dep.kind == DependencyKind::Target && project.target(&dep.name).is_some() {
                visit(&dep.name, project, marks, stack)?;
            }
        }
    }
    stack.pop();
    marks.insert(name, Mark::Done);
    Ok(())
}

/// Renders provenance as plain JSON (importer name, optional source, the
/// sorted spans).
fn provenance_json(provenance: Option<&ImportProvenance>) -> serde_json::Value {
    let Some(provenance) = provenance else {
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "importer": provenance.importer_name(),
        "source": provenance.source,
        "spans": provenance
            .spans
            .iter()
            .map(|(field, span)| (
                field.clone(),
                serde_json::json!({"offset": span.offset, "length": span.length})
            ))
            .collect::<BTreeMap<String, serde_json::Value>>(),
    })
}

/// Renders one ordered build phase: the kind and inputs first, then the
/// HM-37 payload detail — per-file settings, a copy destination or the
/// typed script record — as additive fields that appear only when the
/// payload carries them (the `Plain` phases render exactly as before).
fn phase_json(phase: &BuildPhase) -> serde_json::Value {
    let mut value = serde_json::json!({
        "kind": phase.kind.to_string(),
        "inputs": phase.inputs,
    });
    match &phase.payload {
        PhasePayload::Plain => {}
        PhasePayload::Files(files) => {
            value["files"] = serde_json::Value::Object(
                files
                    .iter()
                    .map(|(path, settings)| {
                        (
                            path.clone(),
                            serde_json::json!({
                                "compiler_flags": settings.compiler_flags,
                                "attributes": settings.attributes,
                            }),
                        )
                    })
                    .collect(),
            );
        }
        PhasePayload::Copy(destination) => {
            value["destination"] = serde_json::json!({
                "token": destination.token.as_str(),
                "subpath": destination.subpath,
            });
        }
        PhasePayload::Script(script) => {
            value["script"] = serde_json::json!({
                "name": script.name,
                "shell_script": script.shell_script,
                "input_paths": script.input_paths,
                "output_paths": script.output_paths,
                "input_file_lists": script.input_file_lists,
                "output_file_lists": script.output_file_lists,
                "run_only_for_deployment_postprocessing":
                    script.run_only_for_deployment_postprocessing,
                "trusted": script.trusted,
            });
        }
    }
    value
}

/// Renders one scheme as plain JSON (HM-38): identity and the implicit
/// flag first, then the typed actions. Optional fields appear only when
/// present; the empty-string blueprint/container fields of derived
/// (implicit) references render as `""`.
fn scheme_json(scheme: &Scheme) -> serde_json::Value {
    let mut value = serde_json::json!({
        "name": scheme.name,
        "version": scheme.version,
        "last_upgrade_version": scheme.last_upgrade_version,
        "implicit": scheme.implicit,
        "build": {
            "parallelize_buildables": scheme.build.parallelize_buildables,
            "build_implicit_dependencies": scheme.build.build_implicit_dependencies,
            "entries": scheme.build.entries.iter().map(|entry| serde_json::json!({
                "reference": buildable_ref_json(&entry.reference),
                "build_for": {
                    "testing": entry.build_for.allows(crate::scheme::SchemeAction::Testing),
                    "running": entry.build_for.allows(crate::scheme::SchemeAction::Running),
                    "profiling": entry.build_for.allows(crate::scheme::SchemeAction::Profiling),
                    "archiving": entry.build_for.allows(crate::scheme::SchemeAction::Archiving),
                    "analyzing": entry.build_for.allows(crate::scheme::SchemeAction::Analyzing),
                },
            })).collect::<Vec<_>>(),
        },
    });
    if let Some(test) = &scheme.test {
        value["test"] = serde_json::json!({
            "build_configuration": test.build_configuration,
            "testables": test.testables.iter().map(|testable| serde_json::json!({
                "reference": buildable_ref_json(&testable.reference),
                "skipped": testable.skipped,
            })).collect::<Vec<_>>(),
            "arguments": arguments_json(&test.arguments),
            "environment": environment_json(&test.environment),
            "coverage": test.coverage,
            "should_use_launch_scheme_args_env": test.should_use_launch_scheme_args_env,
            "sanitizers": sanitizers_json(test.sanitizers),
        });
    }
    if let Some(launch) = &scheme.launch {
        value["launch"] = serde_json::json!({
            "build_configuration": launch.build_configuration,
            "runnable": launch.runnable.as_ref().map(buildable_ref_json),
            "macro_expansion": launch.macro_expansion.as_ref().map(buildable_ref_json),
            "arguments": arguments_json(&launch.arguments),
            "environment": environment_json(&launch.environment),
            "sanitizers": sanitizers_json(launch.sanitizers),
        });
    }
    if let Some(archive) = &scheme.archive {
        value["archive"] = serde_json::json!({
            "build_configuration": archive.build_configuration,
            "reveal_archive_in_organizer": archive.reveal_archive_in_organizer,
            "custom_archive_name": archive.custom_archive_name,
        });
    }
    value
}

/// Renders one buildable reference as plain JSON.
fn buildable_ref_json(reference: &crate::scheme::BuildableRef) -> serde_json::Value {
    serde_json::json!({
        "blueprint": reference.blueprint,
        "buildable_name": reference.buildable_name,
        "blueprint_name": reference.blueprint_name,
        "referenced_container": reference.referenced_container,
    })
}

/// Renders command-line arguments as plain JSON.
fn arguments_json(arguments: &[crate::scheme::CommandLineArgument]) -> serde_json::Value {
    serde_json::json!(
        arguments
            .iter()
            .map(|argument| serde_json::json!({
                "argument": argument.argument,
                "enabled": argument.enabled,
            }))
            .collect::<Vec<_>>()
    )
}

/// Renders environment variables as plain JSON.
fn environment_json(environment: &[crate::scheme::EnvironmentVariable]) -> serde_json::Value {
    serde_json::json!(
        environment
            .iter()
            .map(|variable| serde_json::json!({
                "key": variable.key,
                "value": variable.value,
                "enabled": variable.enabled,
            }))
            .collect::<Vec<_>>()
    )
}

/// Renders sanitizer toggles as plain JSON.
fn sanitizers_json(sanitizers: crate::scheme::Sanitizers) -> serde_json::Value {
    use crate::scheme::SanitizerKind;
    serde_json::json!({
        "address": sanitizers.enabled(SanitizerKind::Address),
        "address_stack_use_after_return": sanitizers
            .enabled(SanitizerKind::AddressStackUseAfterReturn),
        "thread": sanitizers.enabled(SanitizerKind::Thread),
        "undefined_behavior": sanitizers.enabled(SanitizerKind::UndefinedBehavior),
        "zombie_objects": sanitizers.enabled(SanitizerKind::ZombieObjects),
    })
}

/// Renders one build rule as plain JSON (the typed record, trusted state
/// included).
fn rule_json(rule: &crate::phase::ScriptRule) -> serde_json::Value {
    serde_json::json!({
        "name": rule.name,
        "compiler_spec": rule.compiler_spec,
        "file_type": rule.file_type,
        "file_patterns": rule.file_patterns,
        "script": rule.script,
        "input_files": rule.input_files,
        "output_files": rule.output_files,
        "trusted": rule.trusted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_diag::Code;

    use crate::dependency::Dependency;
    use crate::product::Product;

    #[test]
    fn empty_workspace_validates_and_dumps_the_schema_version() {
        let workspace = Workspace::new();
        assert!(workspace.validate().is_ok());
        let dump = workspace.dump_json();
        assert!(dump.contains(WORKSPACE_SCHEMA));
    }

    #[test]
    fn a_self_cycle_is_reported_with_its_path() {
        let workspace = Workspace::new().with_project(
            Project::new("P").with_target(
                Target::new("A", Product::Application, vec!["a.swift".to_owned()])
                    .with_dep(Dependency::target("A")),
            ),
        );
        let error = workspace.validate().expect_err("a self edge is a cycle");
        assert_eq!(error.diagnostic().code(), Code::new(409));
        assert!(error.to_string().contains("A -> A"), "{error}");
    }

    #[test]
    fn a_binary_xcframework_target_validates_without_sources() {
        let workspace = Workspace::new().with_project(Project::new("P").with_target(Target::new(
            "Sparkle",
            Product::XCFramework,
            Vec::new(),
        )));
        assert!(
            workspace.validate().is_ok(),
            "a prebuilt binary target carries no sources by construction"
        );
    }
}
