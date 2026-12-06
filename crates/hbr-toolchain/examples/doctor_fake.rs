//! HM-06 demo: doctor over a fake developer-dir layout built with the
//! HM-05 fixture builders — zero real Apple tools, zero real Xcode
//! (docs/ARCHITECTURE.md §12, HM-06 A3).
//!
//! Run: `cargo run -p hbr-toolchain --example doctor_fake`

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_fixtures::{FakeDriver, PlistValue, macho_object};
use hbr_toolchain::ToolEnv;
use hbr_toolchain::doctor::DoctorReport;

fn main() {
    // A deterministic fake developer dir: tool binaries are tiny Mach-O
    // fixture objects, the SDK carries a canonical Info-style plist.
    let developer_dir = PathBuf::from("/tmp/hbr-toolchain-doctor_fake");
    let bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    let tool_bytes =
        macho_object(b"; deterministic fake tool payload\n").expect("fixture tool bytes build");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), &tool_bytes).expect("fake tool written");
    }
    let sdk = developer_dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(&sdk).expect("sdk is creatable");
    let settings = PlistValue::dict([
        (
            "CFBundleIdentifier",
            PlistValue::String("com.apple.platform.macosx".into()),
        ),
        ("MinimumOSVersion", PlistValue::String("13.0".into())),
        ("Version", PlistValue::String("14.0".into())),
    ]);
    std::fs::write(
        sdk.join("SDKSettings.plist"),
        settings.to_xml().expect("plist renders"),
    )
    .expect("sdk settings written");

    // DEVELOPER_DIR is set, so the probe reads it directly: the doctor
    // never spawns xcode-select, let alone xcrun (HM-06 A1).
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    let driver = FakeDriver::new(Vec::new());

    let tmp = PathBuf::from("/tmp/hbr-toolchain-doctor_fake-tmp");
    let report = DoctorReport::run(&env, &driver, &tmp);

    println!("{}", report.render_human());
    println!(
        "tool child env whitelist (§6): {:?}",
        ToolEnv::from_env(&env, &tmp).scrub()
    );
    println!(
        "\ninvocations through ToolDriver: {} (0 real tools)",
        driver.invocations().len()
    );
    println!("\nJSON render:\n{}", report.render_json());
}
