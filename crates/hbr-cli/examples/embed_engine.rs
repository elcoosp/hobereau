//! The HM-125 A4 embedding example: builds the fixture app through the
//! library API with ZERO CLI use — no argv, no `run_argv`, no binary.
//! An embedder constructs the [`Pipeline`] directly and calls
//! [`pipeline::build`]; the same seams the CLI drives answer the
//! library caller. On Linux the §5.4 fakes answer the tool seam (the
//! same script the T2 pins drive), so the demo runs anywhere the test
//! suite runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::pipeline::{self, Pipeline};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

/// The §5.4 fake developer dir (the same layout the T2 fixtures build).
fn fake_developer_dir(root: &Path) -> PathBuf {
    let dir = root.join("developer-dir");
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

fn main() {
    let work = std::env::temp_dir().join("hobereau-embed-engine");
    let _ = std::fs::remove_dir_all(&work);
    // The fixture app: a real Package.swift workspace copied into the
    // scratch root (the build writes into it).
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
    let root = work.join("app");
    copy_tree(
        &source
            .canonicalize()
            .expect("the hello-macos fixture exists"),
        &root,
    );
    let developer_dir = fake_developer_dir(&work);

    // The §5.4 script: one swiftc step per module compile, one ld step.
    let object = macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("fixture fits");
    let ld = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]));

    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            work.join("cache").display().to_string(),
        ),
        ("HOME".to_owned(), work.display().to_string()),
    ]);
    // The embedding API: the Pipeline IS the engine entry point.
    let pipeline = Pipeline {
        root: root.clone(),
        driver,
        env,
        jobs: 2,
        cache_dir: work.join("cache"),
        backend: hbr_link::BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    };
    let summary = pipeline::build(&pipeline).expect("the library build answers");
    println!(
        "embed_engine: the library API built the fixture app — {} target(s), {} cache key(s)",
        summary["targets"].as_array().map_or(0, Vec::len),
        summary["targets"].as_array().map_or(0, |t| {
            t.iter().filter_map(|e| e["binary_digest"].as_str()).count()
        }),
    );
    println!("embed_engine: zero CLI use — no argv was parsed, no binary spawned");
}

/// Recursive copy (the fixture installer's shape).
fn copy_tree(source: &Path, destination: &Path) {
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
        {
            let target = destination.join(entry.path().strip_prefix(source).expect("under source"));
            if entry.path().is_dir() {
                std::fs::create_dir_all(&target).expect("dir");
                stack.push(entry.path());
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).expect("parent dir");
                }
                std::fs::copy(entry.path(), &target).expect("file copy");
            }
        }
    }
}
