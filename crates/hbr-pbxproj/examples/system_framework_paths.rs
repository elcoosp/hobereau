//! HM-55 example (the xcodeproj corpus decisions): two real-project
//! verdicts in one runnable demo.
//!
//! 1. An absolute OS framework path under `sourceTree = "<group>"`
//!    (iina's `/System/Library/PrivateFrameworks/PIP.framework`) names a
//!    system framework the macOS SDK mirrors, so it lowers to the hermetic
//!    `@sdk/...` token instead of leaking a host absolute path.
//! 2. A hand-authored non-24-hex object id (wikipedia-ios's
//!    `AB0NB0B260E0E9F600ABCD12`) is an upstream data defect: lowering
//!    fails closed with `HBR-0407` naming the offending id.

use hbr_pbxproj::import_project_str;

/// A minimal document whose frameworks phase references the iina system
/// framework through an absolute path under `sourceTree = "<group>"`.
const SYSTEM_FRAMEWORK_DOCUMENT: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
		AB0000000000000000000001 = {
			isa = PBXProject;
			name = "App";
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
			buildPhases = (DA0000000000000000000001,);
		};
		FD0000000000000000000001 = {
			isa = PBXFileReference;
			lastKnownFileType = wrapper.framework;
			name = PIP.framework;
			path = /System/Library/PrivateFrameworks/PIP.framework;
			sourceTree = "<group>";
		};
		DA0000000000000000000001 = {
			isa = PBXFrameworksBuildPhase;
			files = (BF0000000000000000000001,);
		};
		BF0000000000000000000001 = {
			isa = PBXBuildFile;
			fileRef = FD0000000000000000000001;
		};
	};
}
"#;

/// The same document with the upstream wikipedia-ios malformed object id.
fn malformed_id_document() -> String {
    SYSTEM_FRAMEWORK_DOCUMENT
        .replace(
            "BF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;",
            "AB0NB0B260E0E9F600ABCD12 = {\n\t\t\tisa = PBXBuildFile;",
        )
        .replace(
            "files = (BF0000000000000000000001,);",
            "files = (AB0NB0B260E0E9F600ABCD12,);",
        )
}

fn main() {
    let project = import_project_str(SYSTEM_FRAMEWORK_DOCUMENT).expect("system frameworks lower");
    let target = project.target("App").expect("target App");
    let frameworks = target
        .phases
        .iter()
        .find(|phase| phase.kind == hbr_model::PhaseKind::Frameworks)
        .expect("frameworks phase");
    println!("iina PIP.framework input: {}", frameworks.inputs[0]);
    assert_eq!(
        frameworks.inputs,
        vec!["@sdk/System/Library/PrivateFrameworks/PIP.framework".to_owned()]
    );

    let error = import_project_str(&malformed_id_document())
        .expect_err("a non-24-hex object id fails closed");
    let diagnostic = error.diagnostic();
    println!(
        "wikipedia-ios id refusal: {} {}",
        diagnostic.code(),
        diagnostic.message()
    );
    assert_eq!(diagnostic.code().to_string(), "HBR-0407");
    assert!(diagnostic.message().contains("AB0NB0B260E0E9F600ABCD12"));
}
