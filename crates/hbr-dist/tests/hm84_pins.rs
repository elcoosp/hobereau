//! The HM-84 pin suite (`hbr-dist` preflight validation). Every pin
//! rides real files: the fixture apps are real directory trees with
//! real Info.plist / PNG / Mach-O / privacy-manifest bytes, the `.ipa`
//! input is the IPA the HM-83 [`write_ipa`] produced, and the rules
//! data file carries the effective-from dates the `--as-of` evaluation
//! honors. No Apple tool runs here; the recorded oracles stay the
//! macOS lane.

use std::path::Path;

use hbr_dist::{PreflightInput, preflight, write_ipa};

mod common;

/// The fixed `--as-of` instant of the pins: the rules are all effective.
const PIN_AS_OF: &str = "2026-01-01";
/// The pre-effective `--as-of` instant the A4 pin rides.
const PIN_AS_OF_EARLY: &str = "2024-01-01";

/// The PNG fixture bytes: signature + IHDR with the given color type
/// (6 = RGBA, 2 = RGB), the CRC the PNG spec requires (the same IEEE
/// polynomial the IPA container uses).
fn png_bytes(color_type: u8) -> Vec<u8> {
    let mut chunk: Vec<u8> = b"IHDR".to_vec();
    chunk.extend_from_slice(&1u32.to_be_bytes()); // width
    chunk.extend_from_slice(&1u32.to_be_bytes()); // height
    chunk.push(8); // bit depth
    chunk.push(color_type);
    chunk.push(0); // compression
    chunk.push(0); // filter
    chunk.push(0); // interlace
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(&chunk);
    png.extend_from_slice(&hbr_dist::ipa_crc32(&chunk).to_be_bytes());
    png
}

/// A minimal real Mach-O: a thin (or fat-carrying) image whose load
/// commands declare `platform`. `payload` trails the header (the
/// marker strings the required-reason and usage-description scans
/// look for).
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
    bytes.extend_from_slice(&0x000c_0000u32.to_le_bytes()); // minos 12.0.0
    bytes.extend_from_slice(&0x000c_0000u32.to_le_bytes()); // sdk
    bytes.extend_from_slice(&0u32.to_le_bytes()); // ntools
    bytes.extend_from_slice(payload);
    bytes
}

/// The unsigned plist body of the fixture's embedded profile (the
/// get-task-allow and aps-environment rules read it through the real
/// `hbr-sign` profile parser).
fn embedded_profile(get_task_allow: bool, aps_environment: bool) -> Vec<u8> {
    let aps = if aps_environment {
        "<key>aps-environment</key><string>production</string>\n"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Name</key><string>MyApp Preflight</string>\n\
         <key>UUID</key><string>uuid-preflight</string>\n\
         <key>TeamIdentifier</key><array><string>TEAM8Q3K9P</string></array>\n\
         <key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date>\n\
         <key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><{get_task_allow}/>\n\
         {aps}\
         </dict>\n\
         </dict></plist>\n",
        get_task_allow = if get_task_allow { "true" } else { "false" },
    )
    .into_bytes()
}

/// Builds the good fixture app: complete Info.plist, an alpha-free
/// icon, a device-only framework, a clean binary, a full privacy
/// manifest and a release profile.
fn fixture_app_good(root: &Path) -> std::path::PathBuf {
    let app = root.join("GoodApp.app");
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).expect("app dirs");
    std::fs::create_dir_all(contents.join("Resources")).expect("app resources");
    std::fs::write(
        contents.join("Info.plist"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.elcoosp.goodapp</string>
<key>CFBundleExecutable</key><string>GoodApp</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleName</key><string>GoodApp</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>MinimumOSVersion</key><string>12.0</string>
<key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array>
</dict></plist>"#,
    )
    .expect("good Info.plist");
    std::fs::write(contents.join("Resources/AppIcon60x60.png"), png_bytes(2))
        .expect("the icon writes");
    let framework = app.join("Contents/Frameworks/Widget.framework");
    std::fs::create_dir_all(framework.join("Versions/A")).expect("framework dirs");
    std::fs::write(
        framework.join("Widget"),
        macho_bytes(2, b"clean device binary\n"),
    )
    .expect("the framework binary writes");
    std::fs::write(
        contents.join("MacOS/GoodApp"),
        macho_bytes(2, b"clean main\n"),
    )
    .expect("the main binary writes");
    std::fs::write(
        contents.join("Resources/PrivacyInfo.xcprivacy"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>NSPrivacyAccessedAPITypes</key><array>
<dict>
<key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryUserDefaults</string>
<key>NSPrivacyAccessedAPITypeReasons</key><array><string>CA92.1</string></array>
</dict>
</array>
</dict></plist>"#,
    )
    .expect("the privacy manifest writes");
    std::fs::write(
        contents.join("embedded.mobileprovision"),
        embedded_profile(false, true),
    )
    .expect("the profile writes");
    app
}

/// Builds the multi-fail fixture app the A1 golden rides: missing
/// required keys, a stale `MinimumOSVersion`, an alpha-channel icon, a
/// simulator slice in a device framework, undeclared required-reason
/// API use, a debuggable profile and a push background mode without the
/// aps-environment grant.
fn fixture_app_broken(root: &Path) -> std::path::PathBuf {
    let app = root.join("BrokenApp.app");
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).expect("app dirs");
    std::fs::create_dir_all(contents.join("Resources")).expect("app resources");
    std::fs::write(
        contents.join("Info.plist"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.elcoosp.brokenapp</string>
<key>CFBundleExecutable</key><string>BrokenApp</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleName</key><string>BrokenApp</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>MinimumOSVersion</key><string>11.0</string>
<key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array>
<key>UIBackgroundModes</key><array><string>remote-notification</string></array>
</dict></plist>"#,
    )
    .expect("broken Info.plist");
    std::fs::write(contents.join("Resources/AppIcon60x60.png"), png_bytes(6))
        .expect("the alpha icon writes");
    let framework = app.join("Contents/Frameworks/Widget.framework");
    std::fs::create_dir_all(&framework).expect("framework dirs");
    std::fs::write(
        framework.join("Widget"),
        macho_bytes(7, b"simulator slice binary\n"),
    )
    .expect("the simulator binary writes");
    std::fs::write(
        contents.join("MacOS/BrokenApp"),
        macho_bytes(
            2,
            b"NSUserDefaults standardUserDefaults\nstat$INODE64 call\n",
        ),
    )
    .expect("the main binary writes");
    std::fs::write(
        contents.join("Resources/PrivacyInfo.xcprivacy"),
        br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>NSPrivacyAccessedAPITypes</key><array/>
</dict></plist>"#,
    )
    .expect("the empty privacy manifest writes");
    std::fs::write(
        contents.join("embedded.mobileprovision"),
        embedded_profile(true, false),
    )
    .expect("the profile writes");
    app
}

/// **A1** "Each rule has an ID, severity, evidence and remediation; a
/// golden report exists for a fixture failing multiple rules." (T2):
/// the report serializes deterministically and matches the golden for
/// the multi-fail fixture; every finding carries the four fields and
/// every finding names a rule of the data file.
#[test]
fn a1_t2_each_rule_has_id_severity_evidence_and_remediation_with_a_golden_multi_fail_report() {
    let root = common::scratch("hm84-a1");
    let app = fixture_app_broken(&root);
    let report = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");

    assert!(
        report.findings.len() >= 4,
        "the multi-fail fixture fails multiple rules: {:?}",
        report.findings
    );
    for finding in &report.findings {
        assert!(!finding.rule_id.is_empty(), "the finding names its rule");
        assert!(!finding.evidence.is_empty(), "the finding carries evidence");
        assert!(
            !finding.remediation.is_empty(),
            "the finding carries the remediation"
        );
    }
    let ids: Vec<&str> = report
        .findings
        .iter()
        .map(|finding| finding.rule_id.as_str())
        .collect();
    assert!(ids.contains(&"simulator-slice-in-device-framework"));
    assert!(ids.contains(&"required-reason-api-undeclared"));
    assert!(ids.contains(&"get-task-allow-debuggable"));

    let text = report.render_json();
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm84_preflight_report.json"
    );
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &text).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the report golden is present");
    assert_eq!(text, golden, "the multi-fail report matches the golden");
}

/// **A2** "A device framework containing a simulator slice is reported
/// with the slice and framework named." (T2): the real Mach-O headers
/// are read — the simulator build (`LC_BUILD_VERSION` platform
/// iossimulator) inside `Widget.framework` comes back naming the
/// framework and the slice, the device build does not.
#[test]
fn a2_t2_a_device_framework_with_a_simulator_slice_is_reported_with_slice_and_framework_named() {
    let root = common::scratch("hm84-a2");
    let app = fixture_app_broken(&root);
    let report = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");
    let finding = report
        .findings
        .iter()
        .find(|finding| finding.rule_id == "simulator-slice-in-device-framework")
        .expect("the simulator slice is reported");
    assert!(
        finding.evidence.contains("Widget.framework"),
        "the framework is named: {}",
        finding.evidence
    );
    assert!(
        finding.evidence.contains("arm64"),
        "the slice is named: {}",
        finding.evidence
    );

    let root = common::scratch("hm84-a2-clean");
    let app = fixture_app_good(&root);
    let report = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.rule_id == "simulator-slice-in-device-framework"),
        "the device-only framework is not reported"
    );
}

/// **A3** "Required-reason API usage detected in the binary without a
/// matching privacy manifest declaration is reported." (T2): the
/// binary carries the `UserDefaults` and file-timestamp symbols, the
/// manifest declares nothing — both categories come back named; the
/// clean fixture with a matching declaration does not.
#[test]
fn a3_t2_required_reason_api_use_without_a_matching_declaration_is_reported() {
    let root = common::scratch("hm84-a3");
    let app = fixture_app_broken(&root);
    let report = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");
    let findings: Vec<&hbr_dist::PreflightFinding> = report
        .findings
        .iter()
        .filter(|finding| finding.rule_id == "required-reason-api-undeclared")
        .collect();
    assert!(
        findings
            .iter()
            .any(|finding| finding.evidence.contains("UserDefaults")),
        "the UserDefaults category is named: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.evidence.contains("FileTimestamp")),
        "the file-timestamp category is named: {findings:?}"
    );

    let root = common::scratch("hm84-a3-clean");
    let app = fixture_app_good(&root);
    let report = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.rule_id == "required-reason-api-undeclared"),
        "the declared category is not reported"
    );
}

/// **A4** "The rules data file carries effective-from dates and
/// --as-of evaluates date-dependent rules." (T2): at the pre-effective
/// as-of the date-dependent rules (required-reason 2024-05-01,
/// minimum-os 2024-04-01) are skipped and produce nothing; at the
/// effective as-of they evaluate.
#[test]
fn a4_t2_the_rules_data_file_carries_effective_from_dates_and_as_of_evaluates_them() {
    let root = common::scratch("hm84-a4-early");
    let app = fixture_app_broken(&root);
    let early = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF_EARLY.to_owned(),
    })
    .expect("the preflight runs");
    assert!(
        !early
            .findings
            .iter()
            .any(|finding| finding.rule_id == "required-reason-api-undeclared"),
        "the 2024-05-01 rule is not effective at 2024-01-01"
    );
    assert!(
        !early
            .findings
            .iter()
            .any(|finding| finding.rule_id == "minimum-os-version"),
        "the 2024-04-01 rule is not effective at 2024-01-01"
    );
    assert!(
        early
            .findings
            .iter()
            .any(|finding| finding.rule_id == "simulator-slice-in-device-framework"),
        "the undated rule still evaluates"
    );

    let root = common::scratch("hm84-a4-late");
    let app = fixture_app_broken(&root);
    let late = preflight(&PreflightInput {
        path: app,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the preflight runs");
    assert!(
        late.findings
            .iter()
            .any(|finding| finding.rule_id == "required-reason-api-undeclared"),
        "the date-dependent rule evaluates at 2026-01-01"
    );
}

/// The `.ipa` input path: the preflight over the IPA the HM-83
/// [`write_ipa`] produced matches the preflight over the same app as a
/// directory (the real closed loop), and a non-bundle input refuses
/// with the typed diagnostic.
#[test]
fn the_ipa_input_matches_the_directory_and_a_non_bundle_refuses() {
    let root = common::scratch("hm84-ipa");
    let app = fixture_app_broken(&root);
    let dir_report = preflight(&PreflightInput {
        path: app.clone(),
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the directory preflight runs");
    let ipa = root.join("BrokenApp.ipa");
    write_ipa(&ipa, &app).expect("the ipa writes");
    let ipa_report = preflight(&PreflightInput {
        path: ipa,
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect("the ipa preflight runs");
    let ids = |report: &hbr_dist::PreflightReport| -> Vec<String> {
        report
            .findings
            .iter()
            .map(|finding| finding.rule_id.clone())
            .collect()
    };
    assert_eq!(
        ids(&dir_report),
        ids(&ipa_report),
        "the IPA input yields the same rule hits as the directory"
    );

    let root = common::scratch("hm84-refuse");
    std::fs::write(
        root.join("not-a-bundle.txt"),
        b"neither app nor archive nor ipa",
    )
    .expect("the decoy writes");
    let error = preflight(&PreflightInput {
        path: root.join("not-a-bundle.txt"),
        as_of: PIN_AS_OF.to_owned(),
    })
    .expect_err("a non-bundle input refuses");
    assert_eq!(
        error.diagnostic().code().raw(),
        1507,
        "the refusal maps to the preflight diagnostic"
    );
}
