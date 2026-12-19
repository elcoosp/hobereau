//! The generator (HM-110): the canonical model into a deterministic,
//! objectVersion-77 `.xcodeproj` — the `project.pbxproj` text, one
//! shared scheme per native target and the `generate-report-v1`
//! document.
//!
//! Every byte is a function of the canonical model: the objects render
//! in id order with a fixed per-isa field order, the strings escape
//! through the same escape set the real parser decodes
//! (`hbr_pbxproj::decode_string`), and the synchronized folders ride the
//! plan the canonical model derived from the real
//! `hbr_pbxproj::sync::enumerate` run.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::canonical::{
    DEFAULT_INVOCATION, EXTERNAL_BUILD_TARGET, Normalizations, canonicalize_with,
};
use crate::error::{XcodegenError, XcodegenResult};
use crate::ids::IdAllocator;

/// The object version every generated document carries (the
/// synchronized-folder matrix the real lowering maps, 46..=77).
pub const OBJECT_VERSION: u32 = 77;

/// Knobs of one generation run. The invocation is part of the canonical
/// shape (the script phases carry it), so a non-default invocation
/// regenerates documents whose script text names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerateOptions {
    /// The `hobereau` invocation the script phases run (`exec … --target
    /// <name>`; the external build target runs it bare).
    pub hobereau_invocation: String,
}

impl Default for GenerateOptions {
    fn default() -> Self {
        GenerateOptions {
            hobereau_invocation: DEFAULT_INVOCATION.to_owned(),
        }
    }
}

/// One generated target's report row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TargetReport {
    /// The target name.
    pub name: String,
    /// The deterministic object id.
    pub id: String,
    /// The product, rendered (`Application`, `Aggregate`, …).
    pub product: String,
    /// `PBXNativeTarget` (a registered productType) or the external
    /// build target's `PBXAggregateTarget`.
    pub native: bool,
    /// The synchronized folders with their ids and exceptions.
    pub groups: Vec<GroupReport>,
}

/// One synchronized folder's report row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GroupReport {
    /// The folder's repo-relative path.
    pub path: String,
    /// The deterministic object id.
    pub id: String,
    /// The membership exceptions (group-relative), sorted.
    pub exceptions: Vec<String>,
}

/// The `generate-report-v1` document.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GenerateReport {
    /// The schema tag.
    pub schema: String,
    /// The project name.
    pub project: String,
    /// The object version (77).
    pub object_version: u32,
    /// The project directory name (`Demo.xcodeproj`).
    pub project_dir: String,
    /// One row per target (the external build target included).
    pub targets: Vec<TargetReport>,
    /// The shared scheme names, sorted.
    pub schemes: Vec<String>,
    /// What canonicalization normalized.
    pub normalizations: Normalizations,
}

/// The generated project: the pbxproj text, the schemes and the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedProject {
    /// The project directory name (`Demo.xcodeproj`).
    pub project_dir_name: String,
    /// The rendered `project.pbxproj` text.
    pub pbxproj: String,
    /// One `(scheme name, xcscheme xml)` per native target, sorted.
    pub schemes: Vec<(String, String)>,
    /// The `generate-report-v1` document.
    pub report: GenerateReport,
}

impl GeneratedProject {
    /// Lowers the generated text through the REAL import stack (the A1
    /// round-trip oracle): `import_project_report` with the project root
    /// the synchronized folders enumerate against.
    ///
    /// # Errors
    ///
    /// The real [`hbr_pbxproj::PbxprojError`] variants — a generated
    /// document that fails to lower is a generator bug to report.
    pub fn round_trip(&self, root: &Path) -> hbr_pbxproj::PbxprojResult<hbr_model::Project> {
        let (project, _) = hbr_pbxproj::import_project_report(&self.pbxproj, Some(root))?;
        Ok(project)
    }

    /// The files one `write` lands, absolute paths, sorted.
    #[must_use]
    pub fn file_paths(&self, root: &Path) -> Vec<PathBuf> {
        let mut paths = vec![root.join(&self.project_dir_name).join("project.pbxproj")];
        for (name, _) in &self.schemes {
            paths.push(
                root.join(&self.project_dir_name)
                    .join("xcshareddata/xcschemes")
                    .join(format!("{name}.xcscheme")),
            );
        }
        paths
    }

    /// The fresh bytes of one generated file (the pbxproj or the named
    /// scheme).
    fn file_bytes(&self, path: &Path) -> Vec<u8> {
        if path.extension().and_then(|ext| ext.to_str()) == Some("xcscheme") {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            self.schemes
                .iter()
                .find(|(scheme, _)| scheme == name)
                .map(|(_, xml)| xml.clone())
                .unwrap_or_default()
                .into_bytes()
        } else {
            self.pbxproj.clone().into_bytes()
        }
    }

    /// Writes the project through the real atomic seam
    /// (`hbr_fs::write_atomic`): `Demo.xcodeproj/project.pbxproj` plus
    /// one shared scheme per native target. Returns the written paths
    /// (absolute), in the sorted [`GeneratedProject::file_paths`] order.
    ///
    /// # Errors
    ///
    /// The [`std::io::Error`] of a failed directory creation or atomic
    /// write (the underlying `FsError` renders into it).
    pub fn write(&self, root: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut written = Vec::new();
        for path in self.file_paths(root) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let bytes = self.file_bytes(&path);
            hbr_fs::write_atomic(&path, &bytes).map_err(std::io::Error::other)?;
            written.push(path);
        }
        Ok(written)
    }

    /// The repo-relative files whose on-disk bytes differ from this
    /// generation (the `--check` drift list; missing files drift).
    ///
    /// # Errors
    ///
    /// The [`std::io::Error`] of an unreadable on-disk project file.
    ///
    /// # Panics
    ///
    /// Never: the fresh bytes are this generation's own UTF-8 text, so
    /// the decode cannot fail (the `expect` documents that invariant).
    pub fn drifted_files(&self, root: &Path) -> std::io::Result<Vec<String>> {
        let mut drifted = Vec::new();
        for path in self.file_paths(root) {
            let fresh =
                String::from_utf8(self.file_bytes(&path)).expect("the generated bytes are UTF-8");
            let on_disk = std::fs::read_to_string(&path)?;
            if on_disk != fresh {
                let rel = match path.strip_prefix(root) {
                    Ok(rest) => rest.to_string_lossy().into_owned(),
                    Err(_) => path.to_string_lossy().into_owned(),
                };
                drifted.push(rel);
            }
        }
        Ok(drifted)
    }
}

/// Generates the `.xcodeproj` documents for one project model.
///
/// # Errors
///
/// [`XcodegenError::ShapeRefused`] (`HBR-2501`) when the model is not in
/// the generateable shape, or [`XcodegenError::IdentityCollision`]
/// (`HBR-2504`) when two objects claim one id.
pub fn generate_project(
    project: &hbr_model::Project,
    root: &Path,
    options: &GenerateOptions,
) -> XcodegenResult<GeneratedProject> {
    let model = canonicalize_with(project, root, &options.hobereau_invocation)?;
    let mut ids = IdAllocator::new();

    let project_id = ids.assign(&format!("PBXProject|{}", model.name))?;
    let main_group_id = ids.assign(&format!("PBXGroup|main|{}", model.name))?;
    let project_config_list_id =
        ids.assign(&format!("XCConfigurationList|project|{}", model.name))?;

    let mut objects: BTreeMap<String, Vec<Field>> = BTreeMap::new();

    // The project-level configuration list and its two configurations.
    emit_config_list(
        &mut objects,
        &mut ids,
        &project_config_list_id,
        &model.settings,
        None,
    )?;

    // The main group's children: every synchronized folder (the
    // navigator shows the real directories) plus every native target.
    let mut group_children: Vec<(String, String)> = Vec::new();
    let mut target_ids: Vec<(String, String, hbr_model::Product, bool)> = Vec::new();
    let mut target_rows: Vec<(String, String, crate::canonical::CanonicalTarget)> = Vec::new();

    for target in &model.targets {
        let target_id = emit_target(&mut objects, &mut ids, &mut group_children, target)?;
        target_ids.push((
            target_id.clone(),
            target.name.clone(),
            target.product,
            target.native,
        ));
        target_rows.push((target.name.clone(), target_id, target.clone()));
    }

    objects.insert(
        main_group_id.clone(),
        vec![
            Field::atom("isa", "PBXGroup"),
            Field::ids("children", group_children),
            Field::Str(String::from("name"), model.name.clone()),
            Field::Str(String::from("sourceTree"), String::from("<group>")),
        ],
    );

    objects.insert(
        project_id.clone(),
        vec![
            Field::atom("isa", "PBXProject"),
            Field::id(
                "buildConfigurationList",
                &project_config_list_id,
                "XCConfigurationList",
            ),
            Field::atom("developmentRegion", "en"),
            Field::atom("hasScannedForEncodings", "0"),
            Field::StrList(
                String::from("knownRegions"),
                vec![String::from("en"), String::from("Base")],
            ),
            Field::id("mainGroup", &main_group_id, "PBXGroup"),
            Field::Str(String::from("name"), model.name.clone()),
            Field::Str(String::from("projectDirPath"), String::new()),
            Field::Str(String::from("projectRoot"), String::new()),
            Field::ids(
                "targets",
                target_ids
                    .iter()
                    .map(|(id, _, _, native)| {
                        let isa = if *native {
                            String::from("PBXNativeTarget")
                        } else {
                            String::from("PBXAggregateTarget")
                        };
                        (id.clone(), isa)
                    })
                    .collect(),
            ),
        ],
    );

    let pbxproj = render_pbxproj(OBJECT_VERSION, &project_id, &objects);

    // One shared scheme per native target, sorted by scheme name.
    let mut schemes = Vec::new();
    for (id, name, product, native) in &target_ids {
        if !native {
            continue;
        }
        let extension = hbr_model::spec(*product)
            .and_then(|spec| spec.extension)
            .unwrap_or("");
        let buildable_name = if extension.is_empty() {
            name.clone()
        } else {
            format!("{name}.{extension}")
        };
        let xml = render_scheme(name, id, &buildable_name, &model.name, &target_ids);
        schemes.push((name.clone(), xml));
    }
    schemes.sort_by(|left, right| left.0.cmp(&right.0));

    let report = GenerateReport {
        schema: String::from("generate-report-v1"),
        project: model.name.clone(),
        object_version: OBJECT_VERSION,
        project_dir: format!("{}.xcodeproj", model.name),
        targets: target_rows
            .iter()
            .map(|(name, id, target)| TargetReport {
                name: name.clone(),
                id: id.clone(),
                product: target.product.to_string(),
                native: target.native,
                groups: target
                    .groups
                    .iter()
                    .map(|group| GroupReport {
                        path: group.path.clone(),
                        id: ids
                            .assign(&format!(
                                "PBXFileSystemSynchronizedRootGroup|{}|{}",
                                target.name, group.path
                            ))
                            .unwrap_or_default(),
                        exceptions: group.exceptions.clone(),
                    })
                    .collect(),
            })
            .collect(),
        schemes: schemes.iter().map(|(name, _)| name.clone()).collect(),
        normalizations: model.normalizations.clone(),
    };

    Ok(GeneratedProject {
        project_dir_name: format!("{}.xcodeproj", model.name),
        pbxproj,
        schemes,
        report,
    })
}

/// One emitted object field: the value forms the emitter renders
/// deterministically.
enum Field {
    /// `key = atom;` (isa values, YES/NO, numbers, `<group>`).
    Atom(String, String),
    /// `key = "text";` (always quoted; escaped).
    Str(String, String),
    /// `key = id /* comment */;`
    Id(String, String, String),
    /// A list of id references: empty renders `();`, non-empty renders
    /// one `id /* comment */,` per line.
    IdList(String, Vec<(String, String)>),
    /// A list of strings: empty renders `();`, non-empty renders one
    /// quoted item per line.
    StrList(String, Vec<String>),
    /// A pre-rendered dictionary body: `key = {\n<body>};`
    Dict(String, String),
}

impl Field {
    fn atom(key: &str, value: &str) -> Self {
        Field::Atom(key.to_owned(), value.to_owned())
    }

    fn id(key: &str, id: &str, comment: &str) -> Self {
        Field::Id(key.to_owned(), id.to_owned(), comment.to_owned())
    }

    fn ids(key: &str, items: Vec<(String, String)>) -> Self {
        Field::IdList(key.to_owned(), items)
    }

    /// The field's key.
    fn key(&self) -> &str {
        match self {
            Field::Atom(key, _)
            | Field::Str(key, _)
            | Field::Id(key, ..)
            | Field::IdList(key, ..)
            | Field::StrList(key, ..)
            | Field::Dict(key, _) => key,
        }
    }
}

/// Escapes one string into the quoted `OpenStep` form: the escape set the
/// real parser decodes — quote, backslash, newline, tab and carriage
/// return, each inverted by `hbr_pbxproj::decode_string`.
#[must_use]
pub fn escape_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Renders one object's fields at `depth` tabs.
fn render_fields(fields: &[Field], depth: usize) -> String {
    let indent = "\t".repeat(depth);
    let body_indent = "\t".repeat(depth + 1);
    let mut out = String::new();
    for field in fields {
        match field {
            Field::Atom(key, value) => {
                let _ = writeln!(out, "{indent}{key} = {value};");
            }
            Field::Str(key, value) => {
                let _ = writeln!(out, "{indent}{key} = {};", escape_string(value));
            }
            Field::Id(key, id, comment) => {
                let _ = writeln!(out, "{indent}{key} = {id} /* {comment} */;");
            }
            Field::IdList(key, items) => {
                if items.is_empty() {
                    let _ = writeln!(out, "{indent}{key} = ();");
                } else {
                    let _ = writeln!(out, "{indent}{key} = (");
                    for (id, comment) in items {
                        let _ = writeln!(out, "{body_indent}{id} /* {comment} */,");
                    }
                    let _ = writeln!(out, "{indent});");
                }
            }
            Field::StrList(key, items) => {
                if items.is_empty() {
                    let _ = writeln!(out, "{indent}{key} = ();");
                } else {
                    let _ = writeln!(out, "{indent}{key} = (");
                    for item in items {
                        let _ = writeln!(out, "{body_indent}{},", escape_string(item));
                    }
                    let _ = writeln!(out, "{indent});");
                }
            }
            Field::Dict(key, body) => {
                let _ = write!(out, "{indent}{key} = {{\n{body}");
                let _ = writeln!(out, "{indent}}};");
            }
        }
    }
    out
}

/// Renders the whole document: the UTF-8 marker, the root dictionary,
/// the id-sorted objects and the root object reference.
fn render_pbxproj(
    object_version: u32,
    project_id: &str,
    objects: &BTreeMap<String, Vec<Field>>,
) -> String {
    let mut out = String::new();
    out.push_str("// !$*UTF8*$!\n{\n");
    out.push_str("\tarchiveVersion = 1;\n");
    out.push_str("\tclasses = {};\n");
    let _ = writeln!(out, "\tobjectVersion = {object_version};");
    out.push_str("\tobjects = {\n");
    for (id, fields) in objects {
        let isa = fields
            .iter()
            .find(|field| field.key() == "isa")
            .map(|field| match field {
                Field::Atom(_, value) => value.clone(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let _ = writeln!(out, "\t\t{id} /* {isa} */ = {{");
        out.push_str(&render_fields(fields, 3));
        out.push_str("\t\t};\n");
    }
    out.push_str("\t};\n");
    let _ = writeln!(out, "\trootObject = {project_id} /* PBXProject */;\n}}");
    out
}

/// Emits one `XCConfigurationList` plus its Debug/Release configurations
/// (both carry the same settings; the import's name-sorted merge
/// reproduces the map exactly).
fn emit_config_list(
    objects: &mut BTreeMap<String, Vec<Field>>,
    ids: &mut IdAllocator,
    list_id: &str,
    settings: &BTreeMap<String, String>,
    target: Option<&str>,
) -> XcodegenResult<()> {
    let mut config_ids = Vec::new();
    // The canonical configuration pair (the compat surface's single
    // source — the `-list` rendering and the generated lists agree).
    for configuration in crate::compat::CONFIGURATIONS {
        let id = match target {
            Some(name) => ids.assign(&format!(
                "XCBuildConfiguration|target|{name}|{configuration}"
            ))?,
            None => ids.assign(&format!("XCBuildConfiguration|project|{configuration}"))?,
        };
        let mut body = String::new();
        for (key, value) in settings {
            let _ = writeln!(body, "\t\t\t\t{key} = {};", escape_string(value));
        }
        objects.insert(
            id.clone(),
            vec![
                Field::atom("isa", "XCBuildConfiguration"),
                Field::Dict(String::from("buildSettings"), body),
                Field::Str(String::from("name"), (*configuration).to_owned()),
            ],
        );
        config_ids.push((id, String::from("XCBuildConfiguration")));
    }
    objects.insert(
        list_id.to_owned(),
        vec![
            Field::atom("isa", "XCConfigurationList"),
            Field::ids("buildConfigurations", config_ids),
            Field::atom("defaultConfigurationIsVisible", "0"),
            Field::atom("defaultConfigurationName", "Release"),
        ],
    );
    Ok(())
}

/// Emits one `PBXShellScriptBuildPhase` from the canonical script record.
fn emit_script_phase(
    objects: &mut BTreeMap<String, Vec<Field>>,
    script_id: &str,
    target: &str,
    script: &hbr_model::ScriptPhase,
) {
    let mut fields = vec![
        Field::atom("isa", "PBXShellScriptBuildPhase"),
        Field::atom(
            "alwaysOutOfDate",
            if script.always_out_of_date {
                "YES"
            } else {
                "NO"
            },
        ),
        Field::atom("buildActionMask", "2147483647"),
        Field::ids("files", Vec::new()),
    ];
    if !script.input_paths.is_empty() {
        fields.push(Field::StrList(
            String::from("inputPaths"),
            script.input_paths.clone(),
        ));
    }
    fields.push(Field::Str(
        String::from("name"),
        script
            .name
            .clone()
            .unwrap_or_else(|| format!("Run hobereau ({target})")),
    ));
    if !script.output_paths.is_empty() {
        fields.push(Field::StrList(
            String::from("outputPaths"),
            script.output_paths.clone(),
        ));
    }
    if let Some(file_lists) = &script.input_file_lists {
        fields.push(Field::Str(
            String::from("inputFileLists"),
            file_lists.clone(),
        ));
    }
    if let Some(file_lists) = &script.output_file_lists {
        fields.push(Field::Str(
            String::from("outputFileLists"),
            file_lists.clone(),
        ));
    }
    fields.push(Field::atom("runOnlyForDeploymentPostprocessing", "0"));
    fields.push(Field::Str(
        String::from("shellPath"),
        String::from("/bin/sh"),
    ));
    fields.push(Field::Str(
        String::from("shellScript"),
        script.shell_script.clone(),
    ));
    objects.insert(script_id.to_owned(), fields);
}

/// Emits one canonical target: its configuration list, script phase,
/// synchronized folders and the target object itself. Returns the
/// target's object id. Native targets join the main group's children
/// (the navigator shows them next to the synchronized folders).
fn emit_target(
    objects: &mut BTreeMap<String, Vec<Field>>,
    ids: &mut IdAllocator,
    group_children: &mut Vec<(String, String)>,
    target: &crate::canonical::CanonicalTarget,
) -> XcodegenResult<String> {
    let target_id = if target.native {
        ids.assign(&format!("PBXNativeTarget|{}", target.name))?
    } else {
        ids.assign(&format!("PBXAggregateTarget|{}", target.name))?
    };
    let config_list_id = ids.assign(&format!("XCConfigurationList|target|{}", target.name))?;
    let script_id = ids.assign(&format!("PBXShellScriptBuildPhase|{}", target.name))?;
    emit_config_list(
        objects,
        ids,
        &config_list_id,
        &target.settings,
        Some(&target.name),
    )?;
    emit_script_phase(objects, &script_id, &target.name, &target.script);

    let mut group_ids = Vec::new();
    for group in &target.groups {
        let group_id = ids.assign(&format!(
            "PBXFileSystemSynchronizedRootGroup|{}|{}",
            target.name, group.path
        ))?;
        let mut fields = vec![
            Field::atom("isa", "PBXFileSystemSynchronizedRootGroup"),
            Field::Str(String::from("path"), group.path.clone()),
            Field::Str(String::from("sourceTree"), String::from("<group>")),
        ];
        if !group.exceptions.is_empty() {
            let exception_id = ids.assign(&format!(
                "PBXFileSystemSynchronizedBuildFileExceptionSet|{}|{}",
                target.name, group.path
            ))?;
            objects.insert(
                exception_id.clone(),
                vec![
                    Field::atom("isa", "PBXFileSystemSynchronizedBuildFileExceptionSet"),
                    Field::StrList(
                        String::from("membershipExceptions"),
                        group.exceptions.clone(),
                    ),
                    Field::id("target", &target_id, "PBXNativeTarget"),
                ],
            );
            fields.push(Field::ids(
                "exceptions",
                vec![(
                    exception_id,
                    String::from("PBXFileSystemSynchronizedBuildFileExceptionSet"),
                )],
            ));
        }
        objects.insert(group_id.clone(), fields);
        group_ids.push((
            group_id.clone(),
            String::from("PBXFileSystemSynchronizedRootGroup"),
        ));
        group_children.push((group_id, String::from("PBXFileSystemSynchronizedRootGroup")));
    }

    let mut fields = vec![Field::atom(
        "isa",
        if target.native {
            "PBXNativeTarget"
        } else {
            "PBXAggregateTarget"
        },
    )];
    fields.push(Field::id(
        "buildConfigurationList",
        &config_list_id,
        "XCConfigurationList",
    ));
    fields.push(Field::ids(
        "buildPhases",
        vec![(script_id, String::from("PBXShellScriptBuildPhase"))],
    ));
    fields.push(Field::ids("buildRules", Vec::new()));
    fields.push(Field::ids("dependencies", Vec::new()));
    if target.native && !group_ids.is_empty() {
        fields.push(Field::ids("fileSystemSynchronizedGroups", group_ids));
    }
    fields.push(Field::Str(String::from("name"), target.name.clone()));
    if target.native {
        fields.push(Field::Str(String::from("productName"), target.name.clone()));
        let product_type = hbr_model::spec(target.product)
            .and_then(|spec| spec.product_type)
            .ok_or_else(|| XcodegenError::ShapeRefused {
                detail: format!(
                    "target {}: product {} carries no pbxproj productType",
                    target.name, target.product
                ),
            })?;
        fields.push(Field::Str(
            String::from("productType"),
            product_type.to_owned(),
        ));
    }
    objects.insert(target_id.clone(), fields);
    if target.native {
        group_children.push((target_id.clone(), String::from("PBXNativeTarget")));
    }
    Ok(target_id)
}

/// Renders one shared scheme (the xcscheme XML `xcodebuild -list`
/// discovers): a `BuildAction` over the native target and the external
/// build target, a `LaunchAction` over the native target.
fn render_scheme(
    name: &str,
    target_id: &str,
    buildable_name: &str,
    project_name: &str,
    all_targets: &[(String, String, hbr_model::Product, bool)],
) -> String {
    let container = format!("container:{project_name}.xcodeproj");
    let reference = |id: &str, target_name: &str, buildable: &str| {
        format!(
            "            <BuildableReference\n               BuildableIdentifier = \"primary\"\n               BlueprintIdentifier = \"{id}\"\n               BuildableName = \"{buildable}\"\n               BlueprintName = \"{target_name}\"\n               ReferencedContainer = \"{container}\">\n            </BuildableReference>"
        )
    };
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<Scheme\n   LastUpgradeVersion = \"2600\"\n   version = \"1.7\">\n");
    xml.push_str(
        "   <BuildAction\n      parallelizeBuildables = \"YES\"\n      buildImplicitDependencies = \"YES\">\n      <BuildActionEntries>\n",
    );
    let entry = |reference: &str| {
        format!(
            "         <BuildActionEntry\n            buildForTesting = \"YES\"\n            buildForRunning = \"YES\"\n            buildForProfiling = \"YES\"\n            buildForArchiving = \"YES\"\n            buildForAnalyzing = \"YES\">\n{reference}\n         </BuildActionEntry>\n"
        )
    };
    xml.push_str(&entry(&reference(target_id, name, buildable_name)));
    if let Some((external_id, external_name, _, _)) = all_targets
        .iter()
        .find(|(target_name, _, _, native)| !*native && target_name == EXTERNAL_BUILD_TARGET)
    {
        xml.push_str(&entry(&reference(
            external_id,
            external_name,
            external_name,
        )));
    }
    xml.push_str("      </BuildActionEntries>\n   </BuildAction>\n");
    xml.push_str(
        "   <LaunchAction\n      buildConfiguration = \"Debug\"\n      selectedDebuggerIdentifier = \"Xcode.DebuggerFoundation.Debugger.LLDB\"\n      selectedLauncherIdentifier = \"Xcode.DebuggerFoundation.Launcher.LLDB\"\n      launchStyle = \"0\"\n      useCustomWorkingDirectory = \"NO\"\n      ignoresPersistentStateOnLaunch = \"NO\"\n      debugDocumentVersioning = \"YES\"\n      debugServiceExtension = \"internal\"\n      allowLocationSimulation = \"YES\">\n",
    );
    xml.push_str("      <BuildableProductRunnable\n         runnableDebuggingMode = \"0\">\n");
    xml.push_str(&reference(target_id, name, buildable_name));
    xml.push_str("\n      </BuildableProductRunnable>\n");
    xml.push_str("   </LaunchAction>\n</Scheme>\n");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_round_trips_through_the_real_decode() {
        let value = "quote \" backslash \\ newline \n tab \t end";
        let escaped = escape_string(value);
        assert!(escaped.starts_with('"') && escaped.ends_with('"'));
        assert_eq!(
            hbr_pbxproj::decode_string(&escaped),
            value,
            "the emitter's escape set is the parser's"
        );
    }
}
