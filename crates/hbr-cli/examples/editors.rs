//! The HM-107 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): the editor-integration seams over
//! the real CLI code paths — `test --list --json`
//! (`hobereau-test-list-v1`), the run document the Test Explorer maps
//! onto results (`hobereau-test-run-v1`, the event stream included) and
//! the `hobereau-list-v1` document the pickers read.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example editors
//! ```
//!
//! The demo builds a scratch package with a real `.testTarget`, stands up
//! a fake developer dir and scripts the `swift test` runner (the real
//! runner's stream bytes — the recorded fixture HM-92 pins — land at the
//! documented `--event-stream-output-path` the run mode passes), then
//! prints the three documents. On a host with a real toolchain the same
//! code path spawns the real `swift test`; the parser, the events-model
//! fold and the journal are the real seams either way.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::pipeline::Pipeline;
use hbr_cli::query::Selection;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

/// The recorded swift-testing stream the real runner writes (the same
/// bytes HM-92's parser pins; the demo scripts the runner to produce it).
const RECORDED: &str = include_str!("../../../fixtures/test/swift-testing-stream.jsonl");

fn main() {
    let scratch = scratch_root();
    place_project(&scratch);
    let (developer_dir, ld_path) = stand_up_fake_tools(&scratch);
    let pipeline = pipeline_for(&scratch, &developer_dir, &ld_path);
    let selection = Selection::default();

    println!("== hobereau-list-v1 (the pickers' input) ==");
    println!(
        "{}",
        serde_json::to_string_pretty(
            &hbr_cli::query::list(&pipeline, &selection).expect("list reads")
        )
        .expect("the list document renders")
    );

    println!();
    println!("== hobereau-test-list-v1 (discovery recorded) ==");
    println!(
        "{}",
        serde_json::to_string_pretty(
            &hbr_cli::test_cmd::test_list(&pipeline, &selection).expect("list reads")
        )
        .expect("the test-list document renders")
    );

    println!();
    println!("== hobereau-test-run-v1 (the event stream the results render from) ==");
    println!(
        "{}",
        serde_json::to_string_pretty(
            &hbr_cli::test_cmd::test_run(&pipeline, &selection).expect("run reads")
        )
        .expect("the run document renders")
    );
}

/// The scratch root the demo runs in.
fn scratch_root() -> PathBuf {
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-editors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    scratch
}

/// The project fixture: the demo package with a real `.testTarget`.
fn place_project(root: &Path) {
    std::fs::create_dir_all(root.join("Sources/HelloApp")).expect("the sources are creatable");
    std::fs::create_dir_all(root.join("Tests/HelloAppTests")).expect("the tests are creatable");
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    name: \"HelloApp\",\n    platforms: [.macOS(.v13)],\n    targets: [\n        .executableTarget(\n            name: \"HelloApp\",\n            path: \"Sources/HelloApp\"\n        ),\n        .testTarget(\n            name: \"HelloAppTests\",\n            dependencies: [\"HelloApp\"],\n            path: \"Tests/HelloAppTests\"\n        )\n    ]\n)\n",
    )
    .expect("the manifest is writable");
    std::fs::write(root.join("Sources/HelloApp/Hello.swift"), "// the app\n")
        .expect("the app source is writable");
    std::fs::write(
        root.join("Tests/HelloAppTests/HelloAppTests.swift"),
        "import Testing\n@testable import HelloApp\n\n@Test func total() {}\n",
    )
    .expect("the test source is writable");
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"HelloApp\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.editors\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("the manifest is writable");
    // A recorded stream a previous real run left behind (the discovery
    // reads it; the run below re-records it through the scripted spawn).
    let streams = root.join(".hobereau/test-streams");
    std::fs::create_dir_all(&streams).expect("the streams dir is creatable");
    std::fs::write(streams.join("HelloAppTests.jsonl"), RECORDED).expect("the stream is writable");
}

/// The fake toolchain layout on real disk; returns the developer dir and
/// the fake ld path (the link argv's argv[0]).
fn stand_up_fake_tools(scratch: &Path) -> (PathBuf, String) {
    let developer_dir = scratch.join("fake-developer-dir");
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("the fake usr/bin is creatable");
    for (tool, body) in [
        ("swiftc", "fake swiftc"),
        ("clang", "fake clang"),
        ("ld", "fake ld"),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("the tool is writable");
    }
    let ld = usr_bin.join("ld").display().to_string();
    (developer_dir, ld)
}

/// The pipeline over the scratch root: the fake tools, the shared fake
/// developer dir, the per-root cache and the scripted `swift test` spawn.
fn pipeline_for(root: &Path, developer_dir: &Path, ld: &str) -> Pipeline {
    let stream_step = ScriptStep::new(
        &["swift", "test", "--enable-swift-testing"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )
    .creates(
        ".hobereau/test-streams/HelloAppTests.jsonl",
        RECORDED.as_bytes().to_vec(),
    );
    let object = macho_object(b"HelloApp compile product").expect("the fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("the fixture fits");
    let steps = vec![
        stream_step,
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(&[ld, "-o"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/bin/HelloApp", binary),
    ];
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ]);
    Pipeline {
        root: root.to_path_buf(),
        driver: Arc::new(FakeDriver::new(steps)) as Arc<dyn ToolDriver>,
        env,
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: hbr_link::BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    }
}
