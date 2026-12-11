//! The HM-55 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): the v0.2 real-project commands over
//! the A.11 surface — `hobereau list`, `hobereau show-settings`, the v0.2
//! build consuming the selection (`--workspace`, `--target`,
//! `--configuration`), `--print-commands` and `--result-json`.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example cli_v02
//! ```
//!
//! The demo builds a scratch multi-project workspace (an `App` executable
//! package consuming the `MathLib` product of its local path dependency),
//! stands up a fake developer dir and the scripted fake tools, then runs
//! the actual argv surface. The journal proves the dependency order: the
//! `MathLib` module settles before the `App` module starts.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

fn main() {
    let scratch = scratch_root();
    place_workspace(&scratch);
    let (developer_dir, ld_path) = stand_up_fake_tools(&scratch);
    demo_runs(&scratch, &developer_dir, &ld_path);
}

/// The scratch root the demo runs in.
fn scratch_root() -> PathBuf {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-cli-v02-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    scratch
}

/// The workspace fixture: `ws/App` (executable `App` on the `MathLib`
/// product of its local path dependency) and `ws/MathLib` (library
/// `MathLib`), plus the app manifest the bundle stage synthesizes from.
fn place_workspace(scratch: &std::path::Path) {
    let app = scratch.join("ws/App");
    let mathlib = scratch.join("ws/MathLib");
    std::fs::create_dir_all(app.join("Sources/App")).expect("the app sources are creatable");
    std::fs::create_dir_all(mathlib.join("Sources/MathLib"))
        .expect("the lib sources are creatable");
    std::fs::write(
        app.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    name: \"App\",\n    dependencies: [\n        .package(name: \"MathLib\", path: \"../MathLib\")\n    ],\n    targets: [\n        .executableTarget(\n            name: \"App\",\n            dependencies: [\n                .product(name: \"MathLib\", package: \"MathLib\")\n            ]\n        )\n    ]\n)\n",
    )
    .expect("the app manifest is writable");
    std::fs::write(
        mathlib.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    name: \"MathLib\",\n    targets: [\n        .target(name: \"MathLib\")\n    ]\n)\n",
    )
    .expect("the lib manifest is writable");
    std::fs::write(app.join("Sources/App/App.swift"), "// app\n")
        .expect("the app source is writable");
    std::fs::write(mathlib.join("Sources/MathLib/MathLib.swift"), "// lib\n")
        .expect("the lib source is writable");
    std::fs::write(
        app.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.workspace\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("the app manifest is writable");
}

/// The fake toolchain layout on real disk (the probe and fingerprint read
/// the tool binaries); the fake tools answer every compile/link invocation
/// — zero real tools on Linux. Returns the developer dir and the fake ld
/// path (the link argv's argv[0]).
fn stand_up_fake_tools(scratch: &std::path::Path) -> (PathBuf, String) {
    let developer_dir = scratch.join("fake-developer-dir");
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("the fake usr/bin is creatable");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("the fake tool is writable");
    }
    let sdk = developer_dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/lib")).expect("the fake SDK dir is creatable");
    std::fs::write(
        sdk.join("SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("the fake SDK settings are writable");
    let ld_path = usr_bin.join("ld").display().to_string();
    (developer_dir, ld_path)
}

/// The §5.4 script for the workspace build: one fake compile per module
/// (`swiftc -module-name <module> …`) and one fake link for the
/// executable; created files are RELATIVE to the request cwd (= the build
/// root). The workspace build runs the merged layout
/// (`build/<project>/<module>/…`).
fn workspace_driver(ld_path: &str) -> Arc<dyn ToolDriver> {
    let object = |name: &str| macho_object(name.as_bytes()).expect("the fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "MathLib"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/MathLib/MathLib/Sources/MathLib/MathLib.o",
            object("MathLib compile product"),
        )
        .creates(
            "build/MathLib/MathLib.swiftmodule",
            b"MathLib interface".to_vec(),
        ),
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/App/App/Sources/App/App.o",
            object("App compile product"),
        )
        .creates("build/App/App.swiftmodule", b"App interface".to_vec()),
        ScriptStep::new(
            &[ld_path, "-o", "build/bin/App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/App", object("App linked binary")),
    ]))
}

/// The §5.4 script for the single-project build, re-run at `ws/App` with
/// ITS own layout (`build/<module>/…`).
fn single_driver(ld_path: &str) -> Arc<dyn ToolDriver> {
    let object = |name: &str| macho_object(name.as_bytes()).expect("the fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/App/Sources/App/App.o", object("App compile product"))
        .creates("build/App/App.swiftmodule", b"App interface".to_vec()),
        ScriptStep::new(
            &[ld_path, "-o", "build/bin/App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/App", object("App linked binary")),
    ]))
}

/// The argv runs over the real A.11 surface: the query surface (A2/A1),
/// the workspace build (A3), and the selection-driven single-project build
/// with `--print-commands` and `--result-json`.
fn demo_runs(scratch: &std::path::Path, developer_dir: &std::path::Path, ld_path: &str) {
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            scratch.join("cache").display().to_string(),
        ),
    ]);
    let repo = scratch.display().to_string();
    let result_path = scratch.join("result.json").display().to_string();
    let runs: Vec<(Vec<&str>, Arc<dyn ToolDriver>)> = vec![
        (
            vec![
                "hobereau",
                "--json",
                "--repo",
                repo.as_str(),
                "list",
                "--workspace",
                "ws",
            ],
            workspace_driver(ld_path),
        ),
        (
            vec![
                "hobereau",
                "--json",
                "--repo",
                repo.as_str(),
                "show-settings",
                "--workspace",
                "ws",
                "--target",
                "App",
                "--configuration",
                "Debug",
            ],
            workspace_driver(ld_path),
        ),
        (
            vec![
                "hobereau",
                "--json",
                "--repo",
                repo.as_str(),
                "build",
                "--workspace",
                "ws",
            ],
            workspace_driver(ld_path),
        ),
        (
            vec![
                "hobereau",
                "--json",
                "--repo",
                repo.as_str(),
                "build",
                "--project",
                "ws/App",
                "--target",
                "App",
                "--configuration",
                "Release",
                "--print-commands",
                "--result-json",
                result_path.as_str(),
            ],
            single_driver(ld_path),
        ),
    ];
    for (argv, driver) in &runs {
        eprintln!("--- {} ---", argv[3..].join(" "));
        let code =
            hbr_cli::run_argv(argv, Some(Arc::clone(driver)), Some(&env)).unwrap_or_else(|error| {
                eprintln!("{}", error.diagnostic().message());
                error.exit_code()
            });
        if code != 0 {
            eprintln!("--- the demo command failed (exit {code}) ---");
            std::process::exit(code);
        }
    }
    eprintln!(
        "--- the v0.2 surface ran: the workspace build ordered MathLib before App, the result object landed at {result_path} ---"
    );
}
