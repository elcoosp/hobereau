//! The HM-111 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): the `hobereau xcodebuild`
//! compatibility shim end to end — the `-list` and `-showBuildSettings
//! -json` query surfaces over the real lowering, a full `build` with the
//! recorded `** BUILD SUCCEEDED **` marker and exit code, a `KEY=VALUE`
//! override reaching the settings stack's CLI layer, and the opt-in
//! `--install-shim` writing the wrapper script.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example xcodebuild_compat
//! ```
//!
//! The demo stands up a scratch `HelloApp` project, generates its
//! `.xcodeproj`, and drives the shim through the real pipeline over the
//! scripted fake tools — nothing spawns a real compiler on Linux.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::cli::run_argv_with_output;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

fn main() {
    let scratch = scratch_root();
    place_project(&scratch);
    let developer_dir = stand_up_fake_tools(&scratch);
    let fake = scripted_driver(&developer_dir);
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
    let fake_ref: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    println!("== generate: the .xcodeproj the -project selector names ==");
    run(
        &[
            "hobereau",
            "--repo",
            &app(&scratch).display().to_string(),
            "generate",
        ],
        &fake_ref,
        &env,
    );

    println!("\n== hobereau xcodebuild -project HelloApp.xcodeproj -list ==");
    run(
        &[
            "hobereau",
            "--repo",
            &app(&scratch).display().to_string(),
            "xcodebuild",
            "-project",
            "HelloApp.xcodeproj",
            "-list",
        ],
        &fake_ref,
        &env,
    );

    println!("\n== -showBuildSettings -json PRODUCT_NAME=Shimmed (the override rides) ==");
    run(
        &[
            "hobereau",
            "--repo",
            &app(&scratch).display().to_string(),
            "xcodebuild",
            "-project",
            "HelloApp.xcodeproj",
            "-target",
            "HelloApp",
            "-showBuildSettings",
            "-json",
            "PRODUCT_NAME=Shimmed",
        ],
        &fake_ref,
        &env,
    );

    println!("\n== the build action over the real pipeline (recorded markers) ==");
    let exit = run(
        &[
            "hobereau",
            "--repo",
            &app(&scratch).display().to_string(),
            "xcodebuild",
            "-project",
            "HelloApp.xcodeproj",
            "-configuration",
            "Debug",
            "-quiet",
            "build",
        ],
        &fake_ref,
        &env,
    );
    println!("exit code: {exit} (the recorded xcodebuild codes: 0 success, 65 failed)");

    println!("\n== the opt-in shim installation (the fence: nothing installs silently) ==");
    run(
        &[
            "hobereau",
            "--repo",
            &app(&scratch).display().to_string(),
            "xcodebuild",
            "--install-shim",
            "bin/xcodebuild",
        ],
        &fake_ref,
        &env,
    );
    let shim = app(&scratch).join("bin/xcodebuild");
    println!(
        "the wrapper: {}",
        std::fs::read_to_string(&shim).unwrap_or_else(|_| "(unreadable)".to_owned())
    );
}

/// The scratch root the demo runs in.
fn scratch_root() -> PathBuf {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-xcodebuild-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    scratch
}

/// The app directory inside the scratch root.
fn app(scratch: &Path) -> PathBuf {
    scratch.join("HelloApp")
}

/// The project fixture: one `HelloApp` executable package with a
/// manifest carrying the bundle identifier the bundle stage synthesizes
/// from.
fn place_project(scratch: &Path) {
    let app = app(scratch);
    std::fs::create_dir_all(app.join("Sources/HelloApp")).expect("the sources are creatable");
    std::fs::write(
        app.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    name: \"HelloApp\",\n    targets: [\n        .executableTarget(name: \"HelloApp\")\n    ]\n)\n",
    )
    .expect("the manifest is writable");
    std::fs::write(
        app.join("hobereau.toml"),
        "[project]\nname = \"HelloApp\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.hello\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("the hobereau manifest is writable");
    std::fs::write(
        app.join("Sources/HelloApp/main.swift"),
        "// the demo main\n",
    )
    .expect("the source is writable");
}

/// The fake toolchain layout on real disk (the fingerprint reads the
/// tool binaries) — the same shape the pins use.
fn stand_up_fake_tools(scratch: &Path) -> PathBuf {
    let dir = scratch.join("fake-developer-dir");
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("usr/bin");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("tool written");
    }
    let sdk = dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib");
    std::fs::create_dir_all(&sdk).expect("sdk dir");
    std::fs::write(sdk.join("libSystem.tbd"), b"fake tbd").expect("sdk file");
    std::fs::write(
        dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("sdk settings written");
    dir
}

/// The §5.4 script: one swiftc step per module compile and one ld step
/// for the link (created files relative to the request cwd).
fn scripted_driver(developer_dir: &Path) -> Arc<FakeDriver> {
    let object = macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("fixture fits");
    let ld_display = developer_dir
        .join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
        .display()
        .to_string();
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/main.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld_display.as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]))
}

/// Runs one argv slice against the scripted fake tools with captured
/// streams, printing stdout and stderr, and returning the exit code.
fn run(argv: &[&str], fake: &Arc<dyn ToolDriver>, env: &BTreeMap<String, String>) -> i32 {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(argv, Some(Arc::clone(fake)), Some(env), &mut out, &mut err)
        .expect("the argv runs");
    print_stream("stdout", &out);
    print_stream("stderr", &err);
    exit
}

/// Prints one captured stream with an indent.
fn print_stream(label: &str, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        println!("{label}: {line}");
    }
}
