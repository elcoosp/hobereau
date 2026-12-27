//! HM-55 A4 xcodeproj frontier demo: an `.xcodeproj` project root is
//! detected and lowered through the real `hbr-pbxproj`/`hbr-model` stack
//! (no `Package.swift`), so `list`, `show-settings` and `verify` all plan
//! the real target.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example xcodeproj_frontier
//! ```
//!
//! The demo writes a minimal Objective-C-free Swift app project to a
//! scratch root, answers the compile and link invocations with the
//! scripted `FakeDriver` (zero real tools), and runs `verify` over the
//! project: the original and the mirror checkout both build and the R0
//! verdict is `reproducible: true`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

fn main() {
    let root = scratch_root();
    place_xcodeproj(&root);
    let developer_dir = stand_up_fake_tools(&root);
    let fake = verify_driver(&developer_dir);
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ]);
    let repo = root.display().to_string();

    run(&["hobereau", "--json", "--repo", &repo, "list"], None, &env);
    run(
        &[
            "hobereau",
            "--json",
            "--repo",
            &repo,
            "show-settings",
            "--target",
            "HelloApp",
        ],
        None,
        &env,
    );
    run(
        &["hobereau", "--json", "--repo", &repo, "verify"],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        &env,
    );
}

/// A per-process scratch root under the system temp directory.
fn scratch_root() -> PathBuf {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-xcodeproj-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    scratch
}

/// The minimal `.xcodeproj` fixture: one application target `HelloApp`
/// with one Swift source at `Sources/HelloApp/main.swift`.
fn place_xcodeproj(root: &Path) {
    let project = root.join("HelloApp.xcodeproj");
    std::fs::create_dir_all(&project).expect("the xcodeproj dir is creatable");
    std::fs::write(project.join("project.pbxproj"), pbxproj_text())
        .expect("the pbxproj is writable");
    let sources = root.join("Sources/HelloApp");
    std::fs::create_dir_all(&sources).expect("the sources dir is creatable");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n")
        .expect("the source is writable");
}

/// The minimal valid `OpenStep` plist the real `hbr-pbxproj` parser lowers.
fn pbxproj_text() -> String {
    const TEMPLATE: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
		AA00000000000000000000A1 = { isa = PBXBuildFile; fileRef = AA00000000000000000000A2; };
		AA00000000000000000000A2 = { isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = "main.swift"; sourceTree = "<group>"; };
		AA00000000000000000000A3 = { isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = (AA00000000000000000000A1); runOnlyForDeploymentPostprocessing = 0; };
		AA00000000000000000000B1 = { isa = PBXFileReference; explicitFileType = "wrapper.application"; includeInIndex = 0; path = "HelloApp.app"; sourceTree = BUILT_PRODUCTS_DIR; };
		AA00000000000000000000C1 = { isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; };
		AA00000000000000000000D1 = { isa = PBXGroup; children = (AA00000000000000000000D2, AA00000000000000000000D3); sourceTree = "<group>"; };
		AA00000000000000000000D2 = { isa = PBXGroup; children = (AA00000000000000000000A2); path = "Sources/HelloApp"; sourceTree = "<group>"; };
		AA00000000000000000000D3 = { isa = PBXGroup; name = Products; children = (AA00000000000000000000B1); sourceTree = "<group>"; };
		AA00000000000000000000E1 = {
			isa = PBXNativeTarget;
			buildConfigurationList = AA00000000000000000000E2;
			buildPhases = (AA00000000000000000000A3, AA00000000000000000000C1);
			buildRules = ();
			dependencies = ();
			name = HelloApp;
			productName = HelloApp;
			productReference = AA00000000000000000000B1;
			productType = "com.apple.product-type.application";
		};
		AA00000000000000000000E2 = { isa = XCConfigurationList; buildConfigurations = (AA00000000000000000000E3, AA00000000000000000000E4); };
		AA00000000000000000000E3 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_NAME = "$(TARGET_NAME)";
				PRODUCT_BUNDLE_IDENTIFIER = "dev.hobereau.HelloApp";
				GENERATE_INFOPLIST_FILE = YES;
				CODE_SIGN_IDENTITY = "-";
				SDKROOT = macosx;
				SWIFT_VERSION = 5.0;
			};
			name = Debug;
		};
		AA00000000000000000000E4 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_NAME = "$(TARGET_NAME)";
				PRODUCT_BUNDLE_IDENTIFIER = "dev.hobereau.HelloApp";
				GENERATE_INFOPLIST_FILE = YES;
				CODE_SIGN_IDENTITY = "-";
				SDKROOT = macosx;
				SWIFT_VERSION = 5.0;
			};
			name = Release;
		};
		AA00000000000000000000F1 = {
			isa = PBXProject;
			name = HelloApp;
			buildConfigurationList = AA00000000000000000000F2;
			mainGroup = AA00000000000000000000D1;
			productRefGroup = AA00000000000000000000D3;
			targets = (AA00000000000000000000E1);
		};
		AA00000000000000000000F2 = { isa = XCConfigurationList; buildConfigurations = (AA00000000000000000000F3, AA00000000000000000000F4); };
		AA00000000000000000000F3 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				MACOSX_DEPLOYMENT_TARGET = 13.0;
				SDKROOT = macosx;
			};
			name = Debug;
		};
		AA00000000000000000000F4 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				MACOSX_DEPLOYMENT_TARGET = 13.0;
				SDKROOT = macosx;
			};
			name = Release;
		};
	};
	rootObject = AA00000000000000000000F1;
}
"#;
    TEMPLATE.to_owned()
}

/// The fake developer dir on real disk (the probe and fingerprint read
/// the tool binaries).
fn stand_up_fake_tools(root: &Path) -> PathBuf {
    let developer_dir = root.join("fake-developer-dir");
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("the fake usr/bin is creatable");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("the fake tool is writable");
    }
    let sdk = developer_dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/lib")).expect("the fake SDK dir is creatable");
    std::fs::write(
        sdk.join("SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("the fake SDK settings are writable");
    developer_dir
}

/// The scripted compile/link steps `verify` runs at both checkout roots.
fn verify_driver(developer_dir: &Path) -> Arc<FakeDriver> {
    let ld = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let object = macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "HelloApp"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/main.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]))
}

/// Runs one argv slice and prints its exit code and stdout verdict.
fn run(argv: &[&str], driver: Option<Arc<dyn ToolDriver>>, env: &BTreeMap<String, String>) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = hbr_cli::cli::run_argv_with_output(argv, driver, Some(env), &mut out, &mut err)
        .expect("the argv parses");
    println!("$ {}", argv.join(" "));
    println!("{}", String::from_utf8_lossy(&out).trim());
    assert_eq!(
        exit,
        0,
        "the command succeeded (stderr: {})",
        String::from_utf8_lossy(&err)
    );
}
