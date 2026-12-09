//! HM-38 example (milestones/HM-38.md: "runnable demo of the capability;
//! uses fakes on Linux"): import a `contents.xcworkspacedata` workspace
//! document (the four `location` kinds of A1), an `.xcscheme` (Build/Test/
//! Launch/Archive actions into the typed `hbr-model::Scheme`), order its
//! build plan by the dependency graph (A2), derive the implicit schemes
//! of a lowered project (A4) and parse `-destination` strings (A3).
//!
//! The fail-closed paths are demonstrated the way the HM-37 example does
//! it: an unknown workspace location prefix refuses with `HBR-0432`, a
//! malformed scheme document refuses with `HBR-0433`, a `BuildActionEntry`
//! without its `BuildableReference` refuses with `HBR-0434`, and an unknown
//! `-destination` key refuses with `HBR-0435`.
//!
//! Run with: `cargo run -p hbr-pbxproj --example scheme_dump`

use std::path::Path;

use hbr_model::{SanitizerKind, SchemeAction};
use hbr_pbxproj::{
    implicit_schemes, import_project_str, import_scheme, import_schemes_in, import_workspace,
    parse_destination, scheme_build_order,
};

/// The demo workspace document: the four location kinds plus a nested
/// group (the A1 fixture).
const WORKSPACE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
"#;

/// The demo scheme document: two entries (the app and the library it
/// depends on, deliberately out of graph order), a test action with
/// args/env/coverage, a launch action and an archive action.
const SCHEME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
   <TestAction
      buildConfiguration = "Debug"
      shouldUseLaunchSchemeArgsEnv = "YES"
      codeCoverageEnabled = "YES"
      enableThreadSanitizer = "YES">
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
   </LaunchAction>
   <ArchiveAction
      buildConfiguration = "Release"
      revealArchiveInOrganizer = "YES"
      customArchiveName = "Nightly">
   </ArchiveAction>
</Scheme>
"#;

/// The demo pbxproj: an application that depends on a static library, the
/// graph the scheme's build plan orders by (A2).
const PROJECT: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "77";
	classes = ();
	objects = {
		AB0000000000000000000001 = {
			isa = PBXProject;
			name = "Demo";
			mainGroup = AE0000000000000000000001;
			buildConfigurationList = AC0000000000000000000001;
		};
		AC0000000000000000000001 = {
			isa = XCConfigurationList;
			buildConfigurations = (AD0000000000000000000001,);
		};
		AD0000000000000000000001 = {
			isa = XCBuildConfiguration;
			name = Debug;
			buildSettings = {
				SDKROOT = macosx;
			};
		};
		AE0000000000000000000001 = {
			isa = PBXGroup;
			children = ();
			sourceTree = "<group>";
		};
		AF0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "App";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AC0000000000000000000001;
			buildPhases = ();
			dependencies = (AD00000000000000000000D1,);
		};
		AD00000000000000000000D1 = {
			isa = PBXTargetDependency;
			target = AA0000000000000000000002;
		};
		AA0000000000000000000002 = {
			isa = PBXNativeTarget;
			name = "Lib";
			productType = "com.apple.product-type.library.static";
			buildConfigurationList = AC0000000000000000000001;
			buildPhases = ();
		};
		AA0000000000000000000003 = {
			isa = PBXNativeTarget;
			name = "AppTests";
			productType = "com.apple.product-type.bundle.unit-test";
			buildConfigurationList = AC0000000000000000000002;
			buildPhases = ();
			dependencies = (AD00000000000000000000D2,);
		};
		AC0000000000000000000002 = {
			isa = XCConfigurationList;
			buildConfigurations = (AD0000000000000000000002,);
		};
		AD0000000000000000000002 = {
			isa = XCBuildConfiguration;
			name = Debug;
			buildSettings = {
				SDKROOT = macosx;
				TEST_HOST = "$(BUILT_PRODUCTS_DIR)/App.app/Contents/MacOS/App";
			};
		};
		AD00000000000000000000D2 = {
			isa = PBXTargetDependency;
			target = AF0000000000000000000001;
		};
	};
}
"#;

fn main() {
    // The demo anchors the roots at a scratch pair of directories (the
    // faked-on-Linux shape: the resolution is pure path math, nothing is
    // read).
    let root = std::env::temp_dir().join("hbr-pbxproj-scheme-dump");
    let _ = std::fs::remove_dir_all(&root);
    let workspace_dir = root.join("Demo.xcworkspace");
    let container_dir = root.join("App.xcodeproj");
    std::fs::create_dir_all(&workspace_dir).expect("workspace dir creates");
    std::fs::create_dir_all(&container_dir).expect("container dir creates");

    demo_workspace(&workspace_dir, &container_dir);
    let project = demo_scheme_and_plan();
    demo_implicit_schemes(&project);
    demo_destinations();
    demo_gates(&workspace_dir, &container_dir);
    demo_storage(&root);
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// A1: the workspace document resolves every `FileRef` to a project path.
fn demo_workspace(workspace_dir: &Path, container_dir: &Path) {
    println!("== the workspace document (A1) ==");
    let document =
        import_workspace(WORKSPACE, workspace_dir, Some(container_dir)).expect("resolves");
    for reference in &document.file_refs {
        let kind = match &reference.location {
            hbr_pbxproj::WorkspaceLocation::Group { .. } => "group",
            hbr_pbxproj::WorkspaceLocation::Container { .. } => "container",
            hbr_pbxproj::WorkspaceLocation::Absolute { .. } => "absolute",
            hbr_pbxproj::WorkspaceLocation::SelfRef { .. } => "self",
        };
        println!("  {kind:>8} -> {}", reference.resolved);
    }
}

/// A2: the scheme document lowers into the typed records.
fn demo_scheme_and_plan() -> hbr_model::Project {
    println!("\n== the scheme document (A2) ==");
    let (scheme, report) = import_scheme("App", SCHEME).expect("the scheme lowers");
    println!(
        "  name: {} (version {:?}, LastUpgradeVersion {:?})",
        scheme.name, scheme.version, scheme.last_upgrade_version
    );
    println!(
        "  build: parallelize={} implicit-deps={}",
        scheme.build.parallelize_buildables, scheme.build.build_implicit_dependencies
    );
    for entry in &scheme.build.entries {
        println!(
            "    entry {}: testing={} running={} profiling={} archiving={} analyzing={}",
            entry.reference.blueprint_name,
            entry.build_for.allows(SchemeAction::Testing),
            entry.build_for.allows(SchemeAction::Running),
            entry.build_for.allows(SchemeAction::Profiling),
            entry.build_for.allows(SchemeAction::Archiving),
            entry.build_for.allows(SchemeAction::Analyzing),
        );
    }
    if let Some(test) = &scheme.test {
        demo_test_action(test);
    }
    if let Some(launch) = &scheme.launch {
        println!(
            "  launch: config={} runnable={:?} asan={}",
            launch.build_configuration,
            launch
                .runnable
                .as_ref()
                .map(|runnable| runnable.blueprint_name.as_str()),
            launch.sanitizers.enabled(SanitizerKind::Address),
        );
    }
    if let Some(archive) = &scheme.archive {
        println!(
            "  archive: config={} custom-name={:?}",
            archive.build_configuration, archive.custom_archive_name
        );
    }
    println!("  recorded (not consumed): {:?}", report.unknown_actions);

    // The build plan orders by the dependency graph, flags honored.
    let project = import_project_str(PROJECT).expect("the project lowers");
    let testing = scheme_build_order(&scheme, SchemeAction::Testing, &project)
        .expect("the testing plan resolves");
    let archiving = scheme_build_order(&scheme, SchemeAction::Archiving, &project)
        .expect("the archive plan resolves");
    println!("\n== the build plan (A2) ==");
    println!(
        "  testing:  {:?}",
        testing
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
    );
    println!(
        "  archiving: {:?} (the Lib entry's buildForArchiving = NO drops it as an entry; \
         App's dependency on Lib keeps it in the plan)",
        archiving
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
    );
    project
}

/// The test action's testables, arguments and environment.
fn demo_test_action(test: &hbr_model::TestAction) {
    println!(
        "  test: config={} coverage={} tsan={}",
        test.build_configuration,
        test.coverage,
        test.sanitizers.enabled(SanitizerKind::Thread)
    );
    for testable in &test.testables {
        println!(
            "    testable {} skipped={}",
            testable.reference.blueprint_name, testable.skipped
        );
    }
    for argument in &test.arguments {
        println!(
            "    arg {:?} enabled={}",
            argument.argument, argument.enabled
        );
    }
    for variable in &test.environment {
        println!(
            "    env {}={:?} enabled={}",
            variable.key, variable.value, variable.enabled
        );
    }
}

/// A4: the implicit schemes of the lowered project.
fn demo_implicit_schemes(project: &hbr_model::Project) {
    println!("\n== the implicit schemes (A4) ==");
    for derived in implicit_schemes(project) {
        let testables = derived.test.as_ref().map_or_else(
            || "-".to_owned(),
            |test| {
                test.testables
                    .iter()
                    .map(|testable| testable.reference.blueprint_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        );
        println!(
            "  {} (implicit): build {:?}, testables [{}], launch {}, archive {}",
            derived.name,
            derived
                .build
                .entries
                .iter()
                .map(|entry| entry.reference.blueprint_name.as_str())
                .collect::<Vec<_>>(),
            testables,
            derived.launch.as_ref().map_or_else(
                || "-".to_owned(),
                |launch| {
                    launch
                        .runnable
                        .as_ref()
                        .map(|runnable| runnable.blueprint_name.clone())
                        .unwrap_or_default()
                },
            ),
            derived
                .archive
                .as_ref()
                .map_or("-", |archive| archive.build_configuration.as_str()),
        );
    }
}

/// A3: the destination specifiers render canonically.
fn demo_destinations() {
    println!("\n== the destinations (A3) ==");
    for text in [
        "platform=iOS Simulator,name=iPhone 15,OS=latest",
        "generic/platform=iOS",
        "platform=macOS,variant=Mac Catalyst,arch=arm64",
    ] {
        let spec = parse_destination(text).expect("parses");
        println!("  {text:<50} => {}", spec.render());
    }
}

/// The fail-closed gates: the registered refusals, live.
fn demo_gates(workspace_dir: &Path, container_dir: &Path) {
    println!("\n== the fail-closed gates ==");
    // A1: an unknown location prefix refuses naming the schema.
    let unknown_workspace = WORKSPACE.replace("group:App/App.xcodeproj", "developer:Templates");
    match import_workspace(&unknown_workspace, workspace_dir, Some(container_dir)) {
        Ok(_) => panic!("the unknown location prefix must refuse"),
        Err(error) => print_refusal("workspace location (HBR-0432)", &error),
    }
    // A2: a malformed scheme document and a broken entry refuse.
    for (label, broken) in [
        ("scheme document (HBR-0433)", "<Scheme><BuildAction>"),
        (
            "scheme object (HBR-0434)",
            "<Scheme><BuildAction><BuildActionEntries><BuildActionEntry \
             buildForTesting = \"YES\"/></BuildActionEntries></BuildAction></Scheme>",
        ),
    ] {
        match import_scheme("Broken", broken) {
            Ok(_) => panic!("{label} must refuse"),
            Err(error) => print_refusal(label, &error),
        }
    }
    // A3: an unknown destination key refuses naming the key.
    match parse_destination("platform=iOS,bogus=1") {
        Ok(_) => panic!("the unknown destination key must refuse"),
        Err(error) => print_refusal("destination key (HBR-0435)", &error),
    }
}

/// Prints one refusal as its registered diagnostic.
fn print_refusal(label: &str, error: &hbr_pbxproj::PbxprojError) {
    let diagnostic = error.diagnostic();
    println!(
        "  {label}: {}: {}\n    remediation: {}",
        diagnostic.code(),
        diagnostic.message(),
        diagnostic.remediation()
    );
}

/// The shared-storage import: `xcuserdata` ignored by default.
fn demo_storage(root: &Path) {
    println!("\n== the scheme storage (xcuserdata ignored by default) ==");
    let shared = root.join("Proj.xcodeproj/xcshareddata/xcschemes");
    std::fs::create_dir_all(&shared).expect("shared schemes dir");
    let user = root.join("Proj.xcodeproj/xcuserdata/dev.xcuserdata");
    std::fs::create_dir_all(&user).expect("user schemes dir");
    std::fs::write(shared.join("App.xcscheme"), SCHEME).expect("shared scheme writes");
    std::fs::write(user.join("Private.xcscheme"), SCHEME).expect("user scheme writes");
    let imported = import_schemes_in(&root.join("Proj.xcodeproj")).expect("storage imports");
    println!(
        "  imported {:?} (the user-local Private.xcscheme stays ignored)",
        imported
            .iter()
            .map(|(scheme, _)| scheme.name.as_str())
            .collect::<Vec<_>>()
    );
}
