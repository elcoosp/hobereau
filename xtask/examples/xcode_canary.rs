//! The HM-127 canary demo (runnable on Linux, no Xcode): the fresh
//! captures are scripted fixtures (clearly-fake stamps — the real
//! captures run on the nightly macOS job, `.github/workflows/canary.yml`),
//! the oracle halves are the real engines (`xtask::oracle::diff` over the
//! real model seam, `xtask::argv_oracle::diff` over the real synthesis
//! seam), the SDK inventory and capability probes ride the `FakeDriver`
//! seam, and the report posts with the lane's green exit — report only,
//! human triage.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p xtask --example xcode_canary
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use xtask::argv_oracle::{self, ArgvCapture, ArgvRatchet, CaptureRoots, Invocation};
use xtask::canary::{self, Baseline, CanaryInputs};
use xtask::oracle::{self, Capture, CaptureStamps, Ratchet, Tuple};

fn main() {
    // The scripted driver: the newest-Xcode stand-in answers the SDK
    // inventory probe (with one platform outside the macOS lane — an
    // unprobed capability) and the three registered capability probes.
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-showsdks"],
            ToolResponse::plain(
                0,
                b"macOS SDKs:\n    macOS 26.2                    -sdk macosx\n\
                  iOS SDKs:\n    iOS 26.2                      -sdk iphoneos26.2\n"
                    .to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, b"metal toolchain 26.2\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "--version"],
            ToolResponse::plain(0, b"security 5.9\n".to_vec(), Vec::new()),
        ),
    ]);

    // The fresh settings capture of the pinned sample tuple (the stamps
    // carry the newest Xcode the canary job probed).
    let capture = Capture {
        schema: oracle::CAPTURE_SCHEMA.to_owned(),
        tuple: Tuple {
            id: "hello-macos-app-debug".to_owned(),
            project: "examples/hello-macos".to_owned(),
            target: "HelloApp".to_owned(),
            configuration: "Debug".to_owned(),
            sdk: "macosx".to_owned(),
            destination: None,
        },
        stamps: CaptureStamps {
            xcode_version: "Xcode 26.2".to_owned(),
            xcode_build: "20C75".to_owned(),
            sdk_version: "26.2".to_owned(),
        },
        build_settings: BTreeMap::from([
            ("MACOSX_DEPLOYMENT_TARGET".to_owned(), "13.0".to_owned()),
            ("PRODUCT_NAME".to_owned(), "HelloApp".to_owned()),
            ("SWIFT_VERSION".to_owned(), "5.0".to_owned()),
            (
                "BUILT_PRODUCTS_DIR".to_owned(),
                "/absolute/host/path/derived/Debug".to_owned(),
            ),
            ("OTHER_SWIFT_FLAGS".to_owned(), "-enable-testing".to_owned()),
        ]),
    };

    // The fresh argv capture of the same tuple (the recorded llbuild
    // shell command, verbatim argv).
    let argv_capture = ArgvCapture {
        schema: argv_oracle::CAPTURE_SCHEMA.to_owned(),
        tuple: capture.tuple.clone(),
        stamps: capture.stamps.clone(),
        roots: CaptureRoots {
            repo: String::from("/repo"),
            derived: Some(String::from("/derived")),
            sdk: Some(String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk")),
        },
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/20C75.xcbuilddata/manifest.json",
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
                String::from("/repo/Sources/HelloApp/main.swift"),
            ],
            working_directory: Some(String::from("/repo")),
        }],
    };

    // The shrink-only ratchets (the accepted mismatches the resolution
    // has not caught up with) and the validated baseline: the last
    // posted run's stamps and SDK inventory (Xcode 26.1, macOS only).
    let mut settings_ratchet = Ratchet::default();
    settings_ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let mut argv_ratchet = ArgvRatchet::default();
    argv_ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let baseline = Baseline {
        schema: String::from("hbr-canary-baseline-v1"),
        stamps: CaptureStamps {
            xcode_version: "Xcode 26.1".to_owned(),
            xcode_build: "20B71".to_owned(),
            sdk_version: "26.1".to_owned(),
        },
        sdks: vec![String::from("macosx")],
    };

    // The canary run: both real oracle engines over the real import and
    // synthesis seams, the SDK inventory and capability probes through
    // the driver, the version-gate rows from the hbr-toolchain table.
    let root = xtask_repo_root();
    let report = canary::run(
        &root,
        &driver,
        &root.join("build/canary-example-probe"),
        &CanaryInputs {
            settings_captures: &[capture],
            argv_captures: &[argv_capture],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "canary-example",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect("the canary run posts its report");
    print!("{}", report.render_report_table());

    // The post: report only — a drifted report is still a successful
    // run (the lane never fails the main pipeline); the next run's
    // baseline rides alongside the JSON and human reports.
    let out = std::env::temp_dir().join("hobereau-canary-example");
    let posted = report.post(&out).expect("the report posts");
    println!("posted: {}", posted.display());
    println!(
        "next baseline: {}",
        out.join(canary::BASELINE_JSON).display()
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
