//! HM-37 pins (milestones/HM-37.md): build phases, per-file settings,
//! build rules and linker flags lowered into typed model constructs.
//!
//! Plan pins quoted verbatim in the comments above each test (A1-A4).
//! Goldens refresh ONLY with `HBR_UPDATE_GOLDENS=1` (§A.12 T2). Red first:
//! this file was written against the not-yet-existing v2 API
//! (`PhasePayload`, `FileSettings`, `ScriptPhase`, `CopyDestination`,
//! `Target::build_rules`, `LoweringReport::link_flags`).

use std::fmt::Write as _;

use hbr_fixtures::{GoldenMode, golden_check_pretty_json};
use hbr_model::{HeaderVisibility, LinkFlag, Linkage, PhaseKind, PhasePayload};
use hbr_pbxproj::{LoweringReport, import_project_report};

/// A document skeleton: the `PBXProject` with its configuration list and a
/// main group, plus the caller's objects (targets, phases, build files).
fn doc_with_objects(objects: &str) -> String {
    format!(
        "// !$*UTF8*$!\n{{\n\tarchiveVersion = \"1\";\n\tobjectVersion = \"77\";\n\tclasses = ()\
;\n\tobjects = {{\n\t\tAB0000000000000000000001 = {{\n\t\t\tisa = PBXProject;\n\t\t\tname = \
\"App\";\n\t\t\tmainGroup = AE0000000000000000000001;\n\t\t\tbuildConfigurationList = \
AC0000000000000000000001;\n\t\t}};\n\t\tAC0000000000000000000001 = {{\n\t\t\tisa = \
XCConfigurationList;\n\t\t\tbuildConfigurations = (AD0000000000000000000001,);\n\t\t}};\n\t\t\
AD0000000000000000000001 = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tname = Debug;\n\t\t\t\
buildSettings = {{\n\t\t\t\tSDKROOT = macosx;\n\t\t\t}};\n\t\t}};\n\t\tAE0000000000000000000001 \
= {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = ();\n\t\t\tsourceTree = \"<group>\";\n\t\t}};\n\
{objects}\t}};\n}}\n",
    )
}

/// A native target with `phases` as its buildPhases list and `extra`
/// appended to its body (the default application productType included).
fn native_target(id: &str, name: &str, phases: &str, extra: &str) -> String {
    format!(
        "\t\t{id} = {{\n\t\t\tisa = PBXNativeTarget;\n\t\t\tname = \"{name}\";\n\t\t\t\
productType = \"com.apple.product-type.application\";\n\t\t\tbuildPhases = (\n{phases}\t\t\t\
);\n{extra}\t\t}};\n"
    )
}

/// ---------------------------------------------------------------------------
/// A1: "Phase order is preserved as Xcode executes it."
/// ---------------------------------------------------------------------------
#[test]
fn a1_phase_order_is_preserved_as_xcode_executes_it() {
    // One target with every lowerable phase kind in a deliberately
    // non-alphabetical order; the lowered phases must repeat it exactly
    // (the model never re-sorts; the importer appends in document order).
    let mut phases = String::new();
    for (id, isa) in [
        ("AA00000000000000000000A1", "PBXSourcesBuildPhase"),
        ("AA00000000000000000000B1", "PBXHeadersBuildPhase"),
        ("AA00000000000000000000C1", "PBXFrameworksBuildPhase"),
        ("AA00000000000000000000A2", "PBXResourcesBuildPhase"),
        ("AA00000000000000000000E1", "PBXCopyFilesBuildPhase"),
        ("AA00000000000000000000F1", "PBXShellScriptBuildPhase"),
    ] {
        let _ = writeln!(phases, "\t\t\t\t{id}, /* {isa} */");
    }
    let mut objects = native_target(
        "AF0000000000000000000001",
        "App",
        &phases,
        "\t\t\tbuildRules = (\n\t\t\t\tAA00000000000000000000C2,\n\t\t\t);\n",
    );
    objects.push_str(
        "\t\tAA00000000000000000000A1 = { isa = PBXSourcesBuildPhase; files = (); };\n\t\t\
AA00000000000000000000B1 = { isa = PBXHeadersBuildPhase; files = (); };\n\t\t\
AA00000000000000000000C1 = { isa = PBXFrameworksBuildPhase; files = (); };\n\t\t\
AA00000000000000000000A2 = { isa = PBXResourcesBuildPhase; files = (); };\n\t\t\
AA00000000000000000000E1 = { isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = 10; dstPath = \
\"\"; files = (); };\n\t\tAA00000000000000000000F1 = { isa = PBXShellScriptBuildPhase; name = \
\"Lint\"; shellScript = \"echo hi\\n\"; files = (); };\n\t\t\
AA00000000000000000000C2 = { isa = PBXBuildRule; compilerSpec = \
\"com.apple.xcode.tools.shell.compiler\"; name = \"Gen\"; script = \"echo gen\\n\"; };\n",
    );

    let doc = doc_with_objects(&objects);
    let (project, _) = import_project_report(&doc, None).expect("phases lower");
    let target = project.target("App").expect("target lowers");
    let kinds = target
        .phases
        .iter()
        .map(|phase| phase.kind)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![
            PhaseKind::Sources,
            PhaseKind::Headers,
            PhaseKind::Frameworks,
            PhaseKind::Resources,
            PhaseKind::CopyFiles,
            PhaseKind::Script,
        ],
        "phase order must follow the buildPhases document order"
    );
}

/// ---------------------------------------------------------------------------
/// A2: "Script phases lower into typed `ScriptPhase` and are rejected with
/// an HBR code unless trusted (HM-52)."
/// ---------------------------------------------------------------------------
#[test]
fn a2_script_phases_lower_into_typed_records_and_reject_untrusted_execution() {
    // The typed record: name, script body, path lists and the deployment
    // gating flag all survive the lowering.
    let objects = format!(
        "{}\t\tAA00000000000000000000F1 = {{ isa = PBXShellScriptBuildPhase; name = \
\"Generate\"; shellScript = \"swiftgen run\\n\"; inputPaths = ( \
\"$(SRCROOT)/Templates/x.stencil\", ); outputPaths = ( \"$(DERIVED_SOURCES)/x.swift\", ); \
runOnlyForDeploymentPostprocessing = 1; files = (); }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000F1,\n",
            ""
        )
    );
    let doc = doc_with_objects(&objects);
    let (project, _) = import_project_report(&doc, None).expect("the script phase lowers");
    let target = project.target("App").expect("target lowers");
    let PhasePayload::Script(script) = &target.phases[0].payload else {
        panic!("the shell script phase lowers into a Script payload");
    };
    assert_eq!(script.name.as_deref(), Some("Generate"));
    assert_eq!(script.shell_script, "swiftgen run\n");
    assert_eq!(script.input_paths, vec!["$(SRCROOT)/Templates/x.stencil"]);
    assert_eq!(script.output_paths, vec!["$(DERIVED_SOURCES)/x.swift"]);
    assert!(script.run_only_for_deployment_postprocessing);

    // The rejection half of the pin: nothing trusts scripts before HM-52,
    // so the execution gate fails closed with the registered HBR code.
    assert!(!script.trusted);
    let error = script
        .ensure_execution_allowed()
        .expect_err("an untrusted script phase must refuse to execute");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0419",
        "the untrusted-script refusal is a registered HBR diagnostic"
    );

    // Build rules lower the same way and refuse under the same gate.
    let objects = format!(
        "{}\t\tAA00000000000000000000C2 = {{ isa = PBXBuildRule; compilerSpec = \
\"com.apple.xcode.tools.shell.compiler\"; name = \"Rewrite\"; script = \"./gen.sh\\n\"; \
filePatterns = \"*.gen\"; inputFiles = ( \"a.gen\", ); outputFiles = ( \"a.swift\", ); }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "",
            "\t\t\tbuildRules = (\n\t\t\t\tAA00000000000000000000C2,\n\t\t\t);\n"
        )
    );
    let doc = doc_with_objects(&objects);
    let (project, _) = import_project_report(&doc, None).expect("the build rule lowers");
    let target = project.target("App").expect("target lowers");
    let rule = target
        .build_rules
        .first()
        .expect("the build rule lowers into the target");
    assert_eq!(rule.compiler_spec, "com.apple.xcode.tools.shell.compiler");
    assert_eq!(rule.input_files, vec!["a.gen"]);
    assert_eq!(rule.output_files, vec!["a.swift"]);
    let error = rule
        .ensure_execution_allowed()
        .expect_err("an untrusted build rule must refuse to execute");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0419");
}

/// ---------------------------------------------------------------------------
/// A3: "`OTHER_LDFLAGS` tokens map to typed `LinkFlags` or a refusal naming
/// the token."
/// ---------------------------------------------------------------------------
#[test]
fn a3_other_ldflags_map_to_typed_link_flags_or_refuse_naming_the_token() {
    // The mapping half: the documented tokens arrive typed on the report.
    let objects = format!(
        "{}\t\tAA00000000000000000000A1 = {{ isa = PBXSourcesBuildPhase; files = (); }};\n\t\t\
AD0000000000000000000001 = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ \
SDKROOT = macosx; OTHER_LDFLAGS = \"-framework Foundation -weak_framework Sparkle \
-weak_library /usr/lib/libz.dylib -rpath @loader_path/../Frameworks -lstdc++\"; }}; }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000A1,\n",
            "\t\t\tbuildConfigurationList = AC0000000000000000000001;\n"
        )
    );
    let doc = doc_with_objects(&objects);
    let (project, report) = import_project_report(&doc, None).expect("the flags map");
    assert!(project.target("App").is_some());
    let flags = report
        .link_flags
        .get("App")
        .expect("the mapped flags ride the lowering report");
    assert_eq!(
        flags.ldflags,
        vec![
            LinkFlag::Framework("Foundation".to_owned()),
            LinkFlag::WeakFramework("Sparkle".to_owned()),
            LinkFlag::WeakLibrary("/usr/lib/libz.dylib".to_owned()),
            LinkFlag::RPath("@loader_path/../Frameworks".to_owned()),
            LinkFlag::Library("stdc++".to_owned()),
        ]
    );

    // The refusal half: a token outside the mapped set fails the import,
    // naming the offending token in the diagnostic detail.
    let objects = format!(
        "{}\t\tAA00000000000000000000A1 = {{ isa = PBXSourcesBuildPhase; files = (); }};\n\t\t\
AD0000000000000000000001 = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ \
SDKROOT = macosx; OTHER_LDFLAGS = \"-sectcreate __TEXT __text\"; }}; }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000A1,\n",
            "\t\t\tbuildConfigurationList = AC0000000000000000000001;\n"
        )
    );
    let doc = doc_with_objects(&objects);
    let error = import_project_report(&doc, None).expect_err("an unmapped token refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0427",
        "the linker-flag refusal is a registered HBR diagnostic"
    );
    assert!(
        error.to_string().contains("-sectcreate"),
        "the refusal names the offending token: {error}"
    );
}

/// ---------------------------------------------------------------------------
/// A4: "Copy-files destinations map to bundle-relative tokens."
/// ---------------------------------------------------------------------------
#[test]
fn a4_copy_files_destinations_map_to_bundle_relative_tokens() {
    // The two most common specs: 10 embeds frameworks, 13 embeds plug-ins;
    // dstPath rides along as the bundle-relative subpath.
    let mut objects = native_target(
        "AF0000000000000000000001",
        "App",
        "\t\t\t\tAA00000000000000000000E1,\n\t\t\t\tAA00000000000000000000E2,\n",
        "",
    );
    objects.push_str(
        "\t\tAA00000000000000000000E1 = { isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = 10; \
dstPath = \"\"; files = (); };\n\t\tAA00000000000000000000E2 = { isa = PBXCopyFilesBuildPhase; \
dstSubfolderSpec = 13; dstPath = \"Sub/Dir\"; files = (); };\n",
    );
    let doc = doc_with_objects(&objects);
    let (project, _) = import_project_report(&doc, None).expect("the copy phases lower");
    let target = project.target("App").expect("target lowers");
    let PhasePayload::Copy(first) = &target.phases[0].payload else {
        panic!("the first copy phase lowers into a Copy payload");
    };
    assert_eq!(first.token.as_str(), "frameworks");
    assert_eq!(first.subpath, "");
    let PhasePayload::Copy(second) = &target.phases[1].payload else {
        panic!("the second copy phase lowers into a Copy payload");
    };
    assert_eq!(second.token.as_str(), "plugins");
    assert_eq!(second.subpath, "Sub/Dir");

    // An unknown dstSubfolderSpec integer fails closed, naming the spec.
    let objects = format!(
        "{}\t\tAA00000000000000000000E1 = {{ isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = \
99; dstPath = \"\"; files = (); }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000E1,\n",
            ""
        )
    );
    let doc = doc_with_objects(&objects);
    let error = import_project_report(&doc, None).expect_err("an unknown destination refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0426",
        "the copy-destination refusal is a registered HBR diagnostic"
    );
    assert!(
        error.to_string().contains("99"),
        "{error} names the unknown spec"
    );
}

/// ---------------------------------------------------------------------------
/// Scope: per-file settings (sources `COMPILER_FLAGS`/`ATTRIBUTES`, headers
/// public/private/project, frameworks weak/required).
/// ---------------------------------------------------------------------------
#[test]
fn per_file_settings_lower_into_typed_file_settings() {
    let mut objects = native_target(
        "AF0000000000000000000001",
        "App",
        "\t\t\t\tAA00000000000000000000A1,\n\t\t\t\tAA00000000000000000000B1,\n\t\t\t\t\
AA00000000000000000000C1,\n",
        "",
    );
    objects.push_str(
        "\t\tAA00000000000000000000A1 = { isa = PBXSourcesBuildPhase; files = ( \
AA000000000000000000001A, AA000000000000000000001B, ); };\n\t\t\
AA000000000000000000001A = { isa = PBXBuildFile; fileRef = AA00000000000000000000A2; settings \
= { COMPILER_FLAGS = \"-fno-objc-arc\"; ATTRIBUTES = ( Plain, ); }; };\n\t\t\
AA000000000000000000001B = { isa = PBXBuildFile; fileRef = AA00000000000000000000B2; };\n\t\t\
AA00000000000000000000A2 = { isa = PBXFileReference; path = \"src/app/main.swift\"; };\n\t\t\
AA00000000000000000000B2 = { isa = PBXFileReference; path = \"src/app/util.swift\"; };\n\t\t\
AA00000000000000000000B1 = { isa = PBXHeadersBuildPhase; files = ( \
AA000000000000000000001C, AA000000000000000000001D, ); };\n\t\t\
AA000000000000000000001C = { isa = PBXBuildFile; fileRef = AA00000000000000000000C2; settings \
= { ATTRIBUTES = ( Public, ); }; };\n\t\tAA000000000000000000001D = { isa = PBXBuildFile; \
fileRef = AA00000000000000000000D2; settings = { ATTRIBUTES = Private; }; };\n\t\t\
AA00000000000000000000C2 = { isa = PBXFileReference; path = \"include/app/public.h\"; };\n\t\t\
AA00000000000000000000D2 = { isa = PBXFileReference; path = \"include/app/private.h\"; };\n\t\t\
AA00000000000000000000C1 = { isa = PBXFrameworksBuildPhase; files = ( \
AA000000000000000000001E, AA000000000000000000001F, ); };\n\t\t\
AA000000000000000000001E = { isa = PBXBuildFile; fileRef = AA00000000000000000000E2; settings \
= { ATTRIBUTES = ( Weak, ); }; };\n\t\tAA000000000000000000001F = { isa = PBXBuildFile; \
fileRef = AA00000000000000000000F2; };\n\t\t\
AA00000000000000000000E2 = { isa = PBXFileReference; path = \
\"Frameworks/Sparkle.framework\"; };\n\t\tAA00000000000000000000F2 = { isa = \
PBXFileReference; path = \"Frameworks/AppKit.framework\"; };\n",
    );
    let doc = doc_with_objects(&objects);
    let (project, _) = import_project_report(&doc, None).expect("per-file settings lower");
    let target = project.target("App").expect("target lowers");

    // Sources: COMPILER_FLAGS verbatim; a build file without settings
    // lowers to an empty FileSettings record (still recorded per file).
    let PhasePayload::Files(sources) = &target.phases[0].payload else {
        panic!("the sources phase carries its per-file settings");
    };
    let source_file = sources
        .get("@repo/src/app/main.swift")
        .expect("the first build file's settings are keyed by its resolved path");
    assert_eq!(source_file.compiler_flags.as_deref(), Some("-fno-objc-arc"));
    assert_eq!(source_file.attributes, vec!["Plain"]);
    let unadorned = sources
        .get("@repo/src/app/util.swift")
        .expect("a build file without settings still lowers");
    assert_eq!(unadorned.compiler_flags, None);
    assert_eq!(unadorned.attributes, Vec::<String>::new());

    // Headers: ATTRIBUTES decide the visibility; the accessor types it.
    let PhasePayload::Files(headers) = &target.phases[1].payload else {
        panic!("the headers phase carries its per-file attributes");
    };
    let public = headers
        .get("@repo/include/app/public.h")
        .expect("the public header lowers");
    assert_eq!(public.header_visibility(), HeaderVisibility::Public);
    let private = headers
        .get("@repo/include/app/private.h")
        .expect("the private header lowers");
    assert_eq!(private.header_visibility(), HeaderVisibility::Private);

    // Frameworks: the Weak attribute decides the linkage; a build file
    // without attributes links required.
    let PhasePayload::Files(frameworks) = &target.phases[2].payload else {
        panic!("the frameworks phase carries its per-file linkage");
    };
    let weak = frameworks
        .get("@repo/Frameworks/Sparkle.framework")
        .expect("the weak framework lowers");
    assert_eq!(weak.linkage(), Linkage::Weak);
    let required = frameworks
        .get("@repo/Frameworks/AppKit.framework")
        .expect("the required framework lowers");
    assert_eq!(required.linkage(), Linkage::Required);
}

/// ---------------------------------------------------------------------------
/// T2 golden: the phase-rich dump — the ordered phases, the per-file
/// settings, the copy destinations, the typed script records and the
/// build rules all appear in the schema-versioned workspace dump.
/// ---------------------------------------------------------------------------
#[test]
fn golden_hm37_phase_rich_dump_is_stable() {
    let mut objects = native_target(
        "AF0000000000000000000001",
        "App",
        "\t\t\t\tAA00000000000000000000A1,\n\t\t\t\tAA00000000000000000000E1,\n\t\t\t\t\
AA00000000000000000000F1,\n",
        "\t\t\tbuildRules = (\n\t\t\t\tAA00000000000000000000C2,\n\t\t\t);\n",
    );
    objects.push_str(
        "\t\tAA00000000000000000000A1 = { isa = PBXSourcesBuildPhase; files = ( \
AA000000000000000000001A, ); };\n\t\tAA000000000000000000001A = { isa = PBXBuildFile; fileRef \
= AA00000000000000000000A2; settings = { COMPILER_FLAGS = \"-O2\"; }; };\n\t\t\
AA00000000000000000000A2 = { isa = PBXFileReference; path = \"src/app/main.swift\"; };\n\t\t\
AA00000000000000000000E1 = { isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = 13; dstPath = \
\"PlugIns/Extra\"; files = (); };\n\t\tAA00000000000000000000F1 = { isa = \
PBXShellScriptBuildPhase; name = \"SwiftGen\"; shellScript = \"swiftgen run\\n\"; inputPaths \
= ( \"in.stencil\", ); outputPaths = ( \"out.swift\", ); files = (); };\n\t\t\
AA00000000000000000000C2 = { isa = PBXBuildRule; compilerSpec = \
\"com.apple.xcode.tools.shell.compiler\"; name = \"Gen\"; script = \"./gen.sh\\n\"; };\n",
    );
    let doc = doc_with_objects(&objects);
    let (project, LoweringReport { link_flags, .. }) =
        import_project_report(&doc, None).expect("the phase-rich document lowers");
    // No linker flags in the fixture: the report channel stays empty.
    assert!(link_flags.is_empty());
    let workspace = hbr_model::Workspace::new().with_project(project);
    let golden_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm37_phases_v1.json");
    golden_check_pretty_json(
        &golden_path,
        &workspace.dump_value(),
        GoldenMode::from_env(),
    )
    .expect("the phase-rich dump golden holds");
}

/// ---------------------------------------------------------------------------
/// T1: the exotic-phase fence — an isa the lowering does not consume is a
/// typed unsupported diagnostic with a milestone pointer (Risks row),
/// never a silent skip.
/// ---------------------------------------------------------------------------
#[test]
fn unknown_phase_isas_fail_closed_with_the_unsupported_phase_code() {
    let objects = format!(
        "{}\t\tAA00000000000000000000Z9 = {{ isa = PBXWeirdBuildPhase; files = (); }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000Z9,\n",
            ""
        )
    );
    let doc = doc_with_objects(&objects);
    let error = import_project_report(&doc, None).expect_err("an unknown phase isa refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0428");
}

/// ---------------------------------------------------------------------------
/// T1: scope settings — `ARCHS`/`VALID_ARCHS`/`EXCLUDED_ARCHS` and
/// `LD_RUNPATH_SEARCH_PATHS` land as token lists on the report's typed
/// `LinkFlags`.
/// ---------------------------------------------------------------------------
#[test]
fn arch_and_runpath_settings_lower_into_the_typed_link_flags() {
    let objects = format!(
        "{}\t\tAA00000000000000000000A1 = {{ isa = PBXSourcesBuildPhase; files = (); }};\n\t\t\
AD0000000000000000000001 = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ \
SDKROOT = macosx; ARCHS = \"$(ARCHS_STANDARD)\"; VALID_ARCHS = \"x86_64 arm64\"; \
EXCLUDED_ARCHS = i386; LD_RUNPATH_SEARCH_PATHS = \"@executable_path/../Frameworks \
@loader_path\"; }}; }};\n",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\t\tAA00000000000000000000A1,\n",
            "\t\t\tbuildConfigurationList = AC0000000000000000000001;\n"
        )
    );
    let doc = doc_with_objects(&objects);
    let (_, report) = import_project_report(&doc, None).expect("the arch settings lower");
    let flags = report
        .link_flags
        .get("App")
        .expect("the typed link flags ride the report");
    assert_eq!(flags.archs, vec!["$(ARCHS_STANDARD)"]);
    assert_eq!(flags.valid_archs, vec!["x86_64", "arm64"]);
    assert_eq!(flags.excluded_archs, vec!["i386"]);
    assert_eq!(
        flags.runpath_search_paths,
        vec!["@executable_path/../Frameworks", "@loader_path"]
    );
}
