//! The HM-114 CLI pin suite: `hobereau doc build|preview` rides the real
//! lowering (`load_project` over the demo app) and the real docc planner
//! — the typed probe refusal (`HBR-0633`) on a host without `docc`, the
//! full build through real stub tools on the PATH (the `RealDriver`
//! spawns the scripts; zero Apple tools needed), the deterministic tree
//! digest and the static-hosting transform.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hbr_cli::cli::run_argv_with_output;

/// The stub `swiftc`: writes the module's symbol graph under the
/// `-emit-symbol-graph-dir` value (the documented extraction contract).
const SWIFTC_STUB: &str = r#"#!/bin/sh
mod=""; dir=""
while [ $# -gt 0 ]; do
  case "$1" in
    -module-name) mod="$2"; shift 2;;
    -emit-symbol-graph-dir) dir="$2"; shift 2;;
    *) shift;;
  esac
done
mkdir -p "$dir"
printf '{"module":"%s"}\n' "$mod" > "$dir/$mod.symbols.json"
"#;

/// The stub `clang`: writes the `--extract-api-output-path` file.
const CLANG_STUB: &str = r#"#!/bin/sh
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --extract-api-output-path) out="$2"; shift 2;;
    *) shift;;
  esac
done
mkdir -p "$(dirname "$out")"
printf '{"tu":true}\n' > "$out"
"#;

/// The stub `docc`: writes the convert output tree under the
/// `--output-path` value, carrying root-absolute references the hosting
/// transform rewrites.
const DOCC_STUB: &str = r#"#!/bin/sh
out=""; prev=""
for arg in "$@"; do
  if [ "$prev" = "--output-path" ]; then out="$arg"; fi
  prev="$arg"
done
mkdir -p "$out/css" "$out/js"
printf '<html><head><link rel=stylesheet href="/css/site.css"><script src="/js/tw.js"></script></head><body>hi</body></html>\n' > "$out/index.html"
printf 'body { color: red }\n' > "$out/css/site.css"
printf 'console.log("/data/store.json");\n' > "$out/js/tw.js"
"#;

/// Runs one argv slice with an explicit env and returns
/// `(exit, stdout, stderr)`.
fn run_with_env(argv: &[&str], env: &BTreeMap<String, String>) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(argv, None, Some(env), &mut out, &mut err).expect("argv runs");
    (
        exit,
        String::from_utf8(out).expect("stdout is UTF-8"),
        String::from_utf8(err).expect("stderr is UTF-8"),
    )
}

/// The demo app in a scratch root plus the doc fixtures (the catalog
/// under the target's source dir) and the stub tool dir; the env carries
/// the stub dir first on the PATH.
struct Fixture {
    root: PathBuf,
    env: BTreeMap<String, String>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Assembles the fixture: the demo app, one `.docc` catalog, the three
/// stub tools on a prepended PATH.
fn fixture(label: &str, stub_tools: bool) -> Fixture {
    let root = std::env::temp_dir().join(format!("hbr-cli-hm114-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("scratch dir is creatable");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/hello-macos")
        .canonicalize()
        .expect("the hello-macos demo app exists");
    copy_tree(&source, &root).expect("the demo app copies");
    fs::create_dir_all(root.join("Sources/HelloApp/Docs.docc")).expect("catalog dir is creatable");
    fs::write(
        root.join("Sources/HelloApp/Docs.docc/Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>CFBundleIdentifier</key>\n\t<string>dev.elcoosp.hello</string>\n\t<key>CFBundleName</key>\n\t<string>HelloApp</string>\n</dict>\n</plist>\n",
    )
    .expect("Info.plist is writable");
    fs::write(
        root.join("Sources/HelloApp/Docs.docc/HelloApp.md"),
        "# HelloApp\n\nThe phase-1 demo app.\n",
    )
    .expect("catalog markdown is writable");
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    if stub_tools {
        let bin = root.join("stub-bin");
        fs::create_dir_all(&bin).expect("stub dir is creatable");
        for (name, body) in [
            ("swiftc", SWIFTC_STUB),
            ("clang", CLANG_STUB),
            ("docc", DOCC_STUB),
        ] {
            let path = bin.join(name);
            fs::write(&path, body).expect("stub is writable");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .expect("stub is chmodable");
        }
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned())
        );
        env.insert(String::from("PATH"), path);
    }
    Fixture { root, env }
}

/// Copies one file tree recursively (the demo app's inputs).
fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    for entry in walk_files(source)? {
        let relative = entry.strip_prefix(source).expect("entry under source");
        let target = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            fs::create_dir_all(target.parent().expect("parent"))?;
            fs::copy(&entry, &target)?;
        }
    }
    Ok(())
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            out.push(path.clone());
            out.extend(walk_files(&path)?);
        } else {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// The stub-less PATH (the sandbox ships no `docc`): the probe refuses
/// typed before any plan.
fn sanitized_path_env() -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(String::from("PATH"), String::from("/usr/bin:/bin"));
    env
}

/// HM-114 (probe pin): `doc build` and `doc preview` on a host without
/// `docc` refuse typed — the diagnostic message carries the registry
/// wording (the remediation names the plan surface), the exit is the
/// failure code, and nothing is planned or run.
#[test]
fn probe_refuses_typed_without_docc() {
    let fixture = fixture("probe", false);
    let env = sanitized_path_env();
    let repo = fixture.root.to_str().expect("utf8").to_owned();
    for verb in ["build", "preview"] {
        let argv = vec![
            "hobereau", "--repo", &repo, "doc", verb, "--target", "HelloApp", "--json",
        ];
        let (exit, stdout, stderr) = run_with_env(&argv, &env);
        assert_ne!(exit, 0, "{verb} without docc refuses: {stdout}");
        assert!(
            stderr.contains("the docc toolchain is unavailable"),
            "the typed probe refusal rides the stderr: {stderr}"
        );
    }
    // The registry code, pinned through the library surface (the stderr
    // carries the message; the code rides the diagnostic).
    let error = hbr_cli::doc::doc_build_command(&fixture.root, &env, "HelloApp", false, None, None)
        .expect_err("the probe refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0633",
        "the probe refusal is registered: {}",
        error.diagnostic().message()
    );
}

/// HM-114 (target pin): an unknown `--target` refuses typed before the
/// probe — the `show-settings` discipline (`Orchestration`, naming the
/// target).
#[test]
fn unknown_target_refuses_typed() {
    let fixture = fixture("unknown-target", false);
    let env = sanitized_path_env();
    let repo = fixture.root.to_str().expect("utf8");
    let argv = vec![
        "hobereau", "--repo", repo, "doc", "build", "--target", "Nope", "--json",
    ];
    let (exit, _stdout, stderr) = run_with_env(&argv, &env);
    assert_ne!(exit, 0);
    assert!(
        stderr.contains("is not a target of this project"),
        "the unknown-target refusal names the target: {stderr}"
    );
}

/// HM-114 (e2e pin): the build through the real `RealDriver` seam over
/// the stub tools — the report carries the plan's three actions, the
/// hosting transform rewrites the output tree and the tree digest is
/// stable across runs (the A2 determinism, end to end).
#[test]
fn doc_build_runs_e2e_over_stub_tools() {
    let fixture = fixture("e2e", true);
    let repo = fixture.root.to_str().expect("utf8").to_owned();
    let json_argv = vec![
        "hobereau",
        "--repo",
        repo.as_str(),
        "doc",
        "build",
        "--target",
        "HelloApp",
        "--base-path",
        "/docs",
        "--json",
    ];
    let (exit, stdout, stderr) = run_with_env(&json_argv, &fixture.env);
    assert_eq!(exit, 0, "the e2e build runs: {stderr}");
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("the report is the --json document");
    assert_eq!(report["version"], "docc-build-report-v1");
    assert_eq!(report["target"], "HelloApp");
    assert_eq!(report["catalog"], "Sources/HelloApp/Docs.docc");
    assert_eq!(report["output_dir"], "build/docs/HelloApp");
    let actions = report["actions"].as_array().expect("actions array");
    assert_eq!(actions.len(), 2, "swift extraction + convert");
    assert!(
        actions[0]["id"]
            .as_str()
            .expect("id")
            .starts_with("docc:symbol-graph:swift"),
        "extraction first: {actions:?}"
    );
    assert!(
        actions[1]["id"]
            .as_str()
            .expect("id")
            .starts_with("docc:convert"),
        "convert second: {actions:?}"
    );
    assert_eq!(report["hosting"]["base_path"], "/docs");
    assert!(report["hosting"]["rewritten"].as_u64().expect("count") >= 2);
    // The transformed tree: the stub's root-absolute references are
    // rewritten on disk.
    let index = fs::read_to_string(fixture.root.join("build/docs/HelloApp/output/index.html"))
        .expect("index readable");
    assert!(
        index.contains("href=\"/docs/css/site.css\""),
        "the hosting transform rewrote the tree: {index}"
    );
    let digest = report["tree_digest"].as_str().expect("digest").to_owned();
    // A second build digests identically (determinism end to end).
    let (exit, stdout, stderr) = run_with_env(&json_argv, &fixture.env);
    assert_eq!(exit, 0, "the second build runs: {stderr}");
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("the second report parses");
    assert_eq!(
        report["tree_digest"].as_str().expect("digest"),
        digest,
        "the tree digest is stable across runs"
    );
}

/// HM-114 (symbol-graph-only pin): a target without a `.docc` catalog
/// builds through the synthesized catalog (A3) — the report marks the
/// synthesis, the stub convert consumes it and the tree lands.
#[test]
fn doc_build_synthesizes_catalog_without_docc_catalog() {
    let fixture = fixture("a3", true);
    fs::remove_dir_all(fixture.root.join("Sources/HelloApp/Docs.docc"))
        .expect("the catalog is removed");
    let repo = fixture.root.to_str().expect("utf8");
    let argv = vec![
        "hobereau",
        "--repo",
        repo,
        "doc",
        "build",
        "--target",
        "HelloApp",
        "--symbol-graph-only",
        "--json",
    ];
    let (exit, stdout, stderr) = run_with_env(&argv, &fixture.env);
    assert_eq!(exit, 0, "the symbol-graph-only build runs: {stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("the report parses");
    assert_eq!(report["synthesized"], true);
    assert_eq!(report["catalog"], "build/docs/HelloApp/HelloApp.docc");
    // The synthesized catalog landed on disk for the convert.
    let plist = fs::read_to_string(
        fixture
            .root
            .join("build/docs/HelloApp/HelloApp.docc/Info.plist"),
    )
    .expect("the synthesized Info.plist is readable");
    assert!(
        plist.contains("hobereau.HelloApp"),
        "the synthesized identity rides the plist: {plist}"
    );
}

/// HM-114 (preview pin): `doc preview` over the stub `docc` runs the
/// preview argv through the driver in the foreground and reports the
/// preview invocation (the stub exits immediately).
#[test]
fn doc_preview_runs_over_stub_tools() {
    let fixture = fixture("preview", true);
    let repo = fixture.root.to_str().expect("utf8");
    let argv = vec![
        "hobereau", "--repo", repo, "doc", "preview", "--target", "HelloApp", "--json",
    ];
    let (exit, stdout, stderr) = run_with_env(&argv, &fixture.env);
    assert_eq!(exit, 0, "the preview runs: {stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("the report parses");
    assert_eq!(report["version"], "docc-preview-report-v1");
    let argv = report["argv"].as_array().expect("argv array");
    assert_eq!(argv[0], "docc");
    assert_eq!(argv[1], "preview");
    assert!(
        argv.contains(&serde_json::Value::String(
            "Sources/HelloApp/Docs.docc".to_owned()
        )),
        "the catalog rides the preview argv: {argv:?}"
    );
}

/// Guard: the plain (non-JSON) build prints the human line.
#[test]
fn doc_build_prints_the_human_line() {
    let fixture = fixture("human", true);
    let repo = fixture.root.to_str().expect("utf8");
    let argv = vec![
        "hobereau", "--repo", repo, "doc", "build", "--target", "HelloApp",
    ];
    let (exit, stdout, stderr) = run_with_env(&argv, &fixture.env);
    assert_eq!(exit, 0, "the build runs: {stderr}");
    assert!(
        stdout.contains("documented HelloApp into build/docs/HelloApp"),
        "the human line prints: {stdout}"
    );
}
