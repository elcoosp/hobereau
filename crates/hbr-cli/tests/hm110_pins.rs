//! The HM-110 CLI pin suite: `hobereau generate [--check]` rides the
//! real lowering (`load_project` over the demo app) and the real
//! generator — the report prints, the project writes deterministically,
//! and `--check` refuses a byte drift typed (`HBR-2502`).

use std::fs;
use std::path::{Path, PathBuf};

use hbr_cli::cli::run_argv_with_output;

/// Runs one argv slice with captured streams and returns
/// `(exit, stdout, stderr)`.
fn run(argv: &[&str]) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(argv, None, None, &mut out, &mut err).expect("argv runs");
    (
        exit,
        String::from_utf8(out).expect("stdout is UTF-8"),
        String::from_utf8(err).expect("stderr is UTF-8"),
    )
}

/// Copies one file tree recursively (the demo app's inputs).
fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    for entry in walk_files(source)? {
        let relative = entry.strip_prefix(source).expect("entry under source");
        let target = destination.join(relative);
        std::fs::create_dir_all(target.parent().expect("parent"))?;
        std::fs::copy(&entry, &target)?;
    }
    Ok(())
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            out.extend(walk_files(&path)?);
        } else {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// The demo app in a scratch root, with its path returned (the label
/// is unique per test — the tests run in parallel).
fn demo_app(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-cli-hm110-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch dir is creatable");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/hello-macos")
        .canonicalize()
        .expect("the hello-macos demo app exists");
    copy_tree(&source, &root).expect("the demo app copies");
    root
}

/// `hobereau generate` writes the deterministic project: the report
/// prints, `HelloApp.xcodeproj` lands, and the document lowers through
/// the real import stack (the synchronized folder enumerates the demo
/// app's real `Sources/HelloApp`).
#[test]
fn generate_writes_the_project_over_the_real_lowering() {
    let root = demo_app("writes");
    let (exit, out, err) = run(&[
        "hobereau",
        "generate",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(exit, 0, "generate exits 0: {out} / {err}");
    assert!(
        out.contains("HelloApp.xcodeproj"),
        "the human line names the project directory: {out}"
    );

    let pbxproj_path = root.join("HelloApp.xcodeproj/project.pbxproj");
    let text = fs::read_to_string(&pbxproj_path).expect("the project file writes");
    assert!(text.contains("objectVersion = 77;"));
    assert!(text.contains("PBXFileSystemSynchronizedRootGroup"));
    assert!(text.contains("PBXAggregateTarget"));

    let (imported, _) =
        hbr_pbxproj::import_project_report(&text, Some(&root)).expect("the document lowers");
    let target = imported
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("the demo target lowers");
    assert_eq!(
        target.sources,
        vec!["@repo/Sources/HelloApp/Hello.swift".to_owned()],
        "the synchronized folder enumerates the real directory"
    );
    assert_eq!(
        target.resources,
        vec!["@repo/Sources/HelloApp/Assets/carrot.txt".to_owned()],
        "the declared resource rides the same enumeration"
    );

    // The shared scheme lands with the project.
    let scheme = root.join("HelloApp.xcodeproj/xcshareddata/xcschemes/HelloApp.xcscheme");
    assert!(scheme.exists(), "the shared scheme writes: {out}");
}

/// Two runs are byte-identical (A2's determinism at the CLI level), and
/// `generate --check` passes over the freshly written project.
#[test]
fn generate_is_byte_stable_and_check_passes() {
    let root = demo_app("byte-stable");
    let (exit, _, err) = run(&[
        "hobereau",
        "generate",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(exit, 0, "{err}");
    let first = fs::read_to_string(root.join("HelloApp.xcodeproj/project.pbxproj"))
        .expect("the first write");

    let (exit, _, _) = run(&[
        "hobereau",
        "generate",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(exit, 0);
    let second = fs::read_to_string(root.join("HelloApp.xcodeproj/project.pbxproj"))
        .expect("the second write");
    assert_eq!(first, second, "regeneration is byte-identical");

    let (exit, out, err) = run(&[
        "hobereau",
        "generate",
        "--check",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(
        exit, 0,
        "check passes over a fresh generation: {out} / {err}"
    );
    assert!(out.contains("matches the current model"), "{out}");
}

/// `generate --check` over an edited project refuses typed (`HBR-2502`)
/// with exit 1 — Xcode rewrites generated projects on open, and the
/// check catches exactly that drift instead of silently accepting it.
#[test]
fn generate_check_refuses_drift_typed() {
    let root = demo_app("drift");
    let (exit, _, err) = run(&[
        "hobereau",
        "generate",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(exit, 0, "{err}");
    let path = root.join("HelloApp.xcodeproj/project.pbxproj");
    let text = fs::read_to_string(&path).expect("the project reads");
    // The simulated Xcode rewrite: one byte-level edit inside the file.
    fs::write(
        &path,
        text.replace("objectVersion = 77;", "objectVersion = 56;"),
    )
    .expect("the drift writes");

    let (exit, _, err) = run(&[
        "hobereau",
        "generate",
        "--check",
        "--repo",
        root.to_str().expect("utf8"),
    ]);
    assert_eq!(exit, 1, "a drifted project refuses with exit 1");
    assert!(err.contains("drift"), "the refusal names the drift: {err}");
}
