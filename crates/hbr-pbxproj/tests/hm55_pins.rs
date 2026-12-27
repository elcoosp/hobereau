//! HM-55 xcodeproj-corpus pins (milestones/HM-55.md, the `xcodeproj-app`
//! corpus entries): the two real-document gaps the corpus run surfaced
//! after the pbxproj frontier landed — array-valued `buildSettings`
//! (`GCC_PREPROCESSOR_DEFINITIONS = (…, …,);`, iina and meshtastic-apple)
//! and base configuration references whose generated `.xcconfig` files
//! are absent from a clean checkout (wikipedia-ios, icecubes-app).
//!
//! Every test quotes the acceptance pin it encodes verbatim.

use std::fs;
use std::path::PathBuf;

use hbr_pbxproj::{import_project, import_targets};

/// A unique scratch directory per call.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-pbxproj-hm55-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A minimal document: one native target `App` with one configuration
/// whose `buildSettings` body and extra top-level objects the caller
/// supplies.
fn document(build_settings: &str, extra_objects: &str, config_fields: &str) -> String {
    format!(
        r#"// !$*UTF8*$!
{{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {{
		AB0000000000000000000001 = {{
			isa = PBXProject;
			name = "App";
			mainGroup = AE0000000000000000000001;
			buildConfigurationList = AC0000000000000000000001;
		}};
		AC0000000000000000000001 = {{
			isa = XCConfigurationList;
			buildConfigurations = (AD0000000000000000000001,);
		}};
		AD0000000000000000000001 = {{
			isa = XCBuildConfiguration;
			name = Debug;
{config_fields}
			buildSettings = {{
				SDKROOT = macosx;
{build_settings}
			}};
		}};
		AE0000000000000000000001 = {{
			isa = PBXGroup;
			children = ();
			sourceTree = "<group>";
		}};
		AF0000000000000000000001 = {{
			isa = PBXNativeTarget;
			name = "App";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AC0000000000000000000001;
		}};
{extra_objects}	}};
}}
"#
    )
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// Xcode writes list-valued build settings as pbxproj arrays (iina and
/// meshtastic-apple carry `GCC_PREPROCESSOR_DEFINITIONS = (…, …);`).
/// Lowering joins the string entries in declaration order, matching the
/// space-joined convention the compile flags split on; the v1 importer
/// and the v2 project lowering agree.
#[test]
fn a4_array_valued_build_settings_lower_space_joined_in_order() {
    let settings = "\t\t\t\tGCC_PREPROCESSOR_DEFINITIONS = (\n\t\t\t\t\t\
\"GL_SILENCE_DEPRECATION=1\",\n\t\t\t\t\t\"DEBUG=1\",\n\t\t\t\t);\n\t\t\t\t\
LIBRARY_SEARCH_PATHS = (\n\t\t\t\t\t\"$(inherited)\",\n\t\t\t\t\t\"$(PROJECT_DIR)/deps/lib\",\n\t\t\t\t);\n\t\t\t\t\
EMPTY_LIST = ();\n";
    let doc = document(settings, "", "");
    let project = import_project(&doc, &PathBuf::from(".")).expect("arrays lower");
    let target = project.target("App").expect("target App");
    assert_eq!(
        target
            .settings
            .get("GCC_PREPROCESSOR_DEFINITIONS")
            .map(String::as_str),
        Some("GL_SILENCE_DEPRECATION=1 DEBUG=1"),
        "the array entries join with single spaces in declaration order"
    );
    assert_eq!(
        target
            .settings
            .get("LIBRARY_SEARCH_PATHS")
            .map(String::as_str),
        Some("$(inherited) $(PROJECT_DIR)/deps/lib")
    );
    assert_eq!(
        target.settings.get("EMPTY_LIST").map(String::as_str),
        Some(""),
        "an empty array lowers to the empty string"
    );

    // The v1 target importer lowers the same document the same way.
    let targets = import_targets(&doc).expect("the v1 importer accepts arrays");
    let legacy = targets
        .iter()
        .find(|target| target.name == "App")
        .expect("target App");
    assert_eq!(
        legacy
            .settings
            .get("GCC_PREPROCESSOR_DEFINITIONS")
            .map(String::as_str),
        Some("GL_SILENCE_DEPRECATION=1 DEBUG=1")
    );
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// An array entry that is not a string fails closed (`HBR-0407`) naming
/// the setting — the fail-closed rule still holds for malformed values.
#[test]
fn a4_array_valued_build_settings_with_a_non_string_entry_fail_closed() {
    let settings = "\t\t\t\tGCC_PREPROCESSOR_DEFINITIONS = ((\"nested\"), \"B=2\");\n";
    let doc = document(settings, "", "");
    let error = import_project(&doc, &PathBuf::from(".")).expect_err("a non-string entry refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("GCC_PREPROCESSOR_DEFINITIONS"),
        "{}",
        error.diagnostic().message()
    );

    // The v1 importer refuses it too.
    let error = import_targets(&doc).expect_err("the v1 importer refuses a non-string entry");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");

    // A dictionary value stays a fail-closed non-string setting.
    let doc = document("\t\t\t\tOTHER = { nested = 1; };\n", "", "");
    let error = import_project(&doc, &PathBuf::from(".")).expect_err("a dict value refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// Xcode tolerates a `baseConfigurationReference` whose `.xcconfig` file
/// is absent from the checkout (the file is generated locally or from a
/// `.template`; wikipedia-ios and icecubes-app reference exactly such
/// files). The lowering treats a missing base configuration as an empty
/// layer and keeps the configuration's own `buildSettings`.
#[test]
fn a4_missing_base_configuration_reference_lowers_like_xcode() {
    let root = scratch("missing-baseconfig");
    let extra = "\t\tFC0000000000000000000001 = {\n\t\t\tisa = PBXFileReference;\n\t\t\t\
lastKnownFileType = text.xcconfig;\n\t\t\tpath = Generated.xcconfig;\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n";
    let config = "\t\t\tbaseConfigurationReference = FC0000000000000000000001;\n";
    let doc = document("\t\t\t\tPRODUCT_NAME = App;\n", extra, config);
    let project = import_project(&doc, &root).expect("a missing xcconfig is tolerated");
    let target = project.target("App").expect("target App");
    assert_eq!(
        target.settings.get("PRODUCT_NAME").map(String::as_str),
        Some("App")
    );
    assert!(
        !target.settings.contains_key("OTHER_FLAG"),
        "no entries come from the absent base configuration"
    );

    // An existing directory behind the reference is still a broken
    // configuration and fails closed.
    fs::create_dir_all(root.join("Generated.xcconfig")).expect("dir named like xcconfig");
    let error = import_project(&doc, &root).expect_err("an unreadable existing file refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
}
