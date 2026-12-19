//! HM-17 demo: the SDK model + doctor over a fake developer-dir layout
//! built with the HM-08/HM-17 fixture builders — zero real Apple tools,
//! zero real Xcode, zero real peregrine. The doctor runs the HM-17
//! nine-check list (A1: per-check ok|warn|fail with HBR codes and
//! remediation) over a data-driven [`DoctorContext`], renders the
//! schema-versioned JSON (A3) and prints the SDK model the doctor parsed.
//!
//! Run: `cargo run -p hbr-toolchain --example doctor_fake`

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, fake_sdk, fake_toolchain};
use hbr_toolchain::doctor::{DoctorContext, DoctorReport, MIN_FREE_BYTES};
use hbr_toolchain::sdk::{SdkFingerprintDepth, discover_sdks, sdk_fingerprint};

fn main() {
    // A deterministic fake developer dir: tool binaries, a full-Xcode
    // marker (`usr/bin/xcodebuild`), one macOS SDK with parseable
    // SDKSettings.json and one iOS SDK to show the multi-platform
    // discovery.
    let developer_dir = PathBuf::from("/tmp/hbr-toolchain-doctor_fake");
    let _ = std::fs::remove_dir_all(&developer_dir);
    let fake = fake_toolchain(&developer_dir, b"deterministic fake tool payload")
        .expect("fake layout builds");
    std::fs::create_dir_all(developer_dir.join("usr/bin")).expect("developer usr/bin");
    std::fs::write(
        developer_dir.join("usr/bin/xcodebuild"),
        b"xcodebuild marker",
    )
    .expect("marker written");
    let _macosx_sdk = fake_sdk(
        &fake.developer_dir,
        "MacOSX.platform",
        "MacOSX15.0.sdk",
        concat!(
            "{\"CanonicalName\":\"macosx15.0\",\"Version\":\"15.0\",",
            "\"ProductBuildVersion\":\"24A335\",",
            "\"SupportedTargets\":{\"macosx\":{\"TargetArchitecture\":\"arm64\",",
            "\"TargetPlatform\":\"macosx\"}},",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"},",
            "\"DefaultProperties\":{\"PLATFORM_NAME\":\"macosx\",",
            "\"AD_HOC_CODE_SIGNING_ALLOWED\":\"YES\"}}"
        ),
    )
    .expect("macosx sdk written");
    let _iphone_sdk = fake_sdk(
        &fake.developer_dir,
        "iPhoneOS.platform",
        "iPhoneOS18.0.sdk",
        "{\"CanonicalName\":\"iphoneos18.0\",\"Version\":\"18.0\"}",
    )
    .expect("iphone sdk written");

    // DEVELOPER_DIR is set, so the probe reads it directly; the license and
    // peregrine probes are scripted — nothing spawns a real process.
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-checkFirstLaunchStatus"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ]);

    let tmp = PathBuf::from("/tmp/hbr-toolchain-doctor_fake-tmp");
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.free_bytes = Some(MIN_FREE_BYTES * 8);
    let report = DoctorReport::run(&context);

    println!("{}", report.render_human());

    println!("\nSDK model (discovery over Platforms/*.platform/Developer/SDKs):");
    for sdk in discover_sdks(&developer_dir) {
        match sdk.settings() {
            Ok(settings) => {
                let fingerprint = sdk_fingerprint(&sdk, SdkFingerprintDepth::Settings)
                    .expect("settings fingerprint");
                println!(
                    "  [{}] {} @ {}",
                    sdk.platform,
                    settings.describe(),
                    sdk.root.display()
                );
                println!("    fingerprint (settings): {fingerprint}");
                println!(
                    "    deployment targets: {:?}",
                    settings
                        .default_deployment_target
                        .iter()
                        .map(|(platform, version)| format!("{platform}={version}"))
                        .collect::<Vec<_>>()
                );
            }
            Err(error) => println!(
                "  [{}] unparsable: {}",
                sdk.platform,
                error.diagnostic().message()
            ),
        }
    }

    println!(
        "\nJSON render (schema-versioned, HM-17 A3):\n{}",
        report.render_json()
    );
    println!(
        "\ninvocations through ToolDriver: {} (0 real tools)",
        driver.invocations().len()
    );
}
