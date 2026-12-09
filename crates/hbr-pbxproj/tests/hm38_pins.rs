//! HM-38 pins (milestones/HM-38.md): workspaces, schemes, destinations.
//!
//! Plan pins quoted verbatim in the comments above each test (A1-A4).
//! Goldens refresh ONLY with `HBR_UPDATE_GOLDENS=1` (§A.12 T2). Red first:
//! this file was written against the not-yet-existing v2 API
//! (`import_workspace`, `import_scheme`, `parse_destination`,
//! `implicit_schemes`, `scheme_build_order`, the `hbr_model::scheme`
//! records) and failed with unresolved imports before any implementation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_fixtures::{GoldenMode, golden_check_pretty_json};
use hbr_model::{Dependency, DestinationSpec, Product, Project, SchemeAction, Target};
use hbr_pbxproj::{
    SchemeReport, implicit_schemes, import_scheme, import_schemes_in, import_workspace,
    parse_destination, scheme_build_order,
};

/// A deterministic fixture root (never a fixed absolute path: the tree is
/// created fresh under the runner's temp dir and dropped by the caller).
fn fixture_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-pbxproj-hm38-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("fixture root creates");
    root
}

/// The A4 fixture project: an app, a library it depends on and a unit-test
/// bundle hosted by the app (`TEST_HOST`), the shape Xcode autocreates
/// schemes for.
fn fixture_project() -> Project {
    let app = Target::new(
        "App",
        Product::Application,
        vec!["src/app/main.swift".to_owned()],
    )
    .with_dep(Dependency::target("Lib"));
    let lib = Target::new(
        "Lib",
        Product::StaticLib,
        vec!["src/lib/lib.swift".to_owned()],
    );
    let tests = Target::new(
        "AppTests",
        Product::TestBundle,
        vec!["tests/app/AppTests.swift".to_owned()],
    )
    .with_dep(Dependency::target("App"))
    .with_settings(BTreeMap::from([(
        "TEST_HOST".to_owned(),
        "$(BUILT_PRODUCTS_DIR)/App.app/Contents/MacOS/App".to_owned(),
    )]));
    Project::new("WorkspaceApp")
        .with_target(app)
        .with_target(lib)
        .with_target(tests)
}

/// The shared scheme document: the app scheme with a deliberately
/// non-graph build order ([App, Lib] while App depends on Lib), a test
/// action with args/env/coverage, a launch action and an archive action.
/// The document head: the root element and the `BuildAction` with the two
/// entries (the app and the library, deliberately out of graph order).
const SCHEME_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme
   LastUpgradeVersion = "1500"
   version = "1.7">
   <BuildAction
      parallelizeBuildables = "YES"
      buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry
            buildForTesting = "YES"
            buildForRunning = "YES"
            buildForProfiling = "YES"
            buildForArchiving = "YES"
            buildForAnalyzing = "YES">
            <BuildableReference
               BlueprintIdentifier = "AF0000000000000000000001"
               BuildableName = "App.app"
               BlueprintName = "App"
               ReferencedContainer = "container:App.xcodeproj">
         </BuildableReference>
         </BuildActionEntry>
         <BuildActionEntry
            buildForTesting = "YES"
            buildForRunning = "YES"
            buildForProfiling = "YES"
            buildForArchiving = "NO"
            buildForAnalyzing = "YES">
            <BuildableReference
               BlueprintIdentifier = "AA0000000000000000000002"
               BuildableName = "libLib.a"
               BlueprintName = "Lib"
               ReferencedContainer = "container:App.xcodeproj">
         </BuildableReference>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
"#;

/// The document tail: the `TestAction`, the `LaunchAction` and the
/// `ArchiveAction` (the typed-record surface the golden pins).
const SCHEME_TAIL: &str = r#"   <TestAction
      buildConfiguration = "Debug"
      selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB"
      selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB"
      shouldUseLaunchSchemeArgsEnv = "YES"
      shouldAutocreateTestPlan = "YES"
      codeCoverageEnabled = "YES"
      enableAddressSanitizer = "NO"
      enableThreadSanitizer = "NO"
      enableUBSanitizer = "NO"
      enableZombieObjects = "NO">
      <Testables>
         <TestableReference
            skipped = "NO">
            <BuildableReference
               BlueprintIdentifier = "AA0000000000000000000003"
               BuildableName = "AppTests.xctest"
               BlueprintName = "AppTests"
               ReferencedContainer = "container:App.xcodeproj">
         </BuildableReference>
         </TestableReference>
      </Testables>
      <CommandLineArguments>
         <CommandLineArgument
            argument = "--uitest"
            isEnabled = "YES">
         </CommandLineArgument>
      </CommandLineArguments>
      <EnvironmentVariables>
         <EnvironmentVariable
            key = "HBR_MODE"
            value = "fast"
            isEnabled = "NO">
         </EnvironmentVariable>
      </EnvironmentVariables>
   </TestAction>
   <LaunchAction
      buildConfiguration = "Debug"
      selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB"
      selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB"
      launchStyle = "0"
      useCustomWorkingDirectory = "NO"
      ignoresPersistentStateOnLaunch = "NO"
      debugDocumentVersioning = "YES"
      debugServiceExtension = "internal"
      allowLocationSimulation = "YES"
      enableAddressSanitizer = "YES">
      <BuildableProductRunnable
         runnableDebuggingMode = "0">
         <BuildableReference
            BlueprintIdentifier = "AF0000000000000000000001"
            BuildableName = "App.app"
            BlueprintName = "App"
            ReferencedContainer = "container:App.xcodeproj">
         </BuildableReference>
      </BuildableProductRunnable>
      <CommandLineArguments>
         <CommandLineArgument
            argument = "--verbose"
            isEnabled = "NO">
         </CommandLineArgument>
      </CommandLineArguments>
      <EnvironmentVariables>
         <EnvironmentVariable
            key = "PATH_PREFIX"
            value = "/opt/tools/bin"
            isEnabled = "YES">
         </EnvironmentVariable>
      </EnvironmentVariables>
   </LaunchAction>
   <ArchiveAction
      buildConfiguration = "Release"
      revealArchiveInOrganizer = "YES"
      customArchiveName = "Nightly">
   </ArchiveAction>
   <ProfileAction
      savedToolIdentifier = ""
      useCustomWorkingDirectory = "NO"
      debugDocumentVersioning = "YES"
      shouldUseLaunchSchemeArgsEnv = "YES">
   </ProfileAction>
</Scheme>
"#;

fn app_scheme_xml() -> String {
    format!("{SCHEME_HEAD}{SCHEME_TAIL}")
}

/// The A1 workspace document: the four location kinds plus a nested group
/// (the scope's "contents.xcworkspacedata `FileRef` locations (group,
/// container, absolute, self), nested groups").
fn workspace_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<Workspace
   version = "1.0">
   <FileRef
      location = "group:App/App.xcodeproj">
   </FileRef>
   <FileRef
      location = "container:Lib/Lib.xcodeproj">
   </FileRef>
   <FileRef
      location = "absolute:/opt/vendor/Vendor.xcodeproj">
   </FileRef>
   <FileRef
      location = "self:">
   </FileRef>
   <Group
      location = "group:Feature">
      <FileRef
         location = "group:Feature.xcodeproj">
      </FileRef>
   </Group>
</Workspace>
"#
    .to_owned()
}

/// ---------------------------------------------------------------------------
/// A1: "Workspace file refs resolve to project paths for group, container,
/// absolute and self locations."
/// ---------------------------------------------------------------------------
#[test]
fn a1_workspace_file_refs_resolve_to_project_paths_for_every_location_kind() {
    let root = fixture_root("a1");
    let workspace_dir = root.join("Demo.xcworkspace");
    std::fs::create_dir_all(&workspace_dir).expect("workspace dir");
    let container_dir = root.join("Self.xcodeproj");
    std::fs::create_dir_all(&container_dir).expect("container dir");

    let document = import_workspace(&workspace_xml(), &workspace_dir, Some(&container_dir))
        .expect("the workspace document parses and resolves");
    let resolved = document
        .file_refs
        .iter()
        .map(|reference| reference.resolved.clone())
        .collect::<Vec<_>>();

    // group: anchors at the workspace's directory.
    assert_eq!(
        resolved[0],
        workspace_dir.join("App/App.xcodeproj").to_string_lossy(),
        "group: locations resolve against the workspace directory"
    );
    // container: anchors at the owning container (the project that embeds
    // or lists the workspace).
    assert_eq!(
        resolved[1],
        container_dir.join("Lib/Lib.xcodeproj").to_string_lossy(),
        "container: locations resolve against the container root"
    );
    // absolute: stays verbatim (never tokenized, the HM-36 decision 5
    // precedent) and never escapes through the resolver.
    assert_eq!(resolved[2], "/opt/vendor/Vendor.xcodeproj");
    // self: with an empty path names the container project itself.
    assert_eq!(resolved[3], container_dir.to_string_lossy());
    // The nested group's group: location chains onto its parent's.
    assert_eq!(
        resolved[4],
        workspace_dir
            .join("Feature/Feature.xcodeproj")
            .to_string_lossy(),
        "a FileRef inside a Group resolves against the group's location"
    );
    for path in &resolved {
        assert!(
            Path::new(path).is_absolute() || path.contains("Demo.xcworkspace"),
            "every resolution renders a usable project path: {path}"
        );
    }

    // The kinds are typed, not strings: the document records which of the
    // four locations each ref used (consumers reject absolute: for keys).
    assert!(document.file_refs[2].location.is_absolute());

    // Fail closed: a location prefix outside the four mapped kinds is a
    // registered diagnostic, never a silent skip (P2).
    let unknown = r#"<?xml version="1.0" encoding="UTF-8"?>
<Workspace version = "1.0">
   <FileRef location = "developer:Templates/App.xctemplate"> </FileRef>
</Workspace>
"#;
    let error = import_workspace(unknown, &workspace_dir, Some(&container_dir))
        .expect_err("an unknown location prefix refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0432",
        "the unknown workspace location is a registered HBR diagnostic"
    );
    assert!(
        error.to_string().contains("developer"),
        "{error} names the schema"
    );

    // Fail closed: a group: path escaping the workspace root is refused.
    let escaping = r#"<?xml version="1.0" encoding="UTF-8"?>
<Workspace version = "1.0">
   <FileRef location = "group:../outside/App.xcodeproj"> </FileRef>
</Workspace>
"#;
    let error = import_workspace(escaping, &workspace_dir, Some(&container_dir))
        .expect_err("an escaping group location refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0432", "{error}");

    // Fail closed: container:/self: without a container root is refused.
    let error = import_workspace(&workspace_xml(), &workspace_dir, None)
        .expect_err("a container location without a container root refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0432", "{error}");
}

/// ---------------------------------------------------------------------------
/// A2: "A scheme's `BuildAction` orders targets by the dependency graph and
/// honors buildFor flags."
/// ---------------------------------------------------------------------------
#[test]
fn a2_build_action_orders_targets_by_the_dependency_graph_and_honors_build_for_flags() {
    let project = fixture_project();
    let (scheme, report) = import_scheme("App", &app_scheme_xml()).expect("the scheme parses");
    assert!(
        report.unknown_actions.contains("ProfileAction"),
        "unconsumed Xcode actions are recorded, not fatal (ADR-0017 decision 3 precedent)"
    );

    // Graph ordering: App depends on Lib, Lib on Core-like deps — here the
    // entries are [App, Lib] in document order, but App depends on Lib, so
    // the build plan puts Lib first (dependencies build before dependents).
    let testing = scheme_build_order(&scheme, SchemeAction::Testing, &project)
        .expect("the testing plan resolves");
    let testing_names = testing
        .iter()
        .map(|target| target.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        testing_names,
        vec!["Lib", "App"],
        "the plan orders by the dependency graph, not the entry order"
    );

    // buildFor flags: Lib's entry carries buildForArchiving = NO, so the
    // archive plan drops it as an entry but still builds it as App's
    // dependency (buildImplicitDependencies = YES semantics).
    let archiving = scheme_build_order(&scheme, SchemeAction::Archiving, &project)
        .expect("the archive plan resolves");
    let archiving_names = archiving
        .iter()
        .map(|target| target.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        archiving_names,
        vec!["Lib", "App"],
        "the dependency still builds; the entry list for the action is filtered by flags"
    );
    let entries = scheme
        .targets_for(SchemeAction::Archiving)
        .into_iter()
        .map(|reference| reference.blueprint_name.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        entries,
        vec!["App"],
        "the archiving ENTRY list honors buildForArchiving = NO"
    );

    // An entry naming no target of the project fails closed (HBR-0429).
    let ghost = app_scheme_xml().replace("BlueprintName = \"Lib\"", "BlueprintName = \"Ghost\"");
    let (ghost_scheme, _) = import_scheme("App", &ghost).expect("the ghost scheme parses");
    let error = scheme_build_order(&ghost_scheme, SchemeAction::Testing, &project)
        .expect_err("an entry naming no target refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0429",
        "the unknown scheme entry is a registered HBR diagnostic"
    );
    assert!(error.to_string().contains("Ghost"), "{error}");

    // A cycle in the closure fails closed with its path (HBR-0430).
    let cycled = Project::new("Cycled")
        .with_target(
            Target::new("A", Product::Application, vec!["a.swift".to_owned()])
                .with_dep(Dependency::target("B")),
        )
        .with_target(
            Target::new("B", Product::StaticLib, vec!["b.swift".to_owned()])
                .with_dep(Dependency::target("A")),
        );
    let (cycle_scheme, _) = import_scheme("A", &minimal_scheme_xml("A", "A")).expect("parses");
    let error = scheme_build_order(&cycle_scheme, SchemeAction::Testing, &cycled)
        .expect_err("a cycle in the closure refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0430", "{error}");
}

/// A minimal scheme document naming one target (the implicit-scheme shape
/// Xcode writes).
fn minimal_scheme_xml(name: &str, target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion = "1500" version = "1.7">
   <BuildAction parallelizeBuildables = "YES" buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry
            buildForTesting = "YES"
            buildForRunning = "YES"
            buildForProfiling = "YES"
            buildForArchiving = "YES"
            buildForAnalyzing = "YES">
            <BuildableReference
               BlueprintIdentifier = "AF0000000000000000000001"
               BuildableName = "{target}.product"
               BlueprintName = "{target}"
               ReferencedContainer = "container:Proj.xcodeproj">
         </BuildableReference>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
</Scheme>
"#
    )
    .replace(
        "Scheme LastUpgradeVersion",
        &format!("Scheme Name = \"{name}\" LastUpgradeVersion"),
    )
}

/// ---------------------------------------------------------------------------
/// A3: "xcodebuild-style -destination strings parse to `DestinationSpec`;
/// unknown keys produce a diagnostic."
/// ---------------------------------------------------------------------------
#[test]
fn a3_destination_strings_parse_to_destination_specs_and_unknown_keys_refuse() {
    // The canonical form: comma-separated key=value pairs, quoted or not.
    let spec = parse_destination("platform=iOS Simulator,name=iPhone 15,OS=latest")
        .expect("the simulator destination parses");
    assert_eq!(spec.platform.as_deref(), Some("iOS Simulator"));
    assert_eq!(spec.name.as_deref(), Some("iPhone 15"));
    assert_eq!(spec.os.as_deref(), Some("latest"));
    assert!(!spec.generic);
    assert_eq!(
        spec.render(),
        "platform=iOS Simulator,name=iPhone 15,OS=latest"
    );

    // The generic form names a platform without a concrete device.
    let generic = parse_destination("generic/platform=iOS").expect("the generic form parses");
    assert!(generic.generic);
    assert_eq!(generic.platform.as_deref(), Some("iOS"));
    assert_eq!(generic.render(), "generic/platform=iOS");

    // The Catalyst form rides the variant key; arch rides its own.
    let catalyst =
        parse_destination("platform=macOS,variant=Mac Catalyst,arch=arm64").expect("parses");
    assert_eq!(catalyst.platform.as_deref(), Some("macOS"));
    assert_eq!(catalyst.variant.as_deref(), Some("Mac Catalyst"));
    assert_eq!(catalyst.arch.as_deref(), Some("arm64"));

    // Single-quoted strings arrive the way shells pass them.
    let quoted = parse_destination("'platform=iOS Simulator,name=iPhone 15'").expect("parses");
    assert_eq!(quoted.platform.as_deref(), Some("iOS Simulator"));

    // Unknown keys produce a diagnostic (A3's refusal half).
    let error =
        parse_destination("platform=iOS,bogus=1").expect_err("an unknown destination key refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0435",
        "the unknown destination key is a registered HBR diagnostic"
    );
    assert!(error.to_string().contains("bogus"), "{error} names the key");

    // Malformed specifiers fail closed too: a bare key with no `=`.
    let error = parse_destination("platform").expect_err("a key without a value refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0436", "{error}");
    let error = parse_destination("").expect_err("an empty specifier refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0436", "{error}");
    let error = parse_destination("platform=iOS,platform=iOS Simulator")
        .expect_err("a duplicate key refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0436", "{error}");
}

/// ---------------------------------------------------------------------------
/// A4: "Implicit schemes match Xcode's autocreation rules for the
/// fixtures."
/// ---------------------------------------------------------------------------
#[test]
fn a4_implicit_schemes_match_xcodes_autocreation_rules_for_the_fixtures() {
    let project = fixture_project();
    let schemes = implicit_schemes(&project);
    let names = schemes
        .iter()
        .map(|scheme| scheme.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec!["App", "AppTests", "Lib"],
        "one implicit scheme per target, sorted by name (deterministic)"
    );
    assert!(
        schemes.iter().all(|scheme| scheme.implicit),
        "derived schemes carry the implicit flag"
    );

    // The app's scheme: builds itself, tests its hosted test bundles,
    // runs itself, archives itself (the autocreated shape).
    let app = schemes
        .iter()
        .find(|scheme| scheme.name == "App")
        .expect("app scheme");
    let app_entries = app
        .build
        .entries
        .iter()
        .map(|entry| entry.reference.blueprint_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        app_entries,
        vec!["App"],
        "the build action carries the target itself"
    );
    let test = app
        .test
        .as_ref()
        .expect("the hosted app gains a test action");
    let testables = test
        .testables
        .iter()
        .map(|testable| testable.reference.blueprint_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        testables,
        vec!["AppTests"],
        "the unit-test bundle hosted by the app lands in the app scheme's test action"
    );
    let launch = app
        .launch
        .as_ref()
        .expect("an application gains a launch action");
    let runnable = launch
        .runnable
        .as_ref()
        .expect("the launch action runs the app");
    assert_eq!(runnable.blueprint_name, "App");
    let archive = app
        .archive
        .as_ref()
        .expect("every target gains an archive action");
    assert_eq!(archive.build_configuration, "Release");
    assert!(
        app.build.entries[0]
            .build_for
            .allows(SchemeAction::Archiving)
    );

    // The library's scheme: builds and archives; no testables, no launch.
    let lib = schemes
        .iter()
        .find(|scheme| scheme.name == "Lib")
        .expect("lib scheme");
    assert!(lib.test.is_none(), "a library hosts no tests");
    assert!(lib.launch.is_none(), "a library cannot run");

    // The unit-test bundle's scheme: Xcode "creates a scheme configured to
    // run the unit tests in that target" (archived Apple UnitTesting guide).
    let tests = schemes
        .iter()
        .find(|scheme| scheme.name == "AppTests")
        .expect("tests scheme");
    let test = tests
        .test
        .as_ref()
        .expect("the test bundle's scheme tests itself");
    let testables = test
        .testables
        .iter()
        .map(|testable| testable.reference.blueprint_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(testables, vec!["AppTests"]);
    assert!(
        tests.launch.is_none(),
        "a test bundle has no launch runnable"
    );
}

/// Scope (the A4 fixture's negative half): a test bundle whose `TEST_HOST`
/// names no other target never appears in another target's test action —
/// the hosted-testables rule is the `TEST_HOST` setting, not bare
/// dependency edges.
#[test]
fn an_unhosted_test_bundle_is_not_grafted_into_other_schemes() {
    let unhosted = Project::new("Solo")
        .with_target(Target::new(
            "App",
            Product::Application,
            vec!["a.swift".to_owned()],
        ))
        .with_target(
            Target::new("SoloTests", Product::TestBundle, vec!["t.swift".to_owned()])
                .with_dep(Dependency::target("App")),
        );
    let schemes = implicit_schemes(&unhosted);
    let app = schemes
        .iter()
        .find(|scheme| scheme.name == "App")
        .expect("app scheme");
    assert!(
        app.test.is_none(),
        "a test bundle without `TEST_HOST` never appears in another target's test action"
    );
}

/// ---------------------------------------------------------------------------
/// Scope: "xcuserdata ignored by default" — only the shared scheme storage
/// imports.
/// ---------------------------------------------------------------------------
#[test]
fn scheme_storage_imports_shared_and_ignores_xcuserdata() {
    let root = fixture_root("storage");
    let schemes_dir = root.join("Proj.xcodeproj/xcshareddata/xcschemes");
    std::fs::create_dir_all(&schemes_dir).expect("shared schemes dir");
    let user_dir = root.join("Proj.xcodeproj/xcuserdata/dev.xcuserdata");
    std::fs::create_dir_all(&user_dir).expect("user schemes dir");
    std::fs::write(schemes_dir.join("App.xcscheme"), app_scheme_xml()).expect("shared scheme");
    std::fs::write(
        user_dir.join("Private.xcscheme"),
        minimal_scheme_xml("Private", "App"),
    )
    .expect("user scheme");
    std::fs::write(schemes_dir.join("Notes.txt"), "not a scheme").expect("stray file");

    let schemes = import_schemes_in(&root.join("Proj.xcodeproj")).expect("the storage imports");
    let names = schemes
        .iter()
        .map(|(scheme, _)| scheme.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec!["App"],
        "xcuserdata is ignored by default; only xcshareddata/xcschemes imports"
    );

    // Fail closed: a malformed scheme document is a typed diagnostic.
    let error =
        import_scheme("Broken", "<Scheme><BuildAction>").expect_err("malformed XML refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0433",
        "a malformed scheme document is a registered HBR diagnostic"
    );

    // Fail closed: a BuildActionEntry without its BuildableReference.
    let error = import_scheme(
        "Broken",
        r#"<Scheme><BuildAction><BuildActionEntries><BuildActionEntry
            buildForTesting = "YES"/></BuildActionEntries></BuildAction></Scheme>"#,
    )
    .expect_err("an entry without a reference refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0434", "{error}");
}

/// ---------------------------------------------------------------------------
/// T2 golden: the scheme-rich workspace dump — the imported typed scheme
/// (args, env, coverage, sanitizers), the implicit schemes and the
/// `DestinationSpec` records all appear in the schema-versioned dump.
/// ---------------------------------------------------------------------------
#[test]
fn golden_hm38_scheme_rich_dump_is_stable() {
    let (scheme, SchemeReport { unknown_actions }) =
        import_scheme("App", &app_scheme_xml()).expect("the scheme parses");
    assert_eq!(unknown_actions.len(), 1);

    let destination =
        parse_destination("platform=iOS Simulator,name=iPhone 15,OS=latest").expect("parses");

    // The imported scheme AND the fixture project's derived (implicit)
    // schemes ride one dump — the golden pins both shapes (the dump sorts
    // them by name).
    let mut workspace = hbr_model::Workspace::new().with_project(fixture_project());
    workspace = workspace.with_scheme(scheme);
    for derived in implicit_schemes(&fixture_project()) {
        workspace = workspace.with_scheme(derived);
    }
    let mut value = workspace.dump_value();
    // The parsed DestinationSpec rides the dump as the parsed record it is
    // (the hand-built JSON shape the model dump contract uses).
    value["destinations"] = serde_json::json!([{
        "platform": destination.platform,
        "generic": destination.generic,
        "variant": destination.variant,
        "arch": destination.arch,
        "device": destination.device,
        "name": destination.name,
        "id": destination.id,
        "os": destination.os,
    }]);

    let golden_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm38_scheme_v1.json");
    golden_check_pretty_json(&golden_path, &value, GoldenMode::from_env())
        .expect("the scheme-rich dump golden holds");
}

/// ---------------------------------------------------------------------------
/// T1: the additive-dump contract — a workspace without schemes dumps
/// byte-identically to the pre-HM-38 shape (the HM-37 `build_rules` rule).
/// ---------------------------------------------------------------------------
#[test]
fn a_workspace_without_schemes_dumps_as_before() {
    let workspace = hbr_model::Workspace::new().with_project(fixture_project());
    let dump = workspace.dump_json();
    assert!(
        !dump.contains("\"schemes\""),
        "the additive schema rule: no schemes key unless a scheme lowers"
    );
    assert!(dump.contains("hbr-model-workspace/v1"));
}

/// ---------------------------------------------------------------------------
/// T1: the `DestinationSpec` record round-trips through its rendering (the
/// record is data in hbr-model; the string parser is the importer seam).
/// ---------------------------------------------------------------------------
#[test]
fn destination_specs_render_deterministically() {
    let spec = DestinationSpec {
        platform: Some("macOS".to_owned()),
        variant: Some("Mac Catalyst".to_owned()),
        ..DestinationSpec::default()
    };
    assert_eq!(spec.render(), "platform=macOS,variant=Mac Catalyst");
    let spec = DestinationSpec {
        generic: true,
        platform: Some("iOS".to_owned()),
        ..DestinationSpec::default()
    };
    assert_eq!(spec.render(), "generic/platform=iOS");
}
