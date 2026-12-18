//! HM-113 demo (milestones/HM-113.md): the `CocoaPods` import end to end
//! over recorded fixtures — the app project lowers through the real
//! pbxproj importer, the generated `[CP]` script phases lower to native
//! copy actions by digest (the recorded table; an unknown variant
//! refuses under the trust model), and the Pods xcconfig layers ride
//! the real `hbr-xcconfig` base-configuration import onto the target.
//!
//! Everything runs on Linux with zero Apple tooling: the pods script
//! bodies come from the recorded digest table, the fixture tree is
//! assembled in a tempdir and nothing executes a pod or xcodebuild.
//!
//! Run with: `cargo run -p hbr-import --example pods_import`

use std::fmt::Write as _;
use std::path::Path;

use hbr_import::pods::{PodsScriptKind, lower_pods_scripts};
use hbr_model::PhaseKind;
use hbr_pbxproj::import_project;
use hbr_trust::TrustMode;

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-import-pods-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root is creatable");

    // The fixture: one app project whose base configurations carry the
    // recorded Pods xcconfig layer.
    write(&root, "App/Main.m", "int app_main(void) { return 0; }\n");
    write(
        &root,
        "Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig",
        PODS_XCCONFIG,
    );
    write(
        &root,
        "Pods/Target Support Files/Pods-App/Pods-App.release.xcconfig",
        PODS_XCCONFIG,
    );
    let embed_body = hbr_import::KNOWN_PODS_SCRIPTS
        .iter()
        .find(|entry| entry.kind == PodsScriptKind::EmbedFrameworks)
        .expect("the table records the embed variant")
        .body;
    let copy_body = hbr_import::KNOWN_PODS_SCRIPTS
        .iter()
        .find(|entry| entry.kind == PodsScriptKind::CopyResources)
        .expect("the table records the copy variant")
        .body;
    let document = app_project(&[
        ("[CP] Embed Pods Frameworks", embed_body),
        ("[CP] Copy Pods Resources", copy_body),
    ]);
    write(&root, "App.xcodeproj/project.pbxproj", &document);

    // The real import chain: the pbxproj importer lowers the project
    // (script phases arrive typed, the base xcconfig layers ride the
    // HM-34 loader into the target settings).
    let mut project = import_project(&document, &root).expect("the fixture project lowers");
    println!("imported project {:?}", project.name);

    // The HM-113 lowering: both recorded variants are recognized by
    // digest and become native copy actions.
    let report = lower_pods_scripts(&mut project, TrustMode::Deny, None)
        .expect("the recorded variants are in the digest table");
    println!(
        "lowered: {} embed + {} copy-resources scripts; kept as scripts: {}",
        report.lowered_embed,
        report.lowered_resources,
        report.kept.len()
    );

    let target = project.target("App").expect("the app target lowers");
    let kinds: Vec<String> = target
        .phases
        .iter()
        .map(|phase| phase.kind.to_string())
        .collect();
    println!("phases now: {kinds:?}");
    for key in ["OTHER_LDFLAGS", "FRAMEWORK_SEARCH_PATHS", "PODS_ROOT"] {
        if let Some(value) = target.settings.get(key) {
            println!("{key} = {value}");
        }
    }
    assert!(
        kinds
            .iter()
            .all(|kind| kind != &PhaseKind::Script.to_string()),
        "no script phase survives the recorded lowering"
    );
    assert!(kinds.contains(&PhaseKind::Frameworks.to_string()));
    assert!(kinds.contains(&PhaseKind::Resources.to_string()));

    // The unknown-variant leg: a one-line edit misses the table and the
    // trust model refuses with its own HBR-2801.
    let mut edited = embed_body.to_owned();
    edited.push_str("\n# a variant no release recorded\n");
    let document = app_project(&[("[CP] Embed Pods Frameworks", &edited)]);
    write(&root, "App.xcodeproj/project.pbxproj", &document);
    let mut project = import_project(&document, &root).expect("the edited project lowers");
    let error = lower_pods_scripts(&mut project, TrustMode::Deny, None)
        .expect_err("the unknown variant refuses");
    let diagnostic = error.diagnostic();
    println!(
        "unknown variant refused: {} — {}",
        diagnostic.code(),
        diagnostic.message()
    );

    let _ = std::fs::remove_dir_all(&root);
    println!("pods import demo complete");
}

/// Writes `rel` with `text`, creating parents.
fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().expect("rel has a parent"))
        .expect("fixture dirs are creatable");
    std::fs::write(path, text).expect("fixture files are writable");
}

/// The escaped `shellScript` value for one recorded body.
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

/// The app project document: one application target with a sources
/// phase, the Pods xcconfig layers as base configurations and the
/// caller's script phases.
fn app_project(script_phases: &[(&str, &str)]) -> String {
    let mut doc = String::from("// !$*UTF8*$!\n{\n\tarchiveVersion = \"1\";\n");
    doc.push_str("\tobjectVersion = \"56\";\n\tclasses = ();\n\tobjects = {\n");
    doc.push_str("\t\tAA0000000000000000000001 = {\n\t\t\tisa = PBXProject;\n");
    doc.push_str("\t\t\tname = App;\n\t\t\tmainGroup = AA000000000000000000000A;\n");
    doc.push_str("\t\t\tbuildConfigurationList = AA0000000000000000000002;\n\t\t};\n");
    doc.push_str("\t\tAA000000000000000000000A = {\n\t\t\tisa = PBXGroup;\n");
    doc.push_str(
        "\t\t\tchildren = (AA000000000000000000000D,);\n\t\t\tsourceTree = \"<group>\";\n\t\t};\n",
    );
    doc.push_str("\t\tAA000000000000000000000D = {\n\t\t\tisa = PBXFileReference;\n");
    doc.push_str("\t\t\tpath = \"App/Main.m\";\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000002 = {\n\t\t\tisa = XCConfigurationList;\n");
    doc.push_str("\t\t\tbuildConfigurations = (AA0000000000000000000003,);\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000003 = {\n\t\t\tisa = XCBuildConfiguration;\n");
    doc.push_str("\t\t\tname = Debug;\n\t\t\tbuildSettings = {\n\t\t\t\tSDKROOT = macosx;\n\t\t\t};\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000004 = {\n\t\t\tisa = PBXNativeTarget;\n");
    doc.push_str(
        "\t\t\tname = App;\n\t\t\tproductType = \"com.apple.product-type.application\";\n",
    );
    doc.push_str("\t\t\tbuildConfigurationList = AA0000000000000000000005;\n");
    let mut phase_list = String::from("AA0000000000000000000007");
    for (index, _) in script_phases.iter().enumerate() {
        let _ = write!(phase_list, ", AA00000000000000000000B{index}");
    }
    let _ = writeln!(doc, "\t\t\tbuildPhases = ({phase_list},);\n\t\t}};");
    doc.push_str("\t\tAA0000000000000000000005 = {\n\t\t\tisa = XCConfigurationList;\n");
    doc.push_str("\t\t\tbuildConfigurations = (AA0000000000000000000006, AA0000000000000000000008,);\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000006 = {\n\t\t\tisa = XCBuildConfiguration;\n");
    doc.push_str(
        "\t\t\tname = Debug;\n\t\t\tbaseConfigurationReference = AA000000000000000000000C;\n",
    );
    doc.push_str("\t\t\tbuildSettings = {\n\t\t\t\tPRODUCT_NAME = App;\n\t\t\t};\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000008 = {\n\t\t\tisa = XCBuildConfiguration;\n");
    doc.push_str(
        "\t\t\tname = Release;\n\t\t\tbaseConfigurationReference = AA000000000000000000000E;\n",
    );
    doc.push_str("\t\t\tbuildSettings = {\n\t\t\t\tPRODUCT_NAME = App;\n\t\t\t};\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000007 = {\n\t\t\tisa = PBXSourcesBuildPhase;\n");
    doc.push_str("\t\t\tfiles = (AA0000000000000000000009,);\n\t\t};\n");
    doc.push_str("\t\tAA0000000000000000000009 = {\n\t\t\tisa = PBXBuildFile;\n");
    doc.push_str("\t\t\tfileRef = AA000000000000000000000D;\n\t\t};\n");
    doc.push_str("\t\tAA000000000000000000000C = {\n\t\t\tisa = PBXFileReference;\n");
    doc.push_str("\t\t\tpath = \"Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig\";\n");
    doc.push_str("\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
    doc.push_str("\t\tAA000000000000000000000E = {\n\t\t\tisa = PBXFileReference;\n");
    doc.push_str(
        "\t\t\tpath = \"Pods/Target Support Files/Pods-App/Pods-App.release.xcconfig\";\n",
    );
    doc.push_str("\t\t\tsourceTree = SOURCE_ROOT;\n\t\t};\n");
    for (index, (name, body)) in script_phases.iter().enumerate() {
        let _ = write!(
            doc,
            "\t\tAA00000000000000000000B{index} = {{\n\t\t\tisa = PBXShellScriptBuildPhase;\n"
        );
        let _ = writeln!(doc, "\t\t\tname = \"{name}\";");
        writeln!(doc, "\t\t\tshellScript = \"{}\";", escaped(body)).expect("infallible");
        doc.push_str("\t\t\tinputPaths = ();\n\t\t\toutputPaths = ();\n\t\t};\n");
    }
    doc.push_str("\t};\n}\n");
    doc
}

/// The recorded Pods xcconfig layer the demo applies.
const PODS_XCCONFIG: &str = "\
FRAMEWORK_SEARCH_PATHS = $(inherited) \"${PODS_CONFIGURATION_BUILD_DIR}/Alamofire\"
GCC_PREPROCESSOR_DEFINITIONS = $(inherited) COCOAPODS=1
HEADER_SEARCH_PATHS = $(inherited) \"${PODS_ROOT}/Headers/Public\"
OTHER_LDFLAGS = $(inherited) -framework \"Alamofire\"
PODS_BUILD_DIR = ${BUILD_DIR}
PODS_CONFIGURATION_BUILD_DIR = ${PODS_BUILD_DIR}/$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)
PODS_ROOT = ${SRCROOT}/Pods
";
