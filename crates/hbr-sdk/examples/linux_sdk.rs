//! The HM-101 runnable demo (`examples/linux_sdk.rs`): the full Linux
//! lane end to end with fakes, on a Linux host — import a fixture SDK
//! archive (the real xar/pbzx/cpio grammar), probe the lane tools (a
//! scripted fake here; the same code path runs the real tools when they
//! are on the PATH), gate the (Swift, SDK) pair against ADR-0031's
//! matrix, plan the deterministic `swiftc` invocation and execute it
//! through the tool seam. Run with:
//!
//! ```text
//! cargo run -p hbr-sdk --example linux_sdk
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::xip::{iphoneos_sdk_tree, write_sdk_xip};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_sdk::compile::plan;
use hbr_sdk::{
    AppleTarget, CrossCompileRequest, import_archive, run_cross_compile, sdk_version,
    write_hello_source,
};
use hbr_toolchain::ToolHit;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. The fixture SDK archive — a tiny iPhoneOS.sdk stand-in the test
    //    builders encode with the real container formats (xz chunks, zlib
    //    TOC). The importer runs the REAL grammar over it.
    let cache = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    let fixture = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&fixture, cache.path())?;
    println!(
        "import:   {} -> {}",
        report.archive_digest, report.destination
    );
    println!(
        "          {} files, {} symlinks, {} payload bytes",
        report.files, report.symlinks, report.payload_bytes
    );
    // The SDK ROOT is the tree's top-level entry under the fingerprinted
    // destination.
    let sdk_root = cache
        .path()
        .join(&report.destination)
        .join(report.top_level[0].clone());

    // 2. The lane probe — the fake PATH carries the four lane tools and
    //    the scripted driver answers their --version calls. Swap the
    //    FakeDriver for RealDriver and this is the real host probe.
    let bin = tempfile::tempdir()?;
    for tool in ["swift", "clang", "ld64.lld", "pgr"] {
        std::fs::write(bin.path().join(tool), b"#!/bin/sh\n")?;
    }
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), bin.path().display().to_string());
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(
                0,
                b"Swift version 6.2.1 (swift-6.2.1-RELEASE)\n".to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["ld64.lld", "--version"],
            ToolResponse::plain(0, b"ld64.lld: LLD 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ]));
    let probe = hbr_toolchain::probe_linux(&env, driver.as_ref(), cache.path())?;
    let fingerprint = hbr_toolchain::linux_fingerprint(&probe);
    println!("probe:    fingerprint {fingerprint}");
    for hit in &probe.tools {
        println!("          {} = {}", hit.tool, hit.version);
    }

    // 3. The compatibility gate — ADR-0031's matrix over the probe's
    //    swift line and the SDK's SDKSettings.plist version.
    let sdk = sdk_version(&sdk_root).ok_or("the SDK carries no Version")?;
    let swift_line = probe
        .hit("swift")
        .map(|hit: &ToolHit| hit.version.clone())
        .ok_or("no swift on the lane")?;
    let verdict = hbr_toolchain::swift_sdk_compatibility(&swift_line, &sdk);
    println!(
        "matrix:   {} (decided: {})",
        verdict.reason, verdict.decided
    );
    if !verdict.supported {
        return Err("the pair is not a go row — refusing, never guessing".into());
    }

    // 4. The plan and the run — one deterministic swiftc invocation over
    //    the imported SDK, executed through the seam; the fake creates a
    //    real Mach-O as the artifact.
    let work = tempfile::tempdir()?;
    let hello = write_hello_source(work.path())?;
    let output = work.path().join("hello-ios");
    let request = CrossCompileRequest {
        source: &hello,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, &swift_line, &sdk)?;
    println!("plan:     {}", compile_plan.argv.join(" "));
    let artifact = macho_object(b"hello world for an apple target")?;
    let output_relative: PathBuf = output
        .strip_prefix(work.path())
        .expect("the output sits under the work dir")
        .to_path_buf();
    let compile_driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(output_relative, artifact),
    ]);
    let compile_report = run_cross_compile(&compile_plan, &compile_driver, work.path(), &output)?;
    println!(
        "run:      {} bytes, digest {}",
        compile_report.output_bytes, compile_report.output_digest
    );
    println!("lane:     import -> probe -> matrix -> plan -> run all green (fakes on Linux)");
    Ok(())
}
