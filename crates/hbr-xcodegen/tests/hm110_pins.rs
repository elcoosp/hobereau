//! The HM-110 pin suite (`milestones/HM-110.md`): every acceptance pin
//! quoted verbatim above the test that encodes it. The suite rides the
//! real seams — `hbr_pbxproj::sync::enumerate` plans the synchronized
//! folders, `hbr_pbxproj::import_project_report` is the A1 round-trip
//! oracle, `hbr_pbxproj::import_schemes_in` reads the generated schemes,
//! and `hbr_pbxproj::parse` feeds the lossless editor.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_model::{Importer, Product, Project, Target};
use hbr_pbxproj::{ParseLimits, import_schemes_in};

use hbr_xcodegen::{
    GenerateOptions, canonicalize, generate_project, set_project_build_setting,
    set_target_build_setting,
};

/// Reconstructs the printed bytes from the source plus every splice the
/// report carried (the A3 "only the edited bytes moved" property).
fn spliced(source: &str, report: &hbr_xcodegen::EditReport) -> String {
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for splice in &report.splices {
        out.push_str(&source[cursor..splice.range.start]);
        out.push_str(&splice.new_verbatim);
        cursor = splice.range.end;
    }
    out.push_str(&source[cursor..]);
    out
}

/// The scratch root the disk-backed fixtures live under (the sync
/// enumeration is real, so the tree must exist).
fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-xcodegen-hm110-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch root");
    dir
}

/// Writes one file under `root` (creating parent directories).
fn put(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture dir");
    fs::write(path, body).expect("fixture file");
}

/// The pinned fixture tree: sources in UNSORTED declaration order, an
/// unclaimed `Info.plist` and a nested unclaimed `notes.md` (both become
/// membership exceptions), and one classified resource.
fn fixture(root: &Path) -> Project {
    put(root, "Sources/App/main.swift", "// main\n");
    put(root, "Sources/App/util.swift", "// util\n");
    put(root, "Sources/App/deep/helper.swift", "// helper\n");
    put(root, "Sources/App/Info.plist", "<plist/>\n");
    put(root, "Sources/App/deep/notes.md", "notes\n");
    put(root, "Sources/App/Resources/asset.png", "png\n");

    let target = Target::new(
        "App",
        Product::Application,
        vec![
            "Sources/App/main.swift".to_owned(),
            "Sources/App/util.swift".to_owned(),
            "Sources/App/deep/helper.swift".to_owned(),
        ],
    )
    .with_settings(BTreeMap::from([(
        "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
        "com.example.app".to_owned(),
    )]));
    let target = {
        let mut target = target;
        target.resources = vec!["Sources/App/Resources/asset.png".to_owned()];
        target
    };
    Project::new("Demo")
        .with_target(target)
        .with_settings(BTreeMap::from([(
            "SWIFT_VERSION".to_owned(),
            "6.0".to_owned(),
        )]))
}

/// HM-110 A1: "Generated pbxproj parses and lowers to a model equal to
/// the source model (round-trip property)."
///
/// The equality is against the canonical form the generator documents:
/// import-sorted targets, `@repo/`-anchored paths in enumeration order,
/// the `MACOSX_DEPLOYMENT_TARGET`/`SDKROOT` settings import reads
/// `min_os`/platform from, and the pbxproj import provenance. The
/// imported model must equal that form exactly — nothing lost, nothing
/// invented (a model carrying what the synchronized shape cannot
/// represent refuses typed instead of being silently dropped).
#[test]
fn a1_generated_pbxproj_lowers_to_a_model_equal_to_the_source_model() {
    let root = scratch("a1");
    let project = fixture(&root);

    let canonical = canonicalize(&project, &root).expect("the fixture is generateable");
    let generated =
        generate_project(&project, &root, &GenerateOptions::default()).expect("generate");

    let imported = generated
        .round_trip(&root)
        .expect("the generated document lowers through the real import stack");
    assert_eq!(
        imported,
        canonical.to_project(),
        "round-trip: import(generate(model)) must equal the canonical model"
    );

    // The imported target carries the enumeration-ordered, `@repo/`
    // anchored lists; the unclaimed disk files became exceptions, never
    // sources.
    let target = &imported.targets[0];
    assert_eq!(target.name, "App");
    assert_eq!(target.product, Product::Application);
    assert_eq!(
        target.sources,
        vec![
            "@repo/Sources/App/deep/helper.swift".to_owned(),
            "@repo/Sources/App/main.swift".to_owned(),
            "@repo/Sources/App/util.swift".to_owned(),
        ]
    );
    assert_eq!(
        target.resources,
        vec!["@repo/Sources/App/Resources/asset.png".to_owned()]
    );
    assert_eq!(target.headers, Vec::<String>::new());
    assert_eq!(target.min_os, "13.0");
    assert_eq!(
        target.settings.get("MACOSX_DEPLOYMENT_TARGET"),
        Some(&"13.0".to_owned())
    );
    assert_eq!(target.settings.get("SDKROOT"), Some(&"macosx".to_owned()));
    assert_eq!(
        target.settings.get("PRODUCT_BUNDLE_IDENTIFIER"),
        Some(&"com.example.app".to_owned())
    );
    assert_eq!(
        imported.provenance.as_ref().map(|p| p.importer),
        Some(Importer::Pbxproj)
    );
    assert_eq!(
        imported.settings.get("SWIFT_VERSION"),
        Some(&"6.0".to_owned())
    );
}

/// HM-110 A2: "Object IDs are deterministic and stable under unrelated
/// edits (golden diff minimal)."
///
/// Two runs emit byte-identical documents; adding a target ("Extra")
/// keeps every object id of the base document (no id is renamed), and
/// the base document is golden-stable.
#[test]
fn a2_object_ids_are_deterministic_and_stable_under_unrelated_edits() {
    let root = scratch("a2");
    let base = fixture(&root);
    let base_generated =
        generate_project(&base, &root, &GenerateOptions::default()).expect("base generates");
    let again = generate_project(&base, &root, &GenerateOptions::default()).expect("regenerates");
    assert_eq!(
        base_generated.pbxproj, again.pbxproj,
        "two runs are byte-identical (A2 determinism)"
    );

    // The unrelated edit: a second target with its own folder. Every
    // 24-hex object id of the base document must survive it.
    let extended_root = scratch("a2-extended");
    put(&extended_root, "Sources/Extra/lib.swift", "// extra\n");
    let mut extended = fixture(&extended_root);
    let extra = Target::new(
        "Extra",
        Product::StaticLib,
        vec!["Sources/Extra/lib.swift".to_owned()],
    );
    extended = extended.with_target(extra);
    let extended_generated =
        generate_project(&extended, &extended_root, &GenerateOptions::default())
            .expect("extended generates");

    let base_ids = object_ids(&base_generated.pbxproj);
    let extended_ids = object_ids(&extended_generated.pbxproj);
    assert_ne!(base_ids, Vec::<String>::new(), "the pin collects ids");
    for id in &base_ids {
        assert!(
            extended_ids.contains(id),
            "object id {id} must be stable under the unrelated target addition"
        );
    }

    // The golden (A2's "golden diff minimal" anchor): the base document
    // is byte-stable across sessions; refresh with HBR_UPDATE_GOLDENS=1.
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm110_generated_pbxproj_v1.txt");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        fs::create_dir_all(golden_path.parent().expect("golden dir")).expect("golden dir");
        fs::write(&golden_path, &base_generated.pbxproj).expect("golden file is writable");
    } else {
        let stored = fs::read_to_string(&golden_path)
            .expect("golden file exists; refresh with HBR_UPDATE_GOLDENS=1");
        assert_eq!(
            base_generated.pbxproj, stored,
            "the generated pbxproj is golden-stable"
        );
    }
}

/// Collects the 24-hex object ids a generated document defines (the
/// `objects` dict keys, one per line inside the dict).
fn object_ids(pbxproj: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in pbxproj.lines() {
        let trimmed = line.trim_start();
        if trimmed.len() >= 25
            && trimmed.as_bytes()[24] == b' '
            && trimmed[..24].bytes().all(|b| b.is_ascii_hexdigit())
        {
            ids.push(trimmed[..24].to_owned());
        }
    }
    ids
}

/// HM-110 A3: "Editing an existing pbxproj through the CST preserves
/// unrelated bytes exactly."
///
/// The replace case swaps exactly the value node's byte range (the
/// report's splice reproduces the printed bytes from the source); the
/// insert case adds one entry inside the target's `buildSettings` dict;
/// an unknown target refuses typed (`HBR-2503`). A checked-in
/// real-world document edits losslessly through the project-level list.
#[test]
fn a3_editing_an_existing_pbxproj_through_the_cst_preserves_unrelated_bytes_exactly() {
    // The generated fixture document (a real synchronized-folder
    // project) carries a per-target configuration list.
    let root = scratch("a3");
    let project = fixture(&root);
    let generated =
        generate_project(&project, &root, &GenerateOptions::default()).expect("generate");
    let cst = hbr_pbxproj::parse(
        &generated.pbxproj,
        "project.pbxproj",
        &ParseLimits::default(),
    )
    .expect("the generated document parses losslessly");

    // Replace: the printed document equals the source with exactly the
    // spliced ranges swapped (one per configuration of the target's
    // list — Debug and Release both carry the key).
    let (edited, report) = set_target_build_setting(
        &cst,
        "App",
        "PRODUCT_BUNDLE_IDENTIFIER",
        "com.example.changed",
    )
    .expect("the target carries the setting");
    assert_eq!(
        edited.print(),
        spliced(cst.source(), &report),
        "only the value bytes moved"
    );
    assert_eq!(
        report.splices.len(),
        2,
        "Debug and Release both carry the key"
    );
    assert_eq!(
        report.splices[0].old_verbatim.as_deref(),
        Some("\"com.example.app\""),
        "the report carries the old verbatim value"
    );

    // The edited document still lowers, and the new value reads back.
    let imported = hbr_pbxproj::import_project_report(&edited.print(), Some(&root))
        .expect("the edited document still lowers")
        .0;
    assert_eq!(
        imported.targets[0]
            .settings
            .get("PRODUCT_BUNDLE_IDENTIFIER"),
        Some(&"com.example.changed".to_owned())
    );

    // Insert: a setting the target does not carry yet lands inside its
    // buildSettings dict; every byte outside the spliced range is
    // untouched.
    let (inserted, report) =
        set_target_build_setting(&cst, "App", "OTHER_SWIFT_FLAGS", "-enable-bare-slash-regex")
            .expect("the insert case");
    assert_eq!(
        inserted.print(),
        spliced(cst.source(), &report),
        "the insert splices one range per configuration"
    );
    assert!(
        report
            .splices
            .iter()
            .all(|splice| splice.old_verbatim.is_none())
    );
    let imported = hbr_pbxproj::import_project_report(&inserted.print(), Some(&root))
        .expect("the inserted document still lowers")
        .0;
    assert_eq!(
        imported.targets[0].settings.get("OTHER_SWIFT_FLAGS"),
        Some(&"-enable-bare-slash-regex".to_owned())
    );

    // A checked-in real-world document edits losslessly too: the
    // project-level list of the checked-in Simple fixture.
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/import-report/xcodeproj-clean/Simple.xcodeproj/project.pbxproj");
    let text = fs::read_to_string(&fixture_path).expect("the checked-in fixture reads");
    let fixture_cst =
        hbr_pbxproj::parse(&text, "project.pbxproj", &ParseLimits::default()).expect("parses");
    let (project_edited, report) =
        set_project_build_setting(&fixture_cst, "CODE_SIGN_IDENTITY", "Apple Development")
            .expect("the Simple fixture carries the project-level setting");
    assert_eq!(project_edited.print(), spliced(&text, &report));

    // Unknown target: typed refusal, never a silent no-op.
    let error = set_target_build_setting(&cst, "Missing", "SDKROOT", "macosx")
        .expect_err("an unknown target refuses");
    assert!(
        error.to_string().contains("Missing"),
        "the refusal names the target: {error}"
    );
}

/// HM-110 A4: "T3: xcodebuild -list accepts the generated project and
/// shows the expected schemes."
///
/// The real toolchain lane runs on the macOS corpus CI only (the
/// session sandbox has no Xcode); the scheme NAMES are T2-pinned below
/// through the real scheme reader, and this test asserts the full
/// acceptance on macOS.
#[test]
#[cfg(feature = "xcodegen-t3")]
#[ignore = "the real xcodebuild acceptance runs on the macOS corpus lane only"]
fn a4_xcodebuild_list_accepts_the_generated_project_and_shows_the_expected_schemes() {
    let root = scratch("a4-t3");
    let project = fixture(&root);
    let generated =
        generate_project(&project, &root, &GenerateOptions::default()).expect("generate");
    generated.write(&root).expect("the project writes");
    let project_dir = root.join(&generated.project_dir_name);

    // The spawn rides the sanctioned `hbr-exec` seam (HM-07 A1: no
    // direct process spawn outside `crates/hbr-exec`); the request shape
    // is the current `ToolRequest` (HM-111 drift: the lane test had been
    // written against an older API shape and never compiled under
    // `--all-features` — the previous session's ledger marked the
    // final-tree gate re-run NOT-RUN).
    let driver = hbr_exec::RealDriver::new();
    let project_arg = project_dir.to_string_lossy().into_owned();
    let request = hbr_exec::ToolRequest::new(
        &["xcodebuild", "-list", "-project", project_arg.as_str()],
        &root,
        "xcodegen-t3",
    );
    let response =
        hbr_exec::ToolDriver::run(&driver, &request).expect("xcodebuild runs on the macOS lane");
    assert!(
        response.exit == 0 && response.signal.is_none(),
        "xcodebuild -list accepts the generated project: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    let stdout = String::from_utf8_lossy(&response.stdout);
    assert!(
        stdout.contains("App"),
        "the expected scheme is listed: {stdout}"
    );
}

/// T2 (A4's Linux half): the generated schemes parse through the REAL
/// scheme reader and carry the expected names — the documents
/// `xcodebuild -list` will discover.
#[test]
fn generated_schemes_parse_through_the_real_scheme_reader() {
    let root = scratch("schemes");
    let project = fixture(&root);
    let generated =
        generate_project(&project, &root, &GenerateOptions::default()).expect("generate");
    generated.write(&root).expect("the project writes");
    let project_dir = root.join(&generated.project_dir_name);

    let schemes = import_schemes_in(&project_dir).expect("the schemes parse");
    let names: Vec<&str> = schemes
        .iter()
        .map(|(scheme, _)| scheme.name.as_str())
        .collect();
    assert_eq!(names, vec!["App"], "one shared scheme per native target");
}

/// T2: the generator is idempotent over its own output — generating
/// from the re-imported model reproduces the same document (the
/// regenerate-over-Xcode-edits recovery story).
#[test]
fn generation_is_idempotent_over_its_own_output() {
    let root = scratch("idem");
    let project = fixture(&root);
    let first = generate_project(&project, &root, &GenerateOptions::default()).expect("generate");
    let imported = first.round_trip(&root).expect("round-trips");
    let second =
        generate_project(&imported, &root, &GenerateOptions::default()).expect("regenerates");
    assert_eq!(
        first.pbxproj, second.pbxproj,
        "generate(import(generate(p))) == generate(p)"
    );
}

/// T2: shape refusals are typed (`HBR-2501`) — a model file that is not
/// on disk cannot become a synchronized folder (membership is
/// disk-backed, the same rule the import enforces).
#[test]
fn a_model_file_that_is_not_on_disk_refuses_typed() {
    let root = scratch("refusal-disk");
    let mut project = fixture(&root);
    let mut target = project.targets.remove(0);
    target.sources.push("Sources/App/ghost.swift".to_owned());
    project = Project::new("Demo").with_target(target);
    let error = canonicalize(&project, &root).expect_err("the ghost file refuses");
    assert!(
        error.to_string().contains("ghost.swift"),
        "the refusal names the missing file: {error}"
    );
    assert_eq!(error.diagnostic().code().raw(), 2501, "HBR-2501");
    assert!(error.diagnostic().remediation().starts_with("check"));
}
