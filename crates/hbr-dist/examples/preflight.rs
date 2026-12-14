//! The HM-84 demo: run the preflight rules over a fixture app — the
//! multi-fail shape the golden report pins — first as a directory, then
//! as the IPA the HM-83 exporter writes (the real `.ipa` input path),
//! and once at a pre-effective `--as-of` where the date-dependent rules
//! stay skipped (A4). No Apple tool runs here; the recorded oracles
//! stay the macOS lane.

use std::path::Path;

use hbr_dist::{PreflightInput, preflight, write_ipa};

/// The fixed `--as-of` instant (all rules effective).
const AS_OF: &str = "2026-01-01";
/// The pre-effective instant (the 2024-04/05 rules skip).
const AS_OF_EARLY: &str = "2024-01-01";

/// A minimal real Mach-O: a thin arm64 image whose load commands
/// declare the platform (2 = iphoneos, 7 = ios-simulator).
fn macho_bytes(platform: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(&0xfeed_facf_u32.to_le_bytes()); // MH_MAGIC_64
    bytes.extend_from_slice(&0x0100_000Cu32.to_le_bytes()); // cputype arm64
    bytes.extend_from_slice(&0u32.to_le_bytes()); // cpusubtype
    bytes.extend_from_slice(&6u32.to_le_bytes()); // MH_DYLIB
    bytes.extend_from_slice(&1u32.to_le_bytes()); // ncmds
    bytes.extend_from_slice(&32u32.to_le_bytes()); // sizeofcmds
    bytes.extend_from_slice(&0u32.to_le_bytes()); // reserved
    bytes.extend_from_slice(&0u32.to_le_bytes()); // 64-bit header pad to 32
    bytes.extend_from_slice(&0x25u32.to_le_bytes()); // LC_BUILD_VERSION
    bytes.extend_from_slice(&32u32.to_le_bytes()); // cmdsize
    bytes.extend_from_slice(&platform.to_le_bytes());
    bytes.extend_from_slice(&0x000c_0000u32.to_le_bytes()); // minos
    bytes.extend_from_slice(&0x000c_0000u32.to_le_bytes()); // sdk
    bytes.extend_from_slice(&0u32.to_le_bytes()); // ntools
    bytes.extend_from_slice(payload);
    bytes
}

/// Builds the fixture app the demo preflights: a simulator slice in a
/// device framework, an undeclared required-reason symbol, a debuggable
/// profile and a stale `MinimumOSVersion`.
fn fixture_app(root: &Path) -> std::path::PathBuf {
    let app = root.join("DemoApp.app");
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).expect("app dirs");
    std::fs::create_dir_all(contents.join("Resources")).expect("app resources");
    std::fs::write(
        contents.join("Info.plist"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.elcoosp.demo</string>
<key>CFBundleExecutable</key><string>DemoApp</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleName</key><string>DemoApp</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>MinimumOSVersion</key><string>11.0</string>
</dict></plist>"#,
    )
    .expect("the Info.plist writes");
    let framework = app.join("Contents/Frameworks/Widget.framework");
    std::fs::create_dir_all(&framework).expect("framework dirs");
    std::fs::write(
        framework.join("Widget"),
        macho_bytes(7, b"simulator slice binary\n"),
    )
    .expect("the simulator binary writes");
    std::fs::write(
        contents.join("MacOS/DemoApp"),
        macho_bytes(2, b"NSUserDefaults standardUserDefaults\n"),
    )
    .expect("the main binary writes");
    std::fs::write(
        contents.join("embedded.mobileprovision"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>Name</key><string>Demo Development</string>
<key>UUID</key><string>uuid-demo</string>
<key>TeamIdentifier</key><array><string>TEAM8Q3K9P</string></array>
<key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date>
<key>Entitlements</key><dict>
<key>get-task-allow</key><true/>
</dict>
</dict></plist>"#,
    )
    .expect("the profile writes");
    app
}

/// Prints one report's findings (the rule, the severity, the evidence).
fn show(label: &str, report: &hbr_dist::PreflightReport) {
    println!("{label}: {} rules evaluated", report.rules_evaluated);
    if !report.rules_skipped.is_empty() {
        println!("  skipped: {}", report.rules_skipped.join(", "));
    }
    for finding in &report.findings {
        println!(
            "  [{}] {} — {}",
            finding.severity.name(),
            finding.rule_id,
            finding.evidence
        );
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-dist-preflight-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root");

    let app = fixture_app(&root);

    // 1. The directory input at the effective as-of: every rule lands.
    let report = preflight(&PreflightInput {
        path: app.clone(),
        as_of: AS_OF.to_owned(),
    })
    .expect("the directory preflight runs");
    show("directory", &report);

    // 2. The IPA input: the same rules over the container the HM-83
    //    exporter writes (the real `.ipa` input path).
    let ipa = root.join("DemoApp.ipa");
    write_ipa(&ipa, &app).expect("the ipa writes");
    let ipa_report = preflight(&PreflightInput {
        path: ipa,
        as_of: AS_OF.to_owned(),
    })
    .expect("the ipa preflight runs");
    show("ipa      ", &ipa_report);

    // 3. The pre-effective as-of: the date-dependent rules skip (A4).
    let early = preflight(&PreflightInput {
        path: app,
        as_of: AS_OF_EARLY.to_owned(),
    })
    .expect("the early-as-of preflight runs");
    show("early    ", &early);

    let _ = std::fs::remove_dir_all(&root);
}
