//! The HM-54 runnable demo: build a deterministic fixture workspace (a
//! `SwiftPM` package with a plugin target and an Xcode project with
//! signing settings), run the import report's static analysis over it and
//! print the human rendering plus the machine JSON.
//!
//! Run from the repo root: `cargo run -p hbr-import --example
//! import_report`. Zero real tools are invoked — the analysis is static
//! over the fixture tree (T2 shapes, not a real-tool run).

use hbr_fixtures::FixtureTree;

fn main() {
    // The fixture workspace: deterministic bytes from hbr-fixtures, placed
    // under the process's own temp directory (never keyed, never cached).
    let root = std::env::temp_dir().join(format!(
        "hbr-import-example-import-report-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("example root is creatable");

    // One analysis root carrying both input kinds: a `SwiftPM` package
    // with a build-tool plugin and a non-macos platform, plus an Xcode
    // project with identity-signing settings and a script phase.
    FixtureTree::new()
        .add_text(
            "Package.swift",
            "// swift-tools-version:5.9\nlet package = Package(\n    name: \"PluginPkg\",\n    \
             platforms: [.macOS(.v13), .iOS(.v17)],\n    targets: [\n        \
             .target(name: \"Lib\"),\n        .plugin(name: \"GenPlugin\", capability: \
             .buildTool),\n    ]\n)\n",
        )
        .place(&root)
        .expect("package fixture");

    // Xcode project with identity-signing settings and a script phase.
    FixtureTree::new()
        .add_text("ProApp.xcodeproj/project.pbxproj", SIGNING_PROJECT)
        .place(&root)
        .expect("project fixture");

    // The deterministic report: human rendering to stdout, then the
    // machine JSON (the same object `hobereau --json import-report`
    // prints).
    let report = hbr_import::report::analyze(&root, "example").expect("analysis");
    println!("{}", report.render_human());
    println!();
    println!(
        "{}",
        serde_json::to_string_pretty(&report.report_json()).expect("json")
    );

    // The doc-shared registry dump (HM-117 generates the docs page from
    // this data).
    println!();
    println!("registry: {}", hbr_import::registry_json());

    let _ = std::fs::remove_dir_all(&root);
}

/// The signing/script project fixture (the same shape the T2 pin
/// fixtures use).
const SIGNING_PROJECT: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
		AB0000000000000000000001 = {
			isa = PBXProject;
			name = "ProApp";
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
				CODE_SIGN_IDENTITY = "Apple Development";
				DEVELOPMENT_TEAM = "TEAM1234";
				SDKROOT = macosx;
			};
		};
		AE0000000000000000000001 = {
			isa = PBXGroup;
			children = ();
			sourceTree = "<group>";
		};
		AA00000000000000000000A1 = {
			isa = PBXNativeTarget;
			name = "ProApp";
			productType = "com.apple.product-type.application";
			buildPhases = (
				AA00000000000000000000B1, /* Sources */
				AA00000000000000000000B3, /* ShellScript */
			);
		};
		AA00000000000000000000B1 = {
			isa = PBXSourcesBuildPhase;
			files = ();
		};
		AA00000000000000000000B3 = {
			isa = PBXShellScriptBuildPhase;
			name = "Generate Sources";
			shellScript = "\"$SRCROOT/tools/gen.sh\"\n";
			inputPaths = ();
			outputPaths = ();
		};
	};
}
"#;
