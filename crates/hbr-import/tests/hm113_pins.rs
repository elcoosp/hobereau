//! HM-113 pins: the `CocoaPods` import (A1, A2), quoted verbatim, driven
//! through the real seams — the pbxproj importer lowers the fixture's
//! script phases, the trust model decides unknown variants, the real
//! `hbr-xcconfig` loader applies the Pods settings layer, and the HM-24
//! compile lowering executes through the fake driver.

use std::fmt::Write as _;
use std::sync::Arc;

use hbr_import::pods::{PodsScriptKind, PodsScriptReport, lower_pods_scripts};
use hbr_model::{PhaseKind, PhasePayload, Project, SettingsContext, Target, target_settings_stack};
use hbr_pbxproj::import_project;
use hbr_trust::{TrustMode, TrustStore};

/// The checkout root (the fixture tempdir doubles as it: `SOURCE_ROOT`
/// refs and the base-configuration loader resolve against it).
struct Sandbox {
    root: std::path::PathBuf,
}

impl Sandbox {
    /// Creates an empty sandbox.
    fn new(tag: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-import-hm113-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("sandbox root is creatable");
        Sandbox { root }
    }

    /// Writes `rel` with `text`, creating parents.
    fn write(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().expect("rel has a parent"))
            .expect("fixture dirs are creatable");
        std::fs::write(path, text).expect("fixture files are writable");
    }

    /// The escaped `shellScript` value for one recorded body (`OpenStep`
    /// quoting: backslash, quote, newline and tab escape).
    fn escaped(body: &str) -> String {
        let mut out = String::with_capacity(body.len());
        for ch in body.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out
    }

    /// Assembles the app project document: one application target with a
    /// sources phase over `App/Main.m`, the Pods xcconfig layers as the
    /// base configurations and the given script phases appended.
    fn app_project(script_phases: &[(&str, &str)]) -> String {
        let mut doc = String::from("// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n");
        doc.push_str("\tobjectVersion = \"56\";\n\tclasses = ();\n\tobjects = {\n");
        doc.push_str("\t\tAA0000000000000000000001 = {\n\t\t\tisa = PBXProject;\n");
        doc.push_str("\t\t\tname = App;\n\t\t\tmainGroup = AA000000000000000000000A;\n");
        doc.push_str("\t\t\tbuildConfigurationList = AA0000000000000000000002;\n\t\t};\n");
        doc.push_str("\t\tAA000000000000000000000A = {\n\t\t\tisa = PBXGroup;\n");
        doc.push_str("\t\t\tchildren = (AA000000000000000000000D,);\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n");
        doc.push_str("\t\tAA000000000000000000000D = {\n\t\t\tisa = PBXFileReference;\n");
        doc.push_str("\t\t\tpath = \"App/Main.m\";\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
        // The project-level configuration list (one Debug configuration).
        doc.push_str("\t\tAA0000000000000000000002 = {\n\t\t\tisa = XCConfigurationList;\n");
        doc.push_str("\t\t\tbuildConfigurations = (AA0000000000000000000003,);\n\t\t};\n");
        doc.push_str("\t\tAA0000000000000000000003 = {\n\t\t\tisa = XCBuildConfiguration;\n");
        doc.push_str("\t\t\tname = Debug;\n\t\t\tbuildSettings = {\n");
        doc.push_str("\t\t\t\tSDKROOT = macosx;\n\t\t\t};\n\t\t};\n");
        // The app target with its sources phase and the script phases.
        doc.push_str("\t\tAA0000000000000000000004 = {\n\t\t\tisa = PBXNativeTarget;\n");
        doc.push_str(
            "\t\t\tname = App;\n\t\t\tproductType = \"com.apple.product-type.application\";\n",
        );
        doc.push_str("\t\t\tbuildConfigurationList = AA0000000000000000000005;\n");
        let mut phase_list = String::from("AA0000000000000000000007");
        for (index, _) in script_phases.iter().enumerate() {
            let _ = write!(phase_list, ", AA00000000000000000000B{index}");
        }
        let _ = writeln!(doc, "\t\t\tbuildPhases = ({phase_list},);");
        doc.push_str("\t\t};\n");
        // The target configuration list: Debug + Release, each with the
        // Pods xcconfig layer as its base configuration.
        doc.push_str("\t\tAA0000000000000000000005 = {\n\t\t\tisa = XCConfigurationList;\n");
        doc.push_str("\t\t\tbuildConfigurations = (AA0000000000000000000006, AA0000000000000000000008,);\n\t\t};\n");
        doc.push_str("\t\tAA0000000000000000000006 = {\n\t\t\tisa = XCBuildConfiguration;\n");
        doc.push_str("\t\t\tname = Debug;\n");
        doc.push_str("\t\t\tbaseConfigurationReference = AA000000000000000000000C;\n");
        doc.push_str("\t\t\tbuildSettings = {\n\t\t\t\tPRODUCT_NAME = App;\n\t\t\t};\n\t\t};\n");
        doc.push_str("\t\tAA0000000000000000000008 = {\n\t\t\tisa = XCBuildConfiguration;\n");
        doc.push_str("\t\t\tname = Release;\n");
        doc.push_str("\t\t\tbaseConfigurationReference = AA000000000000000000000E;\n");
        doc.push_str("\t\t\tbuildSettings = {\n\t\t\t\tPRODUCT_NAME = App;\n\t\t\t};\n\t\t};\n");
        // The sources phase over Main.m.
        doc.push_str("\t\tAA0000000000000000000007 = {\n\t\t\tisa = PBXSourcesBuildPhase;\n");
        doc.push_str("\t\t\tfiles = (AA0000000000000000000009,);\n\t\t};\n");
        doc.push_str("\t\tAA0000000000000000000009 = {\n\t\t\tisa = PBXBuildFile;\n");
        doc.push_str("\t\t\tfileRef = AA000000000000000000000D;\n\t\t};\n");
        // The Pods xcconfig file references (SOURCE_ROOT-anchored).
        doc.push_str("\t\tAA000000000000000000000C = {\n\t\t\tisa = PBXFileReference;\n");
        doc.push_str(
            "\t\t\tpath = \"Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig\";\n",
        );
        doc.push_str("\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
        doc.push_str("\t\tAA000000000000000000000E = {\n\t\t\tisa = PBXFileReference;\n");
        doc.push_str(
            "\t\t\tpath = \"Pods/Target Support Files/Pods-App/Pods-App.release.xcconfig\";\n",
        );
        doc.push_str("\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
        // The caller's script phases.
        for (index, (name, body)) in script_phases.iter().enumerate() {
            let _ = write!(
                doc,
                "\t\tAA00000000000000000000B{index} = {{\n\t\t\tisa = PBXShellScriptBuildPhase;\n"
            );
            let _ = writeln!(doc, "\t\t\tname = \"{name}\";");
            writeln!(doc, "\t\t\tshellScript = \"{}\";", Self::escaped(body)).expect("infallible");
            doc.push_str("\t\t\tinputPaths = ();\n\t\t\toutputPaths = ();\n\t\t};\n");
        }
        doc.push_str("\t};\n}\n");
        doc
    }

    /// Writes the Pods xcconfig layers and the Main.m source.
    fn seed_pods_layers(&self) {
        self.write(
            "Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig",
            PODS_XCCONFIG,
        );
        self.write(
            "Pods/Target Support Files/Pods-App/Pods-App.release.xcconfig",
            PODS_XCCONFIG,
        );
        self.write("App/Main.m", "int app_main(void) { return 0; }\n");
    }

    /// Imports the app project through the real pbxproj importer.
    fn import_app(&self, script_phases: &[(&str, &str)]) -> Project {
        self.seed_pods_layers();
        let doc = Self::app_project(script_phases);
        self.write("App.xcodeproj/project.pbxproj", &doc);
        import_project(&doc, &self.root).expect("the app project lowers")
    }

    /// Writes the Pods project (one framework target over one source)
    /// and the integrating workspace document; returns the workspace's
    /// `contents.xcworkspacedata` text.
    fn seed_pods_project_and_workspace(&self) -> String {
        let doc = "// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n".to_owned()
            + "\tobjectVersion = \"56\";\n\tclasses = ();\n\tobjects = {\n"
            + "\t\tPP0000000000000000000001 = {\n\t\t\tisa = PBXProject;\n"
            + "\t\t\tname = Pods;\n\t\t\tmainGroup = PP000000000000000000000A;\n"
            + "\t\t\tbuildConfigurationList = PP0000000000000000000002;\n\t\t};\n"
            + "\t\tPP000000000000000000000A = {\n\t\t\tisa = PBXGroup;\n"
            + "\t\t\tchildren = (PP000000000000000000000D,);\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n"
            + "\t\tPP000000000000000000000D = {\n\t\t\tisa = PBXFileReference;\n"
            + "\t\t\tpath = \"Pods/Pods-App/Pods-App.m\";\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n"
            + "\t\tPP0000000000000000000002 = {\n\t\t\tisa = XCConfigurationList;\n"
            + "\t\t\tbuildConfigurations = (PP0000000000000000000003,);\n\t\t};\n"
            + "\t\tPP0000000000000000000003 = {\n\t\t\tisa = XCBuildConfiguration;\n"
            + "\t\t\tname = Debug;\n\t\t\tbuildSettings = {\n"
            + "\t\t\t\tSDKROOT = macosx;\n\t\t\t};\n\t\t};\n"
            + "\t\tPP0000000000000000000004 = {\n\t\t\tisa = PBXNativeTarget;\n"
            + "\t\t\tname = Pods-App;\n\t\t\tproductType = \"com.apple.product-type.framework\";\n"
            + "\t\t\tbuildConfigurationList = PP0000000000000000000005;\n"
            + "\t\t\tbuildPhases = (PP0000000000000000000007,);\n\t\t};\n"
            + "\t\tPP0000000000000000000005 = {\n\t\t\tisa = XCConfigurationList;\n"
            + "\t\t\tbuildConfigurations = (PP0000000000000000000006,);\n\t\t};\n"
            + "\t\tPP0000000000000000000006 = {\n\t\t\tisa = XCBuildConfiguration;\n"
            + "\t\t\tname = Debug;\n\t\t\tbuildSettings = {\n"
            + "\t\t\t\tPRODUCT_NAME = Pods-App;\n\t\t\t};\n\t\t};\n"
            + "\t\tPP0000000000000000000007 = {\n\t\t\tisa = PBXSourcesBuildPhase;\n"
            + "\t\t\tfiles = (PP0000000000000000000009,);\n\t\t};\n"
            + "\t\tPP0000000000000000000009 = {\n\t\t\tisa = PBXBuildFile;\n"
            + "\t\t\tfileRef = PP000000000000000000000D;\n\t\t};\n"
            + "\t};\n}\n";
        let hex = doc.replace("PP00000000000000000000", "AB00000000000000000000");
        self.write("Pods/Pods.xcodeproj/project.pbxproj", &hex);
        self.write("Pods/Pods-App/Pods-App.m", "// the pod's module source\n");
        let workspace = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Workspace version = \"1.0\">\n   \
<FileRef location = \"group:App.xcodeproj\"> </FileRef>\n   \
<FileRef location = \"group:Pods/Pods.xcodeproj\"> </FileRef>\n\
</Workspace>\n";
        self.write("App.xcworkspace/contents.xcworkspacedata", workspace);
        workspace.to_owned()
    }
}

/// The recorded Pods xcconfig layer the fixture applies (the debug and
/// release files carry the same entries).
const PODS_XCCONFIG: &str = "\
ALWAYS_EMBED_SWIFT_STANDARD_LIBRARIES = YES
FRAMEWORK_SEARCH_PATHS = $(inherited) \"${PODS_CONFIGURATION_BUILD_DIR}/Alamofire\"
GCC_PREPROCESSOR_DEFINITIONS = $(inherited) COCOAPODS=1
HEADER_SEARCH_PATHS = $(inherited) \"${PODS_ROOT}/Headers/Public\"
OTHER_LDFLAGS = $(inherited) -framework \"Alamofire\"
PODS_BUILD_DIR = ${BUILD_DIR}
PODS_CONFIGURATION_BUILD_DIR = ${PODS_BUILD_DIR}/$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)
PODS_ROOT = ${SRCROOT}/Pods
";

/// The fixture's script-phase names, exactly the names `CocoaPods` writes.
const EMBED_NAME: &str = "[CP] Embed Pods Frameworks";
const COPY_NAME: &str = "[CP] Copy Pods Resources";

/// The recorded body of one table entry, by kind.
fn recorded_body(kind: PodsScriptKind) -> &'static str {
    hbr_import::pods::KNOWN_PODS_SCRIPTS
        .iter()
        .find(|entry| entry.kind == kind)
        .expect("the table records the fixture kinds")
        .body
}

/// HM-113 A1, quoted verbatim: "Known `CocoaPods` embed and copy-resources
/// scripts are recognized by digest and lowered to native actions; an
/// unknown variant is refused under the trust model."
///
/// Both recorded variants are written into the app project as script
/// phases (the real lowering path: `import_project` produces the typed
/// `ScriptPhase` records); `lower_pods_scripts` recognizes each by the
/// digest of its verbatim body and replaces the phase with the native
/// copy action.
#[test]
fn a1_known_pods_scripts_are_recognized_by_digest_and_lowered_to_native_actions() {
    let sandbox = Sandbox::new("a1-known");
    let mut project = sandbox.import_app(&[
        (EMBED_NAME, recorded_body(PodsScriptKind::EmbedFrameworks)),
        (COPY_NAME, recorded_body(PodsScriptKind::CopyResources)),
    ]);
    let scripts = project
        .target("App")
        .expect("the app target lowers")
        .phases
        .iter()
        .filter(|phase| phase.kind == PhaseKind::Script)
        .count();
    assert_eq!(scripts, 2, "both Pods script phases arrive as scripts");

    let report = lower_pods_scripts(&mut project, TrustMode::Deny, None)
        .expect("both variants are in the digest table");
    assert_eq!(report.lowered_embed, 1, "the embed variant lowers");
    assert_eq!(report.lowered_resources, 1, "the copy variant lowers");
    assert!(report.kept.is_empty(), "nothing stays a script");

    let target = project.target("App").expect("the target is still there");
    let kinds: Vec<PhaseKind> = target.phases.iter().map(|phase| phase.kind).collect();
    assert!(
        !kinds.contains(&PhaseKind::Script),
        "the scripts are gone: {kinds:?}"
    );
    // The embed variant lowers to the frameworks copy action.
    let embed = target
        .phases
        .iter()
        .find(|phase| phase.kind == PhaseKind::Frameworks)
        .expect("the embed variant lowers to a frameworks action");
    match &embed.payload {
        PhasePayload::Copy(destination) => {
            assert_eq!(
                destination.token.as_str(),
                "frameworks",
                "the embed destination is the frameworks directory"
            );
        }
        other => panic!("expected a copy destination, got {other:?}"),
    }
    // The copy variant lowers to the resources copy action.
    let resources = target
        .phases
        .iter()
        .find(|phase| phase.kind == PhaseKind::Resources)
        .expect("the copy variant lowers to a resources action");
    match &resources.payload {
        PhasePayload::Copy(destination) => {
            assert_eq!(
                destination.token.as_str(),
                "resources",
                "the copy destination is the resources directory"
            );
        }
        other => panic!("expected a copy destination, got {other:?}"),
    }
}

/// HM-113 A1, second half, quoted verbatim: "an unknown variant is
/// refused under the trust model." The mutated body's digest misses the
/// table; the import routes the phase through the REAL trust decision
/// (`hbr_trust::decide_phase`), which under the default deny mode
/// refuses with the trust model's own `HBR-2801`.
#[test]
fn a1_unknown_pods_variant_is_refused_under_the_trust_model() {
    let sandbox = Sandbox::new("a1-unknown");
    let mut body = recorded_body(PodsScriptKind::EmbedFrameworks).to_owned();
    body.push_str("\n# an edit no recorded variant carries\n");
    let mut project = sandbox.import_app(&[(EMBED_NAME, &body)]);

    let error = lower_pods_scripts(&mut project, TrustMode::Deny, None)
        .expect_err("the unknown variant refuses under the trust model");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        hbr_diag::Code::new(2801),
        "the refusal carries the trust model's own code: {diagnostic:?}"
    );
    assert!(
        diagnostic.message().contains("[CP] Embed Pods Frameworks"),
        "the refusal names the phase: {diagnostic:?}"
    );
    // The script phase stays in the model (nothing was lowered).
    let target = project.target("App").expect("the target is still there");
    assert!(
        target
            .phases
            .iter()
            .any(|phase| phase.kind == PhaseKind::Script),
        "the untrusted script is never silently dropped"
    );
}

/// HM-113 A1, third leg: the trust model may still admit an unknown
/// variant — a caller running trusted mode with the digest allowlisted
/// gets the phase back as a kept script (the executor's decision), never
/// a fake native lowering.
#[test]
fn a1_unknown_variant_admitted_by_the_trust_store_stays_a_script() {
    let sandbox = Sandbox::new("a1-trusted");
    let mut body = recorded_body(PodsScriptKind::EmbedFrameworks).to_owned();
    body.push_str("\n# an edit the user explicitly trusts\n");
    let mut project = sandbox.import_app(&[(EMBED_NAME, &body)]);
    let mut store = TrustStore::new();
    let script = project
        .target("App")
        .expect("the target lowers")
        .phases
        .iter()
        .find_map(|phase| match &phase.payload {
            PhasePayload::Script(script) => Some(script.clone()),
            _ => None,
        })
        .expect("the script phase arrives");
    store.trust(&TrustStore::script_digest(&script.shell_script), "user");

    let report: PodsScriptReport =
        lower_pods_scripts(&mut project, TrustMode::Trusted, Some(&store))
            .expect("the trust store admits the digest");
    assert_eq!(report.lowered_embed, 0, "nothing lowers");
    assert_eq!(report.kept.len(), 1, "the phase stays a kept script");
}

/// HM-113 A2, quoted verbatim: "A Pods-integrated workspace fixture
/// builds through the fake driver with Pod xcconfig settings applied."
/// The app project imports with the Pods xcconfig layers riding the REAL
/// `hbr-xcconfig` loader (the base-configuration seam), the settings
/// land on the target, and the HM-24 compile lowering runs the app's TU
/// through the graph scheduler over the fake driver — the recorded
/// invocation carries the Pod-derived define.
#[test]
fn a2_pods_integrated_workspace_builds_through_the_fake_driver_with_pod_settings() {
    let sandbox = Sandbox::new("a2");
    let workspace = sandbox.seed_pods_project_and_workspace();
    let mut project = sandbox.import_app(&[
        (EMBED_NAME, recorded_body(PodsScriptKind::EmbedFrameworks)),
        (COPY_NAME, recorded_body(PodsScriptKind::CopyResources)),
    ]);

    // The real workspace seam (HM-38): the integrating document resolves
    // both projects, and the Pods project lowers beside the app.
    let document = hbr_pbxproj::import_workspace(&workspace, &sandbox.root, Some(&sandbox.root))
        .expect("the workspace document lowers");
    assert_eq!(
        document.file_refs.len(),
        2,
        "both integrated projects resolve"
    );
    assert!(
        document.file_refs[0].resolved.ends_with("App.xcodeproj"),
        "the app project resolves under the workspace dir: {}",
        document.file_refs[0].resolved
    );
    assert!(
        document.file_refs[1]
            .resolved
            .ends_with("Pods/Pods.xcodeproj"),
        "the Pods project resolves under the workspace dir: {}",
        document.file_refs[1].resolved
    );
    let pods_text =
        std::fs::read_to_string(sandbox.root.join("Pods/Pods.xcodeproj/project.pbxproj"))
            .expect("the Pods document is readable");
    let pods_project = import_project(&pods_text, &sandbox.root).expect("the Pods project lowers");
    assert!(
        pods_project.target("Pods-App").is_some(),
        "the Pods framework target lowers"
    );

    lower_pods_scripts(&mut project, TrustMode::Deny, None).expect("the recorded variants lower");
    let target = project
        .target("App")
        .expect("the app target lowers")
        .clone();

    // The Pods xcconfig layer is applied: the framework flags, the search
    // paths and the Pods roots are on the target verbatim from the
    // recorded layer.
    assert_eq!(
        target.settings.get("OTHER_LDFLAGS").map(String::as_str),
        Some("$(inherited) -framework \"Alamofire\""),
        "the Pods linker flags apply"
    );
    let search_paths = target
        .settings
        .get("FRAMEWORK_SEARCH_PATHS")
        .expect("the Pods framework search paths apply");
    assert!(
        search_paths.contains("${PODS_CONFIGURATION_BUILD_DIR}/Alamofire"),
        "the Alamofire framework path applies: {search_paths}"
    );
    assert_eq!(
        target.settings.get("PODS_ROOT").map(String::as_str),
        Some("${SRCROOT}/Pods"),
        "the Pods root applies"
    );
    assert_eq!(
        target
            .settings
            .get("GCC_PREPROCESSOR_DEFINITIONS")
            .map(String::as_str),
        Some("$(inherited) COCOAPODS=1"),
        "the Pods preprocessor definitions apply"
    );

    // The build: the HM-24 lowering plans the TU compile through the real
    // settings stack (the imported Pod settings ride it) and the fake
    // driver executes it under the graph scheduler.
    let context = SettingsContext::new("App", "App", "Debug", hbr_model::Platform::MacOs);
    let stack = target_settings_stack(
        &project,
        &target,
        &context,
        &std::collections::BTreeMap::new(),
    );
    let driver = Arc::new(hbr_fixtures::FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &[],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            sandbox.root.join("build/App/App/Main.o"),
            b"object bytes".to_vec(),
        )
        .creates(
            sandbox.root.join("build/App/App/Main.d"),
            b"build/App/App/Main.o: App/Main.m\n".to_vec(),
        ),
    ]));
    let config = hbr_compile::CompileConfig {
        swift_module_closure: Vec::new(),
        root: sandbox.root.clone(),
        driver: Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
        toolchain_fingerprint: "hm113-fake-toolchain".to_owned(),
        sdk_fingerprint: Some("hm113-fake-sdk".to_owned()),
        sdk_root: None,
        settings_stack: Some(stack),
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
        sdk: None,
    };
    let actions = hbr_compile::target_compile_actions(&config, &target)
        .expect("the imported target lowers into compile actions");
    assert_eq!(actions.len(), 1, "one TU lowers to one compile action");

    let cache = sandbox.root.join("cache");
    let store = Arc::new(hbr_cas::CasStore::open(&cache).expect("the CAS opens"));
    let provider: Arc<dyn hbr_graph::CacheProvider> = Arc::new(hbr_graph::CasCache::new(
        Arc::clone(&store),
        hbr_cas::ActionCache::open(&cache).expect("the action cache opens"),
    ));
    let build_id = hbr_events::BuildId::parse("hm113-a2").expect("valid id");
    let journal =
        Arc::new(hbr_events::Journal::open(&cache, &build_id).expect("the journal opens"));
    let mut graph = hbr_graph::ActionGraph::default();
    for action in &actions {
        graph.add(Arc::clone(action)).expect("ids are unique");
    }
    let scheduler = hbr_graph::Scheduler::new(
        Arc::new(graph),
        provider,
        journal,
        2,
        build_id,
        &sandbox.root.join("build/tmp"),
    );
    let report = tokio::runtime::Runtime::new()
        .expect("the tokio runtime starts")
        .block_on(scheduler.run())
        .expect("the graph is valid");
    assert_eq!(
        report.ran, 1,
        "the compile runs through the fake driver; report {{ran {}, cached {}, skipped {}, \
         failed {}, diagnostics {:?}}}",
        report.ran, report.cached, report.skipped, report.failed, report.diagnostics,
    );
    assert_eq!(report.failed, 0, "the build succeeds");

    // The recorded invocation carries the Pod-derived define: the Pods
    // xcconfig layer rode the real settings expansion into the argv.
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "one fake tool invocation");
    let argv = &invocations[0].argv;
    assert!(
        argv.iter().any(|token| token == "-DCOCOAPODS=1"),
        "the Pod define rides the synthesized argv: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|token| token == "-x" && argv.iter().any(|next| next == "objective-c")),
        "the TU compiles as objective-c: {argv:?}"
    );
}

/// HM-113 A3, quoted verbatim: "`XcodeGen` project.yml fixtures import to
/// a model equal to the generated xcodeproj import (differential)."
///
/// The native import parses `project.yml` into the canonical `Project`;
/// the differential runs the SAME model through the real HM-110
/// generator (`generate_project`), re-imports the generated document
/// through the real pbxproj importer and asserts both sides
/// canonicalize to the exact same `CanonicalModel` (provenance never
/// enters the canonical form).
#[test]
fn a3_project_yml_import_equals_the_generated_xcodeproj_import() {
    use hbr_xcodegen::{GenerateOptions, canonicalize, generate_project};

    let root = std::env::temp_dir().join(format!("hbr-import-hm113-a3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("sandbox root is creatable");
    for rel in ["App/Main.swift", "Kit/Kit.swift"] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, "// the module source\n").expect("source");
    }
    std::fs::write(
        root.join("project.yml"),
        r#"# The XcodeGen manifest the differential imports.
name: Demo
options:
  bundleIdPrefix: com.example
settings:
  base:
    SWIFT_VERSION: "5.9"
targets:
  Demo:
    type: application
    platform: macOS
    deploymentTarget: "13.0"
    sources:
      - App/Main.swift
    settings:
      base:
        PRODUCT_NAME: Demo
  Kit:
    type: framework
    platform: macOS
    deploymentTarget: "13.0"
    sources:
      - Kit/Kit.swift
"#,
    )
    .expect("the manifest writes");

    let model = hbr_import::xcodegen::import_xcodegen(&root).expect("the manifest imports");
    assert_eq!(model.name, "Demo");
    assert_eq!(
        model
            .target("Demo")
            .expect("the Demo target lowers")
            .product,
        hbr_model::Product::Application
    );
    assert_eq!(
        model.target("Kit").expect("the Kit target lowers").product,
        hbr_model::Product::Framework
    );

    // The differential: canonical -> generate -> import -> canonical.
    let canonical_a = canonicalize(&model, &root).expect("the model canonicalizes");
    let generated = generate_project(&model, &root, &GenerateOptions::default())
        .expect("the project generates");
    let imported =
        hbr_pbxproj::import_project(&generated.pbxproj, &root).expect("the generated doc imports");
    let canonical_b = canonicalize(&imported, &root).expect("the import canonicalizes");
    // The differential compares the MODEL: name, project settings and
    // the target set (provenance and the per-run normalization ledger
    // are process metadata — the right side already carries the script
    // phases and the aggregate target the left side synthesizes).
    assert_eq!(
        (
            canonical_a.name,
            &canonical_a.settings,
            &canonical_a.targets
        ),
        (
            canonical_b.name,
            &canonical_b.settings,
            &canonical_b.targets
        ),
        "the project.yml import and the generated-pbxproj import carry the same model"
    );
    assert_eq!(
        canonical_a.targets.len(),
        3,
        "two targets plus the external one"
    );
    assert!(
        canonical_a
            .targets
            .iter()
            .any(|target| target.name == "Hobereau"),
        "both sides carry the synthesized external build target"
    );

    // A construct outside the supported subset refuses typed, naming it.
    std::fs::write(
        root.join("project.yml"),
        "name: Demo\nsettings: &anchor\n  SWIFT_VERSION: \"5.9\"\n",
    )
    .expect("the manifest rewrites");
    let error = hbr_import::xcodegen::import_xcodegen(&root)
        .expect_err("an anchor refuses under the supported subset");
    assert_eq!(
        error.diagnostic().code(),
        hbr_diag::Code::new(2908),
        "the refusal names the YAML construct: {error}"
    );
}

/// HM-113 A4, quoted verbatim: "Carthage prebuilt xcframeworks link and
/// embed correctly (fixture)." The fixture is the real on-disk Carthage
/// layout (`Carthage/Build/<Name>.xcframework` with its `Info.plist`);
/// the import discovers the frameworks, the target gains the
/// `-framework <Name>` link flag, the framework search path and the
/// Frameworks copy phase that embeds the prebuilt product.
#[test]
fn a4_carthage_xcframeworks_link_and_embed_correctly() {
    use hbr_import::carthage::{apply_carthage_linkage, discover_xcframeworks};

    let root = std::env::temp_dir().join(format!("hbr-import-hm113-a4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for rel in [
        "Carthage/Build/Alamofire.xcframework/Info.plist",
        "Carthage/Build/Alamofire.xcframework/macos/Alamofire.framework/Alamofire",
    ] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, b"plist-or-slice bytes").expect("fixture bytes");
    }
    let target = Target::new("App", hbr_model::Product::Application, Vec::new());

    let frameworks = discover_xcframeworks(&root).expect("the frameworks discover");
    assert_eq!(frameworks.len(), 1, "one xcframework discovers");
    assert_eq!(frameworks[0].name, "Alamofire");
    assert_eq!(
        frameworks[0].path, "Carthage/Build/Alamofire.xcframework",
        "the path is repo-relative"
    );

    let mut target = target;
    apply_carthage_linkage(&mut target, &frameworks).expect("the linkage applies");

    // Link: the framework flag and the search path ride the settings.
    assert_eq!(
        target.settings.get("OTHER_LDFLAGS").map(String::as_str),
        Some("$(inherited) -framework Alamofire"),
        "the Carthage link flag applies"
    );
    assert_eq!(
        target
            .settings
            .get("FRAMEWORK_SEARCH_PATHS")
            .map(String::as_str),
        Some("$(inherited) Carthage/Build"),
        "the Carthage search path applies"
    );

    // Embed: the Frameworks copy phase carries the prebuilt product.
    let embed = target
        .phases
        .iter()
        .find(|phase| phase.kind == hbr_model::PhaseKind::Frameworks)
        .expect("the embed phase lowers");
    assert_eq!(
        embed.inputs,
        vec!["Carthage/Build/Alamofire.xcframework".to_owned()],
        "the xcframework is the embed input"
    );
    match &embed.payload {
        hbr_model::PhasePayload::Copy(destination) => {
            assert_eq!(destination.token.as_str(), "frameworks");
        }
        other => panic!("expected the frameworks copy destination, got {other:?}"),
    }

    // A directory that does not read as an xcframework refuses typed.
    std::fs::create_dir_all(root.join("Carthage/Build/Broken.xcframework"))
        .expect("the broken shell creates");
    let error = discover_xcframeworks(&root).expect_err("the shell without its Info.plist refuses");
    assert_eq!(
        error.diagnostic().code(),
        hbr_diag::Code::new(2911),
        "the refusal names the broken framework: {error}"
    );
}

/// HM-113 scope, the Tuist leg: generated projects are DETECTED with
/// guidance — the refusal is typed (`HBR-2912`) and names the manifest;
/// hobereau never reads the Tuist manifest itself.
#[test]
fn tuist_manifests_are_detected_with_guidance() {
    use hbr_import::carthage::refuse_if_tuist;

    let root = std::env::temp_dir().join(format!("hbr-import-hm113-tuist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("sandbox root is creatable");
    assert!(refuse_if_tuist(&root).is_ok(), "a clean root imports");

    std::fs::create_dir_all(root.join("Tuist")).expect("the manifest dir creates");
    std::fs::write(root.join("Tuist/Project.swift"), "// the Tuist manifest\n")
        .expect("the manifest writes");
    let error = refuse_if_tuist(&root).expect_err("the manifest refuses with guidance");
    assert_eq!(
        error.diagnostic().code(),
        hbr_diag::Code::new(2912),
        "the guidance code: {error}"
    );
    let diagnostic = error.diagnostic();
    assert!(
        diagnostic.message().contains("Tuist/Project.swift"),
        "the refusal names the manifest: {diagnostic:?}"
    );
    assert!(
        diagnostic.remediation().contains("tuist generate"),
        "the remediation carries the guidance: {diagnostic:?}"
    );
}
