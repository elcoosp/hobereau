//! HM-55 xcodeproj-corpus pins (milestones/HM-55.md, the `xcodeproj-app`
//! corpus entries): the real-document gaps the corpus run surfaced
//! after the pbxproj frontier landed — array-valued `buildSettings`
//! (`GCC_PREPROCESSOR_DEFINITIONS = (…, …,);`, iina and meshtastic-apple),
//! base configuration references whose generated `.xcconfig` files are
//! absent from a clean checkout (wikipedia-ios, icecubes-app), the
//! UI-testing bundle product type (meshtastic-apple), package-product
//! build files without a `fileRef` (icecubes-app), group `..` path
//! normalization (wikipedia-ios) and the fail-closed absolute framework
//! path (iina).
//!
//! Every test quotes the acceptance pin it encodes verbatim.

use std::fs;
use std::path::PathBuf;

use hbr_model::{DependencyKind, Product};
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

/// A minimal document with one native target `App` whose build phases and
/// package-product edges the caller supplies in `target_extra`, and whose
/// `mainGroup` children and extra objects the caller supplies too.
fn document_with_target_extra(
    main_group_children: &str,
    extra_objects: &str,
    target_extra: &str,
) -> String {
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
			buildSettings = {{
				SDKROOT = macosx;
			}};
		}};
		AE0000000000000000000001 = {{
			isa = PBXGroup;
			children = (
{main_group_children}			);
			sourceTree = "<group>";
		}};
		AF0000000000000000000001 = {{
			isa = PBXNativeTarget;
			name = "App";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AC0000000000000000000001;
{target_extra}		}};
{extra_objects}	}};
}}
"#
    )
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// meshtastic-apple's UI test targets declare
/// `productType = "com.apple.product-type.bundle.ui-testing"` — a loadable
/// test bundle with the same `.xctest` shape as the unit-test spelling;
/// the product-type registry lowers it into the `TestBundle` record and
/// both importers agree.
#[test]
fn a4_ui_testing_bundle_product_type_lowers_as_a_test_bundle() {
    let doc = document("", "", "").replace(
        "com.apple.product-type.application",
        "com.apple.product-type.bundle.ui-testing",
    );
    let project = import_project(&doc, &PathBuf::from(".")).expect("ui-testing lowers");
    let target = project.target("App").expect("target App");
    assert_eq!(target.product, Product::TestBundle);

    let targets = import_targets(&doc).expect("the v1 importer lowers too");
    assert_eq!(targets[0].product, Product::TestBundle);
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// icecubes-app's frameworks phases carry Swift-package product build
/// files (`PBXBuildFile` with `productRef` and no `fileRef`). The product
/// reference resolves to its `XCSwiftPackageProductDependency` and is not
/// a file input; the package edge rides `packageProductDependencies`. A
/// build file with neither reference, or a dangling `productRef`, still
/// fails closed (`HBR-0407`).
#[test]
fn a4_package_product_build_files_resolve_without_a_file_ref() {
    let extra_objects = "\t\tDA0000000000000000000001 = {\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001,);\n\t\t};\n\t\tBF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tproductRef = EA0000000000000000000001;\n\t\t};\n\t\tEA0000000000000000000001 = {\n\t\t\tisa = XCSwiftPackageProductDependency;\n\t\t\tproductName = RevenueCat;\n\t\t};\n";
    let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n\t\t\tpackageProductDependencies = (EA0000000000000000000001,);\n";
    let doc = document_with_target_extra("", extra_objects, target_extra);
    let project = import_project(&doc, &PathBuf::from(".")).expect("productRef build files lower");
    let target = project.target("App").expect("target App");
    assert!(
        target
            .deps
            .iter()
            .any(|dep| dep.kind == DependencyKind::Package && dep.name == "RevenueCat"),
        "the package edge is lowered: {:?}",
        target.deps
    );
    assert_eq!(target.phases.len(), 1);
    assert!(
        target.phases[0].inputs.is_empty(),
        "a package product is not a file input: {:?}",
        target.phases[0].inputs
    );

    // Neither fileRef nor productRef: fail closed.
    let missing = doc.replace("productRef = EA0000000000000000000001;", "settings = {};");
    let error = import_project(&missing, &PathBuf::from("."))
        .expect_err("a build file with no reference refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");

    // A dangling productRef fails closed too.
    let dangling = doc.replace(
        "productRef = EA0000000000000000000001;",
        "productRef = EE00000000000000000000FF;",
    );
    let error =
        import_project(&dangling, &PathBuf::from(".")).expect_err("a dangling productRef refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// wikipedia-ios nests groups with `path = ".."` (the group moves one
/// level up inside the project tree). Parent segments normalize lexically
/// as long as the result stays inside the repository root; a path that
/// escapes the root still fails closed (`HBR-0421`).
#[test]
fn a4_group_source_tree_parent_segments_normalize_within_the_repository() {
    let extra_objects = "\t\tFA0000000000000000000001 = {\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (FB0000000000000000000001,);\n\t\t\tpath = Wikipedia;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tFB0000000000000000000001 = {\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (FC0000000000000000000001,);\n\t\t\tpath = Code;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tFC0000000000000000000001 = {\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (FD0000000000000000000001,);\n\t\t\tpath = ..;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tFD0000000000000000000001 = {\n\t\t\tisa = PBXFileReference;\n\t\t\tpath = main.swift;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tDA0000000000000000000001 = {\n\t\t\tisa = PBXSourcesBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001,);\n\t\t};\n\t\tBF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FD0000000000000000000001;\n\t\t};\n";
    let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n";
    let doc = document_with_target_extra(
        "\t\t\t\tFA0000000000000000000001,\n",
        extra_objects,
        target_extra,
    );
    let project = import_project(&doc, &PathBuf::from(".")).expect("the .. group resolves");
    let target = project.target("App").expect("target App");
    assert_eq!(
        target.sources,
        vec!["@repo/Wikipedia/main.swift".to_owned()]
    );

    // A `..` that climbs past the repository root fails closed.
    let escaping = doc.replace("path = Wikipedia;", "path = ../outside;");
    let error = import_project(&escaping, &PathBuf::from(".")).expect_err("a root escape refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0421");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// iina's frameworks phase references two OS system frameworks with an
/// absolute path under `sourceTree = "<group>"`:
/// `/System/Library/PrivateFrameworks/PIP.framework` and
/// `/System/Library/Frameworks/CoreDisplay.framework`. The macOS SDK
/// mirrors both roots under `SDKROOT`, so they resolve into the hermetic
/// `@sdk` namespace instead of leaking host absolute paths into the plan.
#[test]
fn a4_system_framework_root_paths_resolve_into_the_sdk_namespace() {
    let extra_objects = "\t\tFD0000000000000000000001 = {\n\t\t\tisa = PBXFileReference;\n\t\t\tlastKnownFileType = wrapper.framework;\n\t\t\tname = PIP.framework;\n\t\t\tpath = /System/Library/PrivateFrameworks/PIP.framework;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tFD0000000000000000000002 = {\n\t\t\tisa = PBXFileReference;\n\t\t\tlastKnownFileType = wrapper.framework;\n\t\t\tname = CoreDisplay.framework;\n\t\t\tpath = /System/Library/Frameworks/CoreDisplay.framework;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tDA0000000000000000000001 = {\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001, BF0000000000000000000002,);\n\t\t};\n\t\tBF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FD0000000000000000000001;\n\t\t};\n\t\tBF0000000000000000000002 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FD0000000000000000000002;\n\t\t};\n";
    let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n";
    let doc = document_with_target_extra("", extra_objects, target_extra);
    let project = import_project(&doc, &PathBuf::from(".")).expect("system frameworks lower");
    let target = project.target("App").expect("target App");
    let frameworks = target
        .phases
        .iter()
        .find(|phase| phase.kind == hbr_model::PhaseKind::Frameworks)
        .expect("frameworks phase");
    assert_eq!(
        frameworks.inputs,
        vec![
            "@sdk/System/Library/PrivateFrameworks/PIP.framework".to_owned(),
            "@sdk/System/Library/Frameworks/CoreDisplay.framework".to_owned(),
        ]
    );
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The system-framework rule is narrow: an absolute path outside the two
/// OS framework roots under `sourceTree = "<group>"` is still genuinely
/// non-hermetic and fails closed with `HBR-0421` naming the path.
#[test]
fn a4_non_system_absolute_path_under_a_group_source_tree_fails_closed() {
    let extra_objects = "\t\tFD0000000000000000000001 = {\n\t\t\tisa = PBXFileReference;\n\t\t\tlastKnownFileType = wrapper.framework;\n\t\t\tname = Private.framework;\n\t\t\tpath = /opt/local/Private.framework;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tDA0000000000000000000001 = {\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001,);\n\t\t};\n\t\tBF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FD0000000000000000000001;\n\t\t};\n";
    let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n";
    let doc = document_with_target_extra("", extra_objects, target_extra);
    let error = import_project(&doc, &PathBuf::from("."))
        .expect_err("a host absolute path under <group> refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0421");
    let message = error.diagnostic().message().to_owned();
    assert!(
        message.contains("/opt/local/Private.framework"),
        "the refusal names the non-hermetic path: {message}"
    );
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// wikipedia-ios's checked-in project carries hand-authored object ids that
/// are not 24 hex characters (`AB0NB0B260E0E9F600ABCD12`,
/// `AA03LEGACYANN0003TEST0003`). That is an upstream data defect against
/// the documented object-id format: the reference stays fail-closed
/// (`HBR-0407`) and the refusal names the offending id clearly.
#[test]
fn a4_non_24_hex_object_id_fails_closed_naming_the_id() {
    for id in [
        "AB0NB0B260E0E9F600ABCD12",
        "AA03LEGACYANN0003TEST0003",
        "XX1",
    ] {
        let extra_objects = format!(
            "\t\t{id} = {{\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FD0000000000000000000001;\n\t\t}};\n\t\t\
             FD0000000000000000000001 = {{\n\t\t\tisa = PBXFileReference;\n\t\t\tpath = main.swift;\n\t\t\tsourceTree = \"<group>\";\n\t\t}};\n\t\t\
             DA0000000000000000000001 = {{\n\t\t\tisa = PBXSourcesBuildPhase;\n\t\t\tfiles = ({id},);\n\t\t}};\n"
        );
        let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n";
        let doc = document_with_target_extra("", &extra_objects, target_extra);
        let error = import_project(&doc, &PathBuf::from("."))
            .expect_err("a malformed object id fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
        let message = error.diagnostic().message().to_owned();
        assert!(
            message.contains(id) && message.contains("24-hex"),
            "the refusal names {id} and the 24-hex rule: {message}"
        );
    }
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// wikipedia-ios's resources phase references localized resources through
/// a `PBXVariantGroup` (its `name` carries the storyboard/strings file and
/// the parent group anchors its directory). The variant group lowers to
/// that repo-relative path rather than being refused as a missing
/// `PBXFileReference`.
#[test]
fn a4_variant_group_build_files_resolve_through_the_group_directory() {
    let extra_objects = "\t\tFA0000000000000000000001 = {\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (FA0000000000000000000002,);\n\t\t\tpath = Wikipedia;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tFA0000000000000000000002 = {\n\t\t\tisa = PBXVariantGroup;\n\t\t\tchildren = ();\n\t\t\tname = MainInterface.storyboard;\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n\t\tDA0000000000000000000001 = {\n\t\t\tisa = PBXResourcesBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001,);\n\t\t};\n\t\tBF0000000000000000000001 = {\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = FA0000000000000000000002;\n\t\t};\n";
    let target_extra = "\t\t\tbuildPhases = (DA0000000000000000000001,);\n";
    let doc = document_with_target_extra(
        "\t\t\t\tFA0000000000000000000001,\n",
        extra_objects,
        target_extra,
    );
    let project = import_project(&doc, &PathBuf::from(".")).expect("the variant group resolves");
    let target = project.target("App").expect("target App");
    assert_eq!(
        target.resources,
        vec!["@repo/Wikipedia/MainInterface.storyboard".to_owned()]
    );
}
