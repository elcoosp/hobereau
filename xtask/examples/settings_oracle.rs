//! The HM-39 settings-oracle demo (runnable on Linux, no Xcode): the
//! recorded capture is a scripted fixture (clearly-fake stamps — the
//! real capture runs on the nightly macOS job), the resolution side is
//! the real seam — the pinned `SwiftPM` sample imported and lowered into
//! `hbr-model`, its target settings fully expanded through the canonical
//! stack — and the comparison is the real parity engine with the
//! shrink-only ratchet.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p xtask --example settings_oracle
//! ```

use std::collections::BTreeMap;

use xtask::oracle::{self, CAPTURE_SCHEMA, Capture, CaptureStamps, Ratchet, Tuple};

fn main() {
    // The oracle's captured side: a scripted fixture capture of the
    // pinned sample tuple. The stamps are obviously fake (the corpus
    // test's fake-Xcode pattern); a real capture records the real
    // `xcodebuild -version` output and the resolved `SDK_VERSION`.
    let capture = Capture {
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

    // The resolution side: the real import path (parse → lower) and the
    // real model engine over the captured key set.
    let root = xtask_repo_root();
    let resolved = oracle::resolve_tuple_settings(&root, &capture)
        .expect("the pinned sample resolves through the model");
    println!("resolved by the real model seam (sorted):");
    for (key, value) in &resolved {
        println!("  {key} = {value:?}");
    }

    // The parity comparison: one key the fixture aligns (PRODUCT_NAME),
    // the allowlisted host path (never compared) and two accepted
    // mismatches in the shrink-only ratchet (the SwiftPM-generated
    // project sets SWIFT_VERSION and OTHER_SWIFT_FLAGS from the tool
    // chain; ours resolves neither yet — the ratchet records exactly
    // that, and the refresh removes the entries when the resolution
    // catches up).
    let mut ratchet = Ratchet::default();
    ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let report = oracle::diff(&[capture], &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(&root, capture)
    })
    .expect("the demo comparison runs");
    print!("{}", oracle::render_report_table(&report));
    println!("the JSON report:");
    println!(
        "{}",
        serde_json::to_string_pretty(&report.to_json_value()).expect("struct serializes")
    );
}

/// The repository root: the workspace containing this example's crate
/// (`xtask` sits at the workspace root).
fn xtask_repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
}
