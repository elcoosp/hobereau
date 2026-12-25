//! The HM-40 argv-oracle demo (runnable on Linux, no Xcode): the
//! recorded capture is a scripted fixture shaped exactly like a real
//! llbuild build manifest (clearly-fake stamps — the real capture runs
//! on the nightly macOS job per ADR-0018), the planned side is the real
//! seam — the pinned `SwiftPM` sample lowered through the real importers,
//! its settings expanded through the canonical stack, its argv
//! synthesized through the real `hbr-compile` factory — and the
//! comparison is the real conformance engine with the shrink-only
//! ratchet.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p xtask --example argv_oracle
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use xtask::argv_oracle::{
    self, ArgvCapture, ArgvRatchet, CAPTURE_SCHEMA, CaptureRoots, Invocation,
};
use xtask::oracle::{CaptureStamps, Tuple};

fn main() {
    // The oracle's captured side: a scripted fixture invocation of the
    // pinned sample tuple, verbatim argv shaped like the llbuild shell
    // command the build manifest records. The stamps are obviously fake
    // (the corpus test's fake-Xcode pattern); a real capture records the
    // real `xcodebuild -version` output and the resolved `SDK_VERSION`.
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: Tuple {
            id: "hello-macos-app-debug".to_owned(),
            project: "examples/hello-macos".to_owned(),
            target: "HelloApp".to_owned(),
            configuration: "Debug".to_owned(),
            sdk: "macosx".to_owned(),
            destination: None,
        },
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0 (scripted fixture)".to_owned(),
            xcode_build: "99F1000 (scripted fixture)".to_owned(),
            sdk_version: "99.0 (scripted fixture)".to_owned(),
        },
        roots: CaptureRoots {
            repo: String::from("/repo"),
            derived: Some(String::from("/derived")),
            sdk: Some(String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk")),
        },
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: vec![
                String::from(
                    "/Applications/Xcode.app/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc",
                ),
                String::from("-enable-batch-mode"),
                String::from("-emit-dependencies"),
                String::from("-enable-testing"),
                String::from("-module-name"),
                String::from("HelloApp"),
                String::from("-swift-version"),
                String::from("5"),
                String::from("-target"),
                String::from("arm64-apple-macos13.0.0"),
                String::from("-sdk"),
                String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
                String::from("/repo/examples/hello-macos/Sources/HelloApp/main.swift"),
            ],
            working_directory: Some(String::from("/repo")),
        }],
    };

    // The planned side: the real import path (parse → lower → discover)
    // and the real argv synthesis over the pinned sample. The module
    // cache fingerprint rides the allowlisted flag — its value never
    // enters a comparison.
    let root = xtask_repo_root();
    let planned = argv_oracle::planned_invocations(&root, &capture, "oracle-fixture")
        .expect("the pinned sample plans through the real seams");
    println!("planned by the real seams (normalized flags, sorted):");
    for planned in &planned {
        println!("  tu {} (tool {})", planned.tu, planned.tool);
        for (flag, values) in &planned.flags {
            println!("    {flag} {values:?}");
        }
        println!("    inputs {:?}", planned.inputs);
    }

    // The conformance comparison: `-enable-testing` (a real
    // ENABLE_TESTABILITY flag ours does not plan) sits in the
    // shrink-only ratchet — the accepted unexplained oracle-only flag —
    // and the rest matches after normalization (the deployment triple's
    // trailing zeros, the recorded-path anchors, the flag families).
    let mut ratchet = ArgvRatchet::default();
    ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let report = argv_oracle::diff(&[capture], &ratchet, &mut |capture| {
        argv_oracle::planned_invocations(&root, capture, "oracle-fixture")
    })
    .expect("the demo comparison runs");
    print!("{}", argv_oracle::render_report_table(&report));
    println!("the JSON report:");
    println!(
        "{}",
        serde_json::to_string_pretty(&report.to_json_value()).expect("struct serializes")
    );
}

/// The repository root: the example lives at `xtask/examples/`, so the
/// workspace root is one level up from the crate manifest's parent.
fn xtask_repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("the example lives inside the workspace")
}
