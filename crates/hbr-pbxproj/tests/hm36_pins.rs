//! HM-36 pins (milestones/HM-36.md): the object graph and lowering of
//! `.pbxproj` documents into the canonical model, over the v2 seams (the
//! object graph, sourceTree resolution, synchronized-folder enumeration,
//! package references and container proxies).
//!
//! Plan pins quoted verbatim in the comments above each test (A1-A4).
//! Goldens refresh ONLY with `HBR_UPDATE_GOLDENS=1` (§A.12 T2). Red first:
//! this file was written against the not-yet-existing v2 API
//! (`import_project*`, `ObjectGraph`, `ResolvedPath`, `Product::Aggregate`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_fixtures::golden_check_pretty_json;
use hbr_model::{DependencyKind, Product};
use hbr_pbxproj::{ObjectGraph, ResolvedPath, import_project, import_project_str};

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list; the hbr-fs test pattern).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-pbxproj-hm36-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A `mainGroup` (no path: its directory IS the project root) whose
/// children list carries `main_group_children`; objects carry the 24-hex
/// ids the graph requires.
fn doc_with_objects(objects: &str) -> String {
    doc_with_children(objects, "")
}

/// [`doc_with_objects`] with an explicit mainGroup children list.
fn doc_with_children(objects: &str, main_group_children: &str) -> String {
    format!(
        "// !$*UTF8*$!\n{{\n\tarchiveVersion = \"1\";\n\tobjectVersion = \"77\";\n\tclasses = ()\
;\n\tobjects = {{\n\t\tAB0000000000000000000001 = {{\n\t\t\tisa = PBXProject;\n\t\t\tname = \
\"App\";\n\t\t\tmainGroup = AE0000000000000000000001;\n\t\t\tbuildConfigurationList = \
AC0000000000000000000001;\n\t\t}};\n\t\tAC0000000000000000000001 = {{\n\t\t\tisa = \
XCConfigurationList;\n\t\t\tbuildConfigurations = (AD0000000000000000000001,);\n\t\t}};\n\t\t\
AD0000000000000000000001 = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tname = Debug;\n\t\t\t\
buildSettings = {{\n\t\t\t\tSDKROOT = macosx;\n\t\t\t}};\n\t\t}};\n\t\tAE0000000000000000000001 \
= {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n{main_group_children}\t\t\t);\n\t\t\tsourceTree = \
\"<group>\";\n\t\t}};\n{objects}\t}};\n}}\n",
    )
}

/// A native target wrapper for `extra` fields (the default application
/// productType included).
fn native_target(id: &str, name: &str, extra: &str) -> String {
    native_target_raw(
        id,
        name,
        &format!("\t\t\tproductType = \"com.apple.product-type.application\";\n{extra}"),
    )
}

/// A native target whose body the caller writes entirely (used for the
/// missing-productType shape).
fn native_target_raw(id: &str, name: &str, body: &str) -> String {
    format!(
        "\t\t{id} = {{\n\t\t\tisa = PBXNativeTarget;\n\t\t\tname = \"{name}\";\n{body}\t\t}};\n"
    )
}

/// A `PBXProject` without a `name` field (iina's real document) takes the
/// `.xcodeproj` bundle directory's stem when a project root is supplied;
/// the root-free form keeps failing closed.
#[test]
fn a_pbxproj_project_without_a_name_takes_the_bundle_stem() {
    let root = scratch("bundle-name");
    fs::create_dir_all(root.join("iina.xcodeproj")).expect("bundle dir");
    let doc = doc_with_objects("").replace("\t\t\tname = \"App\";\n", "");
    let project = import_project(&doc, &root).expect("the bundle name fills the gap");
    assert_eq!(project.name, "iina");
    let error = import_project_str(&doc).expect_err("no root and no name fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0406");
}

/// ---------------------------------------------------------------------------
/// A1: "Unknown product types produce a diagnostic, never a silent skip."
/// ---------------------------------------------------------------------------
#[test]
fn a1_unknown_product_types_fail_closed() {
    // An unknown productType is HBR-0408, not a silently-skipped target.
    // The sample spelling moved (the session-54 genuine-unknown
    // precedent): HM-70 registered the xpc-service alias as a Bundle
    // lowering, so the unregistered `watchkit2-extension` spelling
    // carries the pin.
    let doc = doc_with_objects(&native_target(
        "AF0000000000000000000001",
        "Weird",
        "\t\t\tproductType = \"com.apple.product-type.watchkit2-extension\";\n",
    ));
    let error = import_project_str(&doc).expect_err("unknown product type");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0408");

    // A native target with NO productType is the same fail-closed shape.
    let doc = doc_with_objects(&native_target_raw(
        "AF0000000000000000000001",
        "Nameless",
        "",
    ));
    let error = import_project_str(&doc).expect_err("missing product type");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0408");
}

/// ---------------------------------------------------------------------------
/// A2: "Synchronized folders enumerate files deterministically and apply
/// membership exceptions."
/// ---------------------------------------------------------------------------
#[test]
fn a2_synchronized_folders_enumerate_deterministically_with_exceptions() {
    let root = scratch("sync");
    // The on-disk folder the synchronized root group points at. Sources
    // extensions lower to sources, headers to headers, everything else to
    // resources (Xcode's picked-up-from-disk classification).
    let sources = root.join("Sources");
    fs::create_dir_all(sources.join("Assets")).expect("assets dir");
    fs::create_dir_all(sources.join("Sub")).expect("sub dir");
    for file in ["main.swift", "util.swift", "Info.plist"] {
        fs::write(sources.join(file), "//").expect("file");
    }
    fs::write(sources.join("Assets/logo.png"), "png").expect("asset");
    fs::write(sources.join("Sub/inner.swift"), "//").expect("inner");
    fs::write(sources.join("include.h"), "#pragma once").expect("header");

    // Two targets share the group; only T1 carries the exception set
    // carving Info.plist out of ITS membership (T2 keeps it). The group
    // hangs off the mainGroup (the realistic parent chain).
    let objects = format!(
        "\t\tEA0000000000000000000001 = {{\n\t\t\tisa = \
PBXFileSystemSynchronizedRootGroup;\n\t\t\tpath = Sources;\n\t\t\texceptions = (\n\t\t\t\t\
EB0000000000000000000001,\n\t\t\t);\n\t\t\tsourceTree = \"\";\n\t\t}};\n\t\t\
EB0000000000000000000001 = {{\n\t\t\tisa = \
PBXFileSystemSynchronizedBuildFileExceptionSet;\n\t\t\tmembershipExceptions = (\n\t\t\t\t\
\"Info.plist\",\n\t\t\t);\n\t\t\ttarget = AF0000000000000000000001;\n\t\t}};\n{}{}",
        native_target(
            "AF0000000000000000000001",
            "First",
            "\t\t\tfileSystemSynchronizedGroups = (EA0000000000000000000001,);\n",
        ),
        native_target(
            "CF0000000000000000000001",
            "Second",
            "\t\t\tfileSystemSynchronizedGroups = (EA0000000000000000000001,);\n",
        ),
    );
    let doc = doc_with_children(&objects, "\t\t\tEA0000000000000000000001,\n");
    let project = import_project(&doc, &root).expect("synchronized lowering");

    let first = project.target("First").expect("first target");
    assert_eq!(
        first.sources,
        vec![
            "@repo/Sources/Sub/inner.swift".to_owned(),
            "@repo/Sources/main.swift".to_owned(),
            "@repo/Sources/util.swift".to_owned(),
        ],
        "the enumeration is sorted and deterministic"
    );
    assert_eq!(
        first.resources,
        vec!["@repo/Sources/Assets/logo.png".to_owned()],
        "non-source files lower as resources"
    );
    assert_eq!(
        first.headers,
        vec!["@repo/Sources/include.h".to_owned()],
        "headers lower into the headers list"
    );
    assert!(
        !first.resources.iter().any(|p| p.ends_with("Info.plist")),
        "the exception set carves Info.plist out of the first target"
    );

    let second = project.target("Second").expect("second target");
    assert!(
        second
            .resources
            .iter()
            .any(|p| p == "@repo/Sources/Info.plist"),
        "the exception is per-target: the second target keeps Info.plist"
    );

    // Determinism across runs: a second import produces identical bytes.
    let again = import_project(&doc, &root).expect("second lowering");
    assert_eq!(project.targets, again.targets);
}

/// ---------------------------------------------------------------------------
/// A3: "sourceTree resolution matches the fixture goldens for every
/// sourceTree kind."
/// ---------------------------------------------------------------------------
#[test]
fn a3_sourcetree_resolution_matches_the_fixture_goldens() {
    // The resolver itself, for every kind the scope names: group (and its
    // empty-string synonym), SOURCE_ROOT, BUILT_PRODUCTS_DIR, SDKROOT,
    // DEVELOPER_DIR, absolute.
    let cases: Vec<(&str, &str, &str)> = vec![
        ("", "src/main.swift", "group"),
        ("<group>", "src/main.swift", "group"),
        ("SOURCE_ROOT", "src/lib.swift", "SOURCE_ROOT"),
        ("BUILT_PRODUCTS_DIR", "App.app", "BUILT_PRODUCTS_DIR"),
        ("SDKROOT", "usr/lib/libz.dylib", "SDKROOT"),
        ("DEVELOPER_DIR", "usr/bin/clang", "DEVELOPER_DIR"),
        ("<absolute>", "/opt/local/X.framework", "<absolute>"),
    ];
    let mut golden = BTreeMap::new();
    for (kind, path, name) in &cases {
        let resolved = ResolvedPath::resolve(kind, path, Some("")).expect("resolves");
        golden.insert(
            (*name).to_owned(),
            serde_json::json!({ "kind": kind, "path": path, "resolved": resolved.to_string() }),
        );
    }
    // Unknown kinds fail closed with HBR-0421.
    let error = ResolvedPath::resolve("SOME_GROUPS_DIR", "x", Some("")).expect_err("unknown kind");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0421");

    // End to end: file refs in a sources phase resolve through the group
    // ancestry (the parent group's directory feeds the group-relative
    // kind) and land in the target's sources as the rendered tokens.
    let root = scratch("sourcetree");
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(root.join("src/main.swift"), "//").expect("source file");
    let objects = format!(
        "\t\tFA0000000000000000000001 = {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n\t\t\t\t\
FC0000000000000000000001,\n\t\t\t);\n\t\t\tpath = src;\n\t\t\tsourceTree = \"<group>\";\n\t\t}};\
\n\t\tFC0000000000000000000001 = {{\n\t\t\tisa = PBXFileReference;\n\t\t\tpath = main.swift;\n\t\
\t\tsourceTree = \"<group>\";\n\t\t}};\n\t\tDA0000000000000000000001 = {{\n\t\t\tisa = \
PBXSourcesBuildPhase;\n\t\t\tfiles = (BF0000000000000000000001,);\n\t\t}};\n\t\t\
BF0000000000000000000001 = {{\n\t\t\tisa = PBXBuildFile;\n\t\t\tfileRef = \
FC0000000000000000000001;\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tbuildPhases = (DA0000000000000000000001,);\n",
        ),
    );
    // MG children must include the nested group.
    let doc = doc_with_children(&objects, "\t\t\tFA0000000000000000000001,\n");
    let project = import_project(&doc, &root).expect("lowering");
    let target = project.target("App").expect("target");
    assert_eq!(
        target.sources,
        vec!["@repo/src/main.swift".to_owned()],
        "the file ref resolves through its parent group's directory"
    );

    let golden_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm36_sourcetree_v1.json");
    golden_check_pretty_json(
        &golden_path,
        &serde_json::Value::Object(golden.into_iter().collect()),
        hbr_fixtures::GoldenMode::from_env(),
    )
    .expect("the sourceTree golden holds");
}

/// ---------------------------------------------------------------------------
/// A4: "Cross-project container proxies resolve or yield a typed diagnostic."
/// ---------------------------------------------------------------------------
#[test]
fn a4_cross_project_container_proxies_resolve_or_diagnose() {
    // A well-formed proxy resolves to a Product-kind edge named by
    // remoteInfo (the remote target's id lives in the other document's
    // namespace and is unresolvable by construction).
    let objects = format!(
        "\t\tCA0000000000000000000001 = {{\n\t\t\tisa = PBXContainerItemProxy;\n\t\t\t\
containerPortal = FC0000000000000000000001;\n\t\t\tproxyType = 1;\n\t\t\t\
remoteGlobalIDString = DE00000000000000000000AD;\n\t\t\tremoteInfo = OtherLib;\n\t\t}};\n\t\t\
DE0000000000000000000001 = {{\n\t\t\tisa = PBXTargetDependency;\n\t\t\ttargetProxy = \
CA0000000000000000000001;\n\t\t}};\n\t\tFC0000000000000000000001 = {{\n\t\t\tisa = \
PBXFileReference;\n\t\t\tpath = Other.xcodeproj;\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tdependencies = (DE0000000000000000000001,);\n",
        ),
    );
    let doc = doc_with_objects(&objects);
    let project = import_project_str(&doc).expect("proxy lowering");
    let target = project.target("App").expect("target");
    assert_eq!(target.deps.len(), 1);
    assert_eq!(target.deps[0].kind, DependencyKind::Product);
    assert_eq!(target.deps[0].name, "OtherLib");

    // A proxy with a missing remoteInfo (and a dangling containerPortal)
    // yields the typed diagnostic HBR-0423, never a silent skip.
    let broken = format!(
        "\t\tCA0000000000000000000002 = {{\n\t\t\tisa = PBXContainerItemProxy;\n\t\t\t\
containerPortal = EE00000000000000000000FF;\n\t\t\tproxyType = 1;\n\t\t\t\
remoteGlobalIDString = DE00000000000000000000AD;\n\t\t}};\n\t\t\
DE0000000000000000000002 = {{\n\t\t\tisa = PBXTargetDependency;\n\t\t\ttargetProxy = \
CA0000000000000000000002;\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tdependencies = (DE0000000000000000000002,);\n",
        ),
    );
    let doc = doc_with_objects(&broken);
    let error = import_project_str(&doc).expect_err("broken proxy");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0423");
}

/// Scope: the object graph — 24-hex reference validation, unknown isa
/// reporting, aggregate targets lowered, legacy targets rejected.
#[test]
fn object_graph_validates_references_and_reports_unknown_isas() {
    // A reference that is not 24-hex fails closed (HBR-0407): the target's
    // configuration list id is malformed, and the lowering resolves it.
    let objects = native_target(
        "AF0000000000000000000001",
        "App",
        "\t\t\tbuildConfigurationList = XX1;\n",
    );
    let doc = doc_with_objects(&objects);
    let error = import_project_str(&doc).expect_err("malformed id");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");

    // Objects the lowering does not consume are recorded, not fatal:
    // PBXReferenceProxy (a cross-project product reference) is a real isa
    // kind outside the tolerated set (ADR-0017 decision 3).
    let doc = doc_with_objects(
        "\t\tBC0000000000000000000001 = {\n\t\t\tisa = PBXReferenceProxy;\n\t\t\t\
fileType = archive.ar;\n\t\t\tpath = libOther.a;\n\t\t};\n",
    );
    let graph_root = hbr_pbxproj::parse_document(&doc).expect("parses");
    let graph = ObjectGraph::from_ast(&graph_root).expect("graph");
    assert!(graph.unknown_isas().contains("PBXReferenceProxy"));

    // An aggregate target lowers with the additive model product kind.
    let objects = format!(
        "\t\tAA0000000000000000000001 = {{\n\t\t\tisa = PBXAggregateTarget;\n\t\t\tname = \
All;\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tdependencies = ();\n",
        ),
    );
    let doc = doc_with_objects(&objects);
    let project = import_project_str(&doc).expect("aggregate lowering");
    let aggregate = project.target("All").expect("aggregate");
    assert_eq!(aggregate.product, Product::Aggregate);

    // A legacy target is rejected with HBR-0420.
    let objects = "\t\tBA0000000000000000000001 = {\n\t\t\tisa = PBXLegacyTarget;\n\t\t\tname = \
Old;\n\t\t\tbuildToolPath = \"/usr/bin/make\";\n\t\t};\n"
        .to_owned();
    let doc = doc_with_objects(&objects);
    let error = import_project_str(&doc).expect_err("legacy target");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0420");
}

/// Scope: unmapped objectVersion fails closed (ADR-0017 decision 2).
#[test]
fn object_version_outside_the_matrix_fails_closed() {
    let doc = doc_with_objects("").replacen("77", "99", 1);
    let error = import_project_str(&doc).expect_err("unmapped version");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0425");
}

/// Scope: Swift package references — remote/local refs and product
/// dependencies lower into package-kind edges, unknown requirement kinds
/// fail closed (HBR-0422).
#[test]
fn package_references_lower_into_package_edges() {
    let objects = format!(
        "\t\tCB0000000000000000000001 = {{\n\t\t\tisa = XCRemoteSwiftPackageReference;\n\t\t\t\
repositoryURL = \"https://example.com/Lib\";\n\t\t\trequirement = {{\n\t\t\t\tkind = \
upToNextMajorVersion;\n\t\t\t\tminimumVersion = \"1.2.0\";\n\t\t\t}};\n\t\t}};\n\t\t\
CE0000000000000000000001 = {{\n\t\t\tisa = XCSwiftPackageProductDependency;\n\t\t\tpackage = \
CB0000000000000000000001;\n\t\t\tproductName = LibKit;\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tpackageProductDependencies = (CE0000000000000000000001,);\n",
        ),
    );
    let doc = doc_with_objects(&objects);
    let (project, report) =
        hbr_pbxproj::import_project_report(&doc, None).expect("package lowering");
    let target = project.target("App").expect("target");
    assert_eq!(target.deps.len(), 1);
    assert_eq!(target.deps[0].kind, DependencyKind::Package);
    assert_eq!(target.deps[0].name, "LibKit");
    assert_eq!(report.packages.len(), 1);

    // An unknown requirement kind fails closed.
    let objects = format!(
        "\t\tCB0000000000000000000001 = {{\n\t\t\tisa = XCRemoteSwiftPackageReference;\n\t\t\t\
repositoryURL = \"https://example.com/Lib\";\n\t\t\trequirement = {{\n\t\t\t\tkind = \
starTrekk;\n\t\t\t}};\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tpackageProductDependencies = ();\n",
        ),
    );
    let doc = doc_with_objects(&objects);
    let error = hbr_pbxproj::import_project_report(&doc, None).expect_err("bad requirement");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0422");
}

/// Scope: base configuration references load through the real hbr-xcconfig
/// loader when a project root is available (ADR-0017 decision 6).
#[test]
fn base_configuration_reference_loads_the_xcconfig_file() {
    let root = scratch("baseconfig");
    fs::write(
        root.join("base.xcconfig"),
        "// shared\nOTHER_FLAG = -base\nGCC_OPTIMIZATION_LEVEL = 0\n",
    )
    .expect("xcconfig");
    let objects = format!(
        "\t\tFC0000000000000000000001 = {{\n\t\t\tisa = PBXFileReference;\n\t\t\tpath = \
base.xcconfig;\n\t\t\tsourceTree = SOURCE_ROOT;\n\t\t}};\n\t\t\
CC0000000000000000000001 = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tname = Debug;\n\t\t\t\
baseConfigurationReference = FC0000000000000000000001;\n\t\t\tbuildSettings = {{\n\t\t\t\t\
GCC_OPTIMIZATION_LEVEL = 2;\n\t\t\t}};\n\t\t}};\n\t\tCD0000000000000000000001 = {{\n\t\t\t\
isa = XCConfigurationList;\n\t\t\tbuildConfigurations = (CC0000000000000000000001,);\n\t\t}};\n{}",
        native_target(
            "AF0000000000000000000001",
            "App",
            "\t\t\tbuildConfigurationList = CD0000000000000000000001;\n",
        ),
    );
    let doc = doc_with_objects(&objects);
    let project = import_project(&doc, &root).expect("lowering with root");
    let target = project.target("App").expect("target");
    assert_eq!(
        target.settings.get("OTHER_FLAG").map(String::as_str),
        Some("-base"),
        "the base configuration's settings land under the target"
    );
    assert_eq!(
        target
            .settings
            .get("GCC_OPTIMIZATION_LEVEL")
            .map(String::as_str),
        Some("2"),
        "buildSettings override the base configuration"
    );
}
