//! HM-114 pins — `DocC` documentation actions.
//!
//! Every acceptance pin is quoted verbatim above the test that encodes it
//! (docs/ARCHITECTURE.md testing tiers). The execution-path tests drive
//! `Action::run` directly over the real `ToolDriver` seam with the
//! `FakeDriver` script (zero real tool invocations); the argv goldens pin
//! the documented tool surfaces. Refresh goldens with
//! `HBR_UPDATE_GOLDENS=1`.

mod common;

use hbr_events::{Event, EventSink};

use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    CatalogDetection, DoccOptions, DoccPlan, SymbolGraphTool, detect_catalogs, docc_plan,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, golden_check_str};

/// Writes `root`/`rel` with `text`, creating parent directories (the
/// test-local fixture writer; the shared `exec` module stays unmounted
/// because this suite drives its own `ExecCtx`).
fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dir is creatable");
    std::fs::write(&path, text).expect("fixture file is writable");
}

/// The no-op sink for the direct `Action::run` drives (the assertions
/// read tool behavior, not journal output).
struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}

/// A Swift target with a `.docc` catalog and one C-family source, the
/// fixture the argv goldens ride.
fn docc_target() -> hbr_model::Target {
    hbr_model::Target::new(
        "App",
        hbr_model::Product::Application,
        vec![
            "Sources/App/App.swift".to_owned(),
            "Sources/App/Shim.m".to_owned(),
        ],
    )
}

fn fixture_target(root: &Path) -> hbr_model::Target {
    put(root, "Sources/App/App.swift", "struct App {}\n");
    put(root, "Sources/App/Shim.m", "int shim(void) { return 0; }\n");
    put(
        root,
        "Sources/App/Docs.docc/Info.plist",
        "<plist><dict><key>CFBundleIdentifier</key><string>app</string></dict></plist>",
    );
    put(root, "Sources/App/Docs.docc/App.md", "# App\n");
    docc_target()
}

fn plan_in(root: &Path, options: &DoccOptions) -> DoccPlan {
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    docc_plan(&common::config(root, driver), &docc_target(), options)
        .expect("docc plan is plannable")
}

// HM-114 A1: "Symbol graph extraction and docc convert actions are planned
// with documented argv and cached by input digests (goldens)."
#[test]
fn a1_symbol_graph_and_convert_argv_golden() {
    let root = common::scratch("hm114-a1");
    fixture_target(&root);
    let plan = plan_in(&root, &DoccOptions::default());
    // The plan carries one swift symbol-graph extraction over the Swift
    // sources, one clang -extract-api per C-family TU and one docc convert
    // over the detected catalog.
    let ids: Vec<String> = plan.actions.iter().map(|a| a.id().to_string()).collect();
    assert_eq!(
        ids.len(),
        3,
        "swift extraction, clang extraction, convert: {ids:?}"
    );
    assert!(
        ids[0].starts_with("docc:symbol-graph:swift:App"),
        "swift extraction first: {ids:?}"
    );
    assert!(
        ids[1].starts_with("docc:symbol-graph:clang:App:"),
        "clang extraction second: {ids:?}"
    );
    assert!(
        ids[2].starts_with("docc:convert:App"),
        "convert last: {ids:?}"
    );
    // The documented argv, root-erased, pinned by the golden.
    let golden_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm114_docc_plan_v1.txt");
    golden_check_str(&golden_path, &format!("{}\n", plan.rendered())).expect("golden argv matches");
}

/// HM-114 A1 (cache half): an input-digest change rekeys the actions —
/// the same plan re-planned over an edited source produces different
/// action keys, while an unrelated edit (the catalog markdown) leaves the
/// symbol-graph keys untouched and rekeys only the convert.
#[test]
fn a1_keys_follow_input_digests() {
    let root = common::scratch("hm114-a1-keys");
    fixture_target(&root);
    let plan = plan_in(&root, &DoccOptions::default());
    put(&root, "Sources/App/App.swift", "struct App { var v = 2 }\n");
    let edited = plan_in(&root, &DoccOptions::default());
    let key = |p: &DoccPlan, prefix: &str| {
        p.actions
            .iter()
            .find(|a| a.id().as_str().starts_with(prefix))
            .expect("action exists")
            .key()
            .to_string()
    };
    let sg_before = key(&plan, "docc:symbol-graph:swift");
    let sg_after = key(&edited, "docc:symbol-graph:swift");
    assert_ne!(
        sg_before, sg_after,
        "edited source rekeys the swift extraction"
    );
    // The catalog markdown rides only the convert's inputs.
    put(&root, "Sources/App/Docs.docc/App.md", "# App v2\n");
    let catalog_edit = plan_in(&root, &DoccOptions::default());
    assert_eq!(
        key(&edited, "docc:symbol-graph:swift"),
        key(&catalog_edit, "docc:symbol-graph:swift"),
        "catalog edit leaves the extraction key untouched"
    );
    assert_ne!(
        key(&edited, "docc:convert"),
        key(&catalog_edit, "docc:convert"),
        "catalog edit rekeys the convert"
    );
}

/// HM-114 A1 (execution half): the planned actions run through the REAL
/// `ToolDriver` seam — the fake steps create the declared outputs and the
/// actions read them back as payloads.
#[test]
fn a1_actions_run_through_the_tool_driver_seam() {
    let root = common::scratch("hm114-a1-run");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/docs/App/App.symbols.json", "{}"),
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/docs/App/Shim.symbols.json", "{}"),
        ScriptStep::new(&["docc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/docs/App/output/index.html", "<html></html>"),
    ]));
    let plan = docc_plan(
        &common::config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>),
        &fixture_target(&root),
        &DoccOptions::default(),
    )
    .expect("plan is plannable");
    let ctx = hbr_graph::ExecCtx {
        build_id: "hm114".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    for action in &plan.actions {
        action
            .run(&ctx)
            .expect("every planned action runs over the driver seam");
    }
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 3, "one tool run per action");
    let argv: Vec<Vec<String>> = invocations
        .iter()
        .map(|request| request.argv.clone())
        .collect();
    // The swift extraction argv (documented surface).
    assert_eq!(argv[0][0], "swiftc");
    assert!(argv[0].contains(&"-emit-symbol-graph".to_owned()));
    assert!(
        argv[0]
            .windows(2)
            .any(|w| w[0] == "-emit-symbol-graph-dir" && w[1] == "build/docs/App"),
        "graph dir is the planned output dir: {:?}",
        argv[0]
    );
    // The clang extraction argv (documented surface, per TU).
    assert_eq!(argv[1][0], "clang");
    assert!(
        argv[1]
            .windows(2)
            .any(|w| w[0] == "--extract-api-output-path"
                && w[1] == "build/docs/App/Shim.symbols.json"),
        "per-TU output path: {:?}",
        argv[1]
    );
    // The convert argv (documented surface) rides the detected catalog and
    // the additional-symbol-graph dir.
    assert_eq!(argv[2][0], "docc");
    assert_eq!(argv[2][1], "convert");
    assert!(
        argv[2].contains(&"Sources/App/Docs.docc".to_owned()),
        "catalog path rides the argv: {:?}",
        argv[2]
    );
    assert!(
        argv[2]
            .windows(2)
            .any(|w| w[0] == "--additional-symbol-graph-dir" && w[1] == "build/docs/App"),
        "symbol-graph dir rides the convert: {:?}",
        argv[2]
    );
}

// HM-114 A2: "Static hosting transform output is deterministic (tree
// digest equal across roots)."
#[test]
fn a2_hosting_transform_deterministic_across_roots() {
    let tree = |root: &Path| {
        put(
            root,
            "output/index.html",
            "<html><head><link rel=stylesheet href=\"/css/site.css\"><script src=\"/js/tw.js\"></script></head></html>",
        );
        put(
            root,
            "output/css/site.css",
            "body { background: url(/img/bg.png); }\n",
        );
        put(root, "output/js/tw.js", "fetch(\"/data/store.json\");\n");
        put(
            root,
            "output/data/store.json",
            "{\"url\": \"/documentation/app\"}\n",
        );
        // Binary assets pass through byte-identical.
        put(root, "output/img/bg.png", "\u{0}\u{1}binary");
        hbr_compile::apply_hosting_transform(&root.join("output"), "/docs")
            .expect("transform succeeds")
    };
    let root_a = common::scratch("hm114-a2-a");
    let root_b = common::scratch("hm114-a2-b");
    let report_a = tree(&root_a);
    let _report_b = tree(&root_b);
    let digest_a = hbr_compile::docc_tree_digest(&root_a.join("output")).expect("digestable");
    let digest_b = hbr_compile::docc_tree_digest(&root_b.join("output")).expect("digestable");
    assert_eq!(digest_a, digest_b, "tree digest equal across roots");
    assert!(
        report_a.rewritten >= 4,
        "every root-absolute reference rewritten"
    );
    // The rewritten shape: the base path prefixes the root-absolute
    // references; protocol-relative and data references stay untouched.
    let index = std::fs::read_to_string(root_a.join("output/index.html")).expect("readable");
    assert!(
        index.contains("href=\"/docs/css/site.css\""),
        "html rewritten: {index}"
    );
    assert!(
        index.contains("src=\"/docs/js/tw.js\""),
        "script rewritten: {index}"
    );
    let css = std::fs::read_to_string(root_a.join("output/css/site.css")).expect("readable");
    assert!(
        css.contains("url(/docs/img/bg.png)"),
        "css rewritten: {css}"
    );
    let json = std::fs::read_to_string(root_a.join("output/data/store.json")).expect("readable");
    assert!(
        json.contains("\"url\": \"/docs/documentation/app\""),
        "json rewritten: {json}"
    );
    let binary = std::fs::read(root_a.join("output/img/bg.png")).expect("readable");
    assert_eq!(binary, b"\x00\x01binary", "binary asset byte-identical");
    // The transform is idempotent: a second pass over the transformed tree
    // changes nothing (the base path is never double-prefixed).
    hbr_compile::apply_hosting_transform(&root_a.join("output"), "/docs")
        .expect("second transform succeeds");
    let digest_again = hbr_compile::docc_tree_digest(&root_a.join("output")).expect("digestable");
    assert_eq!(digest_a, digest_again, "transform idempotent");
}

/// HM-114 A2 (guard half): an invalid hosting base path refuses typed
/// before any tree is touched.
#[test]
fn a2_hosting_base_path_validated() {
    for bad in ["docs", "/docs/../etc", "//cdn", "/", ""] {
        let error = hbr_compile::validate_hosting_base_path(bad)
            .expect_err("invalid base path refuses typed");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0636",
            "HBR-0636 for {bad:?}"
        );
    }
    hbr_compile::validate_hosting_base_path("/docs").expect("valid base path accepted");
    hbr_compile::validate_hosting_base_path("/docs/site").expect("nested base path accepted");
}

// HM-114 A3: "A target without a .docc catalog still produces
// symbol-graph-only docs when requested."
#[test]
fn a3_symbol_graph_only_without_catalog() {
    let root = common::scratch("hm114-a3");
    put(&root, "Sources/App/App.swift", "struct App {}\n");
    let target = hbr_model::Target::new(
        "App",
        hbr_model::Product::Application,
        vec!["Sources/App/App.swift".to_owned()],
    );
    assert!(
        matches!(
            detect_catalogs(&root, &target).expect("detection succeeds"),
            CatalogDetection::None
        ),
        "no catalog in the fixture tree"
    );
    let options = DoccOptions {
        symbol_graph_only: true,
        ..DoccOptions::default()
    };
    let plan = docc_plan(
        &common::config(&root, Arc::new(FakeDriver::new(Vec::new()))),
        &target,
        &options,
    )
    .expect("symbol-graph-only plan is plannable");
    // The synthesized catalog rides the build dir (deterministic bytes)
    // and the convert consumes it.
    let synthesized = plan.synthesized_catalog.as_ref().expect("synthesized");
    assert_eq!(synthesized.catalog_rel, "build/docs/App/App.docc");
    let plist = &synthesized.files["Info.plist"];
    assert!(
        plist.contains("CFBundleIdentifier") && plist.contains("App"),
        "the synthesized Info.plist carries the module identity: {plist}"
    );
    // The extracted symbol graphs ride the convert's
    // additional-symbol-graph-dir, never invented catalog content.
    let convert_argv = &plan.entries.last().expect("convert entry").argv;
    assert!(
        convert_argv
            .windows(2)
            .any(|w| w[0] == "--additional-symbol-graph-dir" && w[1] == "build/docs/App"),
        "symbol graphs ride the synthesized convert: {convert_argv:?}"
    );
    let ids: Vec<String> = plan.actions.iter().map(|a| a.id().to_string()).collect();
    assert!(
        ids.last()
            .expect("non-empty")
            .starts_with("docc:convert:App"),
        "convert rides the synthesized catalog: {ids:?}"
    );
    // The synthesized bytes are deterministic: re-planning under a second
    // root yields the identical catalog files.
    let root_b = common::scratch("hm114-a3-b");
    put(&root_b, "Sources/App/App.swift", "struct App {}\n");
    let plan_b = docc_plan(
        &common::config(&root_b, Arc::new(FakeDriver::new(Vec::new()))),
        &target,
        &options,
    )
    .expect("second plan plannable");
    assert_eq!(
        plan.synthesized_catalog.expect("synthesized").files,
        plan_b.synthesized_catalog.expect("synthesized").files,
        "synthesized catalog bytes identical across roots"
    );
}

/// HM-114 A3 (detection half): the `.docc` auto-detection finds the
/// catalog under the target's source dirs, refuses a catalog without an
/// `Info.plist` typed (HBR-0634) and an ambiguous two-catalog target
/// typed (HBR-0635).
#[test]
fn a3_catalog_detection_refuses_typed() {
    let root = common::scratch("hm114-a3-detect");
    put(&root, "Sources/App/Docs.docc/Info.plist", "<plist/>");
    let found = detect_catalogs(&root, &docc_target()).expect("detection succeeds");
    assert!(
        matches!(&found, CatalogDetection::One(path) if path == "Sources/App/Docs.docc"),
        "the single catalog is found: {found:?}"
    );
    // A catalog without Info.plist refuses typed.
    let root_bad = common::scratch("hm114-a3-noplist");
    put(&root_bad, "Sources/App/Docs.docc/App.md", "# App\n");
    let error = detect_catalogs(&root_bad, &docc_target()).expect_err("missing Info.plist refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0634");
    // Two catalogs refuse typed.
    let root_two = common::scratch("hm114-a3-two");
    put(&root_two, "Sources/App/Docs.docc/Info.plist", "<plist/>");
    put(&root_two, "Sources/App/Alt.docc/Info.plist", "<plist/>");
    let error = detect_catalogs(&root_two, &docc_target()).expect_err("ambiguous refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0635");
}

/// HM-114 (probe half): the plan over a target with no compilable sources
/// refuses typed (HBR-0638) — symbol-graph-only docs need something to
/// extract.
#[test]
fn empty_target_refuses_typed() {
    let root = common::scratch("hm114-empty");
    let target = hbr_model::Target::new("Empty", hbr_model::Product::Application, Vec::new());
    let error = docc_plan(
        &common::config(&root, Arc::new(FakeDriver::new(Vec::new()))),
        &target,
        &DoccOptions {
            symbol_graph_only: true,
            ..DoccOptions::default()
        },
    )
    .expect_err("no sources refuses typed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0638");
    let _ = SymbolGraphTool::Swift;
}
