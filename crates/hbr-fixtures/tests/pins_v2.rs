//! HM-08 acceptance pins (milestones/HM-08.md): every pin is quoted
//! verbatim in the comment above the test that encodes it. All tests run
//! on Linux with zero real tool invocations (T2).

use std::fs;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{
    FakeDriver, FixtureSet, FixtureTree, GoldenMode, PlistValue, ScriptStep, golden_check_str_with,
    info_plist, macho_object, thin_archive,
};

// HM-08 A1: "Two runs of any fixture builder produce byte-identical output."
//
// Every builder in the crate runs twice; the outputs must be equal, so
// goldens and bundle digests are stable across sessions (the hermeticity
// tests hash these bytes).
#[test]
fn a1_two_runs_of_any_fixture_builder_produce_byte_identical_output() {
    let object_a = macho_object(b"hobereau probe object").expect("object builds");
    let object_b = macho_object(b"hobereau probe object").expect("object builds");
    assert_eq!(object_a, object_b, "macho_object is deterministic");

    let archive_a = thin_archive(&[("probe.o".to_owned(), object_a.clone())]).expect("archive");
    let archive_b = thin_archive(&[("probe.o".to_owned(), object_a.clone())]).expect("archive");
    assert_eq!(archive_a, archive_b, "thin_archive is deterministic");

    let set_a = FixtureSet::build().expect("set builds");
    let set_b = FixtureSet::build().expect("set builds");
    assert_eq!(set_a, set_b, "FixtureSet is deterministic");

    let plist = PlistValue::dict([
        (
            "CFBundleIdentifier",
            PlistValue::String("dev.hobereau.demo".into()),
        ),
        (
            "CFBundleShortVersionString",
            PlistValue::String("0.1.0".into()),
        ),
        ("_build_number", PlistValue::Integer(7)),
    ]);
    let xml_a = plist.to_xml().expect("xml");
    let xml_b = plist.to_xml().expect("xml");
    assert_eq!(xml_a, xml_b, "XML plist is deterministic");

    let bin_a = plist.to_binary().expect("binary plist");
    let bin_b = plist.to_binary().expect("binary plist");
    assert_eq!(bin_a, bin_b, "binary plist is deterministic");
    assert!(bin_a.starts_with(b"bplist00"), "binary plist magic");

    let info_a = info_plist("dev.hobereau.demo", "Demo", "0.1.0");
    let info_b = info_plist("dev.hobereau.demo", "Demo", "0.1.0");
    assert_eq!(info_a, info_b, "info_plist is deterministic");

    let proj_a = FixtureTree::xcodeproj("Demo");
    let proj_b = FixtureTree::xcodeproj("Demo");
    assert_eq!(proj_a, proj_b, "xcodeproj_tree is deterministic");

    let pkg_a = FixtureTree::swiftpm_package("Demo");
    let pkg_b = FixtureTree::swiftpm_package("Demo");
    assert_eq!(pkg_a, pkg_b, "swiftpm_package_tree is deterministic");
}

// HM-08 A2: "FakeDriver drives a scripted multi-tool compile with zero real
// tool invocations; unmatched argv fails the test with an argv diff."
//
// The script answers a clang step and an ld step; both are recorded, and
// one unmatched invocation fails with the HBR-0301 argv diff.
#[test]
fn a2_fakedriver_drives_a_scripted_multi_tool_compile_with_zero_real_tools() {
    let cwd = scratch("a2-fake-compile");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["clang", "-c", "src/App.swift"],
            ToolResponse::plain(0, b"app.o bytes", Vec::new()),
        )
        .creates("build/obj/App.o", b"app.o bytes"),
        ScriptStep::new(
            &["ld", "-o", "build/bin/Demo"],
            ToolResponse::plain(0, b"linked", Vec::new()),
        ),
    ]);
    let compile = ToolRequest::new(&["clang", "-c", "src/App.swift"], &cwd, "compile");
    let link = ToolRequest::new(&["ld", "-o", "build/bin/Demo"], &cwd, "link");
    let compile_out = driver.run(&compile).expect("compile step matches");
    let link_out = driver.run(&link).expect("link step matches");
    assert_eq!(compile_out.exit, 0);
    assert_eq!(link_out.exit, 0);
    assert_eq!(
        fs::read(cwd.join("build/obj/App.o")).expect("the script created the object"),
        b"app.o bytes",
        "scripted steps write their files relative to the request cwd"
    );
    assert_eq!(
        driver.invocations().len(),
        2,
        "zero real tool invocations: every run is the scripted fake"
    );

    let stray = ToolRequest::new(&["swiftc", "-v"], &cwd, "stray");
    let diagnostic: Diagnostic = driver.run(&stray).expect_err("unmatched argv fails");
    assert_eq!(diagnostic.code().to_string(), "HBR-0301");
    let detail = diagnostic
        .context()
        .get("detail")
        .expect("the argv diff rides in the detail context");
    assert!(
        detail.contains("argv diff"),
        "unmatched argv fails the test with an argv diff: {detail}"
    );
    let _ = fs::remove_dir_all(&cwd);
}

// HM-08 A3: "Goldens update only when HBR_UPDATE_GOLDENS=1."
//
// The harness is exercised through the explicit-mode API (tests never
// mutate the process env): Compare mode fails a mismatch and leaves the
// file untouched; Update mode rewrites it.
#[test]
fn a3_goldens_update_only_when_hbr_update_goldens_is_one() {
    let dir = scratch("golden-a3");
    let golden = dir.join("render.txt");
    fs::write(&golden, b"expected render\n").expect("golden seeded");

    // Compare mode with a differing render: fails, file untouched.
    let mismatch = golden_check_str_with(&golden, "different render", GoldenMode::Compare);
    assert!(
        mismatch.is_err(),
        "a differing render fails in compare mode"
    );
    assert_eq!(
        fs::read(&golden).expect("golden intact"),
        b"expected render\n",
        "a failed comparison leaves the golden untouched"
    );

    // Update mode: the render lands in the file.
    golden_check_str_with(&golden, "new render\n", GoldenMode::Update).expect("update mode writes");
    assert_eq!(fs::read(&golden).expect("updated"), b"new render\n");

    // Compare mode with a matching render: passes.
    golden_check_str_with(&golden, "new render\n", GoldenMode::Compare)
        .expect("a matching render passes");
    let _ = fs::remove_dir_all(&dir);
}

// HM-08 A4: "Every fixture tree can be built under two roots and the
// outputs are identical modulo the root prefix."
//
// The built-in trees (SwiftPM package, xcodeproj) plus a hand-assembled
// tree are placed under two roots; both materializations carry the same
// relative paths and byte contents.
#[test]
fn a4_every_fixture_tree_builds_under_two_roots_identically_modulo_the_prefix() {
    let trees = [
        ("swiftpm", FixtureTree::swiftpm_package("Demo")),
        ("xcodeproj", FixtureTree::xcodeproj("Demo")),
        (
            "manual",
            FixtureTree::new().add_file("Info.plist", info_plist("dev.hobereau.demo", "Demo", "1")),
        ),
    ];
    for (name, tree) in trees {
        let root_a = scratch(&format!("a4-{name}-a"));
        let root_b = scratch(&format!("a4-{name}-b"));
        tree.place(&root_a).expect("places under root a");
        tree.place(&root_b).expect("places under root b");
        let files_a = walk_files(&root_a);
        let files_b = walk_files(&root_b);
        let rel_a: Vec<String> = files_a
            .iter()
            .filter_map(|p| p.strip_prefix(&root_a).ok())
            .map(|p| p.display().to_string())
            .collect();
        let rel_b: Vec<String> = files_b
            .iter()
            .filter_map(|p| p.strip_prefix(&root_b).ok())
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(rel_a, rel_b, "{name}: same relative paths under both roots");
        assert!(!rel_a.is_empty(), "{name}: the tree is not empty");
        for (path_a, path_b) in files_a.iter().zip(files_b.iter()) {
            assert_eq!(
                fs::read(path_a).expect("a bytes"),
                fs::read(path_b).expect("b bytes"),
                "{name}: {} bytes identical modulo the root prefix",
                path_a.display()
            );
        }
        let _ = fs::remove_dir_all(&root_a);
        let _ = fs::remove_dir_all(&root_b);
    }
}

/// Recursively lists files under `root`, sorted (deterministic walks).
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// A temp dir under the system temp root, unique per test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-fixtures-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}
