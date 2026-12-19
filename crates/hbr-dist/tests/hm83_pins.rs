//! The HM-83 pin suite (`hbr-dist` archive and export, slices a/b). The
//! A1 and A4 pins ride the real interfaces: the archive producer writes
//! a real tree and the plist reader parses real bytes. The A1
//! `codesign`-recorded oracle fixtures are the macOS T3 lane (no
//! recording exists in-repo yet); the T2 tier pins the deterministic
//! layout and Info.plist golden.

use std::path::Path;

use hbr_dist::{ArchiveSpec, archive_info_plist, parse_export_options, write_archive};

mod common;

/// The fixed creation instant of the archive pins: 2026-01-01T00:00:00Z.
const PIN_NOW_UNIX: u64 = 1_767_225_600;

/// Builds a fixture app and dSYM tree under `root` (byte-faithful copies
/// are what the archive pins; the seal inside is HM-82's business).
fn build_fixture(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let app = root.join("MyApp.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).expect("app dirs");
    std::fs::create_dir_all(app.join("Contents/Resources")).expect("app resources");
    std::fs::write(app.join("Contents/Info.plist"), b"<plist><dict/></plist>")
        .expect("app Info.plist");
    std::fs::write(
        app.join("Contents/MacOS/MyApp"),
        b"fixture executable bytes\n",
    )
    .expect("app exe");
    std::fs::write(app.join("Contents/Resources/carrot.txt"), b"carrot\n").expect("app resource");
    let dsym = root.join("MyApp.app.dSYM");
    std::fs::create_dir_all(dsym.join("Contents/Resources/DWARF")).expect("dsym dirs");
    std::fs::write(
        dsym.join("Contents/Info.plist"),
        b"<plist><dict><key>CFBundleIdentifier</key><string>com.apple.xcode.dsym.dev.elcoosp.myapp</string></dict></plist>",
    )
    .expect("dsym Info.plist");
    std::fs::write(
        dsym.join("Contents/Resources/DWARF/MyApp"),
        b"dwarf bytes\n",
    )
    .expect("dsym dwarf");
    (app, dsym)
}

/// The archive spec the pins ride.
fn demo_spec(app: &Path, dsym: &Path) -> ArchiveSpec {
    ArchiveSpec {
        name: "MyApp".to_owned(),
        scheme: "MyApp".to_owned(),
        bundle_identifier: "dev.elcoosp.myapp".to_owned(),
        short_version: "1.2".to_owned(),
        bundle_version: "42".to_owned(),
        app_dir: app.to_path_buf(),
        dsym_dirs: vec![dsym.to_path_buf()],
        created_unix: PIN_NOW_UNIX,
    }
}

/// **A1** "archive produces an xcarchive whose Info.plist and layout
/// match the oracle fixtures (golden)." (T2 half): the archive tree
/// carries the documented layout — `Info.plist`,
/// `Products/Applications/<app>`, `dSYMs/<dSYM>` — sorted, with the app
/// and dSYM copies byte-faithful and the Info.plist golden-pinned; the
/// recorded-`xcodebuild` oracle fixtures are the macOS T3 lane.
#[test]
fn a1_t2_the_xcarchive_layout_and_info_plist_are_deterministic() {
    let root_a = common::scratch("hm83-a1-a");
    let root_b = common::scratch("hm83-a1-b");
    let (app_a, dsym_a) = build_fixture(&root_a);
    let (app_b, dsym_b) = build_fixture(&root_b);
    let spec_a = demo_spec(&app_a, &dsym_a);
    let spec_b = demo_spec(&app_b, &dsym_b);

    let archive_a = root_a.join("MyApp.xcarchive");
    let archive_b = root_b.join("MyApp.xcarchive");
    let layout_a = write_archive(&archive_a, &spec_a).expect("the archive writes");
    let layout_b = write_archive(&archive_b, &spec_b).expect("the archive writes");
    assert_eq!(
        layout_a.files, layout_b.files,
        "identical inputs yield identical layouts"
    );
    assert_eq!(
        layout_a.files,
        vec![
            "Info.plist".to_owned(),
            "Products/Applications/MyApp.app".to_owned(),
            "dSYMs/MyApp.app.dSYM".to_owned(),
        ],
        "the layout is the documented archive shape, sorted"
    );

    // The copies are byte-faithful: the executable, a resource, the dSYM
    // dwarf and the dSYM Info.plist round-trip exactly.
    assert_eq!(
        std::fs::read(archive_a.join("Products/Applications/MyApp.app/Contents/MacOS/MyApp"))
            .expect("the copied exe reads"),
        b"fixture executable bytes\n",
        "the app copy is byte-faithful"
    );
    assert_eq!(
        std::fs::read(
            archive_a.join("Products/Applications/MyApp.app/Contents/Resources/carrot.txt")
        )
        .expect("the copied resource reads"),
        b"carrot\n"
    );
    assert_eq!(
        std::fs::read(archive_a.join("dSYMs/MyApp.app.dSYM/Contents/Resources/DWARF/MyApp"))
            .expect("the copied dwarf reads"),
        b"dwarf bytes\n"
    );
    assert!(
        std::fs::read_link(archive_a.join("Products/Applications/MyApp.app/Contents/MacOS/MyApp"))
            .is_err(),
        "plain files copy as plain files"
    );

    // The Info.plist golden (deterministic, fixed clock).
    let plist = archive_info_plist(&spec_a).expect("the Info.plist renders");
    assert_eq!(
        plist,
        archive_info_plist(&spec_b).expect("the Info.plist renders"),
        "the Info.plist is byte-deterministic across roots"
    );
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm83_archive_info.plist"
    );
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &plist).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the archive golden is present");
    assert_eq!(plist, golden, "the archive Info.plist matches the golden");
}

/// **A4** "exportOptions.plist keys unknown to hobereau produce a
/// warning naming the key, never silently dropped." (T2): the known
/// keys parse into the typed options and every unknown key — the real
/// `thinning` and `manifest` keys hobereau fences out — comes back as a
/// warning naming it, in document order.
#[test]
fn a4_t2_unknown_export_options_keys_produce_a_warning_naming_the_key() {
    let bytes = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>method</key><string>developer-id</string>
<key>teamID</key><string>TEAM8Q3K9P</string>
<key>thinning</key><string>&lt;none&gt;</string>
<key>uploadSymbols</key><false/>
<key>manifest</key><dict><key>appURL</key><string>https://example.invalid/app</string></dict>
<key>destination</key><string>export</string>
</dict></plist>"#;
    let (options, warnings) = parse_export_options(bytes).expect("the options parse");
    assert_eq!(
        options.method.as_ref().map(|method| method.as_str()),
        Some("developer-id")
    );
    assert_eq!(options.team_id.as_deref(), Some("TEAM8Q3K9P"));
    assert_eq!(options.upload_symbols, Some(false));
    assert_eq!(
        warnings,
        vec![
            "destination".to_owned(),
            "manifest".to_owned(),
            "thinning".to_owned()
        ],
        "every unknown key warns by name, in the reader's sorted-key order — never dropped"
    );
}

/// The provisioningProfiles map and an unsupported method refuse loudly.
#[test]
fn the_profile_map_parses_and_unsupported_methods_refuse() {
    let bytes = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>provisioningProfiles</key><dict>
<key>dev.elcoosp.myapp</key><string>MyApp Store</string>
<key>dev.elcoosp.widget</key><string>Widget Store</string>
</dict>
</dict></plist>"#;
    let (options, warnings) = parse_export_options(bytes).expect("the options parse");
    assert_eq!(
        options.method.as_ref().map(|method| method.as_str()),
        Some("app-store-connect")
    );
    assert_eq!(
        options.provisioning_profiles,
        vec![
            ("dev.elcoosp.myapp".to_owned(), "MyApp Store".to_owned()),
            ("dev.elcoosp.widget".to_owned(), "Widget Store".to_owned()),
        ],
        "the profile map parses in sorted key order"
    );
    assert_eq!(warnings, Vec::<String>::new());
    let bad = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>method</key><string>ad-hoc</string>
</dict></plist>"#;
    assert!(
        parse_export_options(bad).is_err(),
        "a method outside the supported five refuses"
    );
}

// ---------------------------------------------------------------------------
// slice c: A2 (the method/profile export flow through the HM-81 matcher) and
// A3 (the deterministic IPA zip). The fixtures are unsigned plist-form
// profile documents riding the real `hbr-sign` parser; the matcher is the
// real HM-81 engine, not a mirror.
// ---------------------------------------------------------------------------

use hbr_dist::{ExportMethod, ExportOptions, ExportRequest, plan_export, write_ipa};
use hbr_sign::{ProfileDocument, parse_profile_document};

/// The team the fixture profiles carry.
const PIN_TEAM: &str = "TEAM8Q3K9P";
/// The bundle id the fixture profiles provision.
const PIN_BUNDLE: &str = "dev.elcoosp.myapp";

/// The plist body of one fixture profile: `extra` carries the
/// class-discriminating keys (`Entitlements.get-task-allow`,
/// `ProvisionedDevices`, `ProvisionsAllDevices`).
fn profile_plist(name: &str, uuid: &str, extra: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Name</key><string>{name}</string>\n\
         <key>UUID</key><string>{uuid}</string>\n\
         <key>TeamIdentifier</key><array><string>{PIN_TEAM}</string></array>\n\
         <key>CreationDate</key><date>2026-01-01T00:00:00Z</date>\n\
         <key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date>\n\
         {extra}\n\
         </dict></plist>\n"
    )
    .into_bytes()
}

/// The four fixture profiles: development (get-task-allow), ad-hoc
/// (device-bound), store (device-less distribution) and enterprise
/// (`ProvisionsAllDevices`).
fn fixture_profiles() -> Vec<ProfileDocument> {
    let development = profile_plist(
        "MyApp Development",
        "uuid-development",
        "<key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><true/>\n\
         <key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>\n\
         </dict>",
    );
    let ad_hoc = profile_plist(
        "MyApp Ad Hoc",
        "uuid-adhoc",
        "<key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><false/>\n\
         <key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>\n\
         </dict>\n\
         <key>ProvisionedDevices</key><array><string>udid-0001</string></array>",
    );
    let store = profile_plist(
        "MyApp Store",
        "uuid-store",
        "<key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><false/>\n\
         <key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>\n\
         </dict>",
    );
    let enterprise = profile_plist(
        "MyApp In House",
        "uuid-enterprise",
        "<key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><false/>\n\
         <key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>\n\
         </dict>\n\
         <key>ProvisionsAllDevices</key><true/>",
    );
    [development, ad_hoc, store, enterprise]
        .iter()
        .map(|bytes| parse_profile_document(bytes).expect("the fixture profile parses"))
        .collect()
}

/// The export request the pins ride (the fixed clock; the device UDID
/// the fixture ad-hoc profile binds — the release-testing flow installs
/// to a device; no fingerprint — the certificate rule skips `None`).
fn pin_request() -> ExportRequest {
    ExportRequest {
        bundle_id: PIN_BUNDLE.to_owned(),
        team_id: PIN_TEAM.to_owned(),
        entitlements: std::collections::BTreeMap::new(),
        signing_fingerprint: None,
        device_udid: Some("udid-0001".to_owned()),
        now_unix: PIN_NOW_UNIX,
    }
}

/// **A2** "Export with each supported method selects the matching profile
/// and certificate type or fails with the profile-matching explanation."
/// (T2): the five documented methods select the class-matching profile
/// through the real HM-81 matcher and the method's certificate type; a
/// candidate set that refuses (expired) fails carrying the matcher's
/// explanation (the rule name and the fix guidance); the
/// `provisioningProfiles` map pins the profile by name.
#[test]
fn a2_t2_each_method_selects_the_matching_profile_and_certificate_type_or_fails_with_the_explanation()
 {
    let profiles = fixture_profiles();
    let request = pin_request();

    // Every supported method selects its class and certificate type.
    let cases: &[(
        ExportMethod,
        &str, // profile uuid
        &str, // certificate type
        &str, // implied signing style
    )] = &[
        (
            ExportMethod::AppStoreConnect,
            "uuid-store",
            "Apple Distribution",
            "manual",
        ),
        (
            ExportMethod::ReleaseTesting,
            "uuid-adhoc",
            "Apple Distribution",
            "automatic",
        ),
        (
            ExportMethod::Debugging,
            "uuid-development",
            "Apple Development",
            "automatic",
        ),
        (
            ExportMethod::Enterprise,
            "uuid-enterprise",
            "iPhone Distribution",
            "manual",
        ),
        (
            ExportMethod::DeveloperId,
            "uuid-store",
            "Developer ID Application",
            "automatic",
        ),
    ];
    for (method, uuid, certificate, style) in cases {
        let plan = plan_export(*method, &ExportOptions::default(), &request, &profiles)
            .unwrap_or_else(|error| panic!("the {method:?} export plans: {error}"));
        assert_eq!(
            plan.profile_uuid, *uuid,
            "the {method:?} export matches the class"
        );
        assert_eq!(plan.certificate_type, *certificate);
        assert_eq!(plan.signing_style, *style);
    }

    // A candidate set that refuses: the expired profile fails with the
    // profile-matching explanation (the rule name and the fix guidance
    // ride the error, never a bare refusal).
    let expired = profile_plist(
        "MyApp Expired",
        "uuid-expired",
        "<key>Entitlements</key><dict>\n\
         <key>get-task-allow</key><false/>\n\
         <key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>\n\
         </dict>",
    );
    let expired = String::from_utf8(expired)
        .expect("the plist is text")
        .replace("2027-01-01T00:00:00Z", "2020-01-01T00:00:00Z")
        .into_bytes();
    let expired = parse_profile_document(&expired).expect("the expired fixture parses");
    let explanation = plan_export(
        ExportMethod::AppStoreConnect,
        &ExportOptions::default(),
        &request,
        std::slice::from_ref(&expired),
    )
    .expect_err("the expired profile must fail");
    let text = explanation.to_string();
    assert!(
        text.contains("expired"),
        "the explanation carries the matcher's expiry refusal: {text}"
    );
    assert!(
        text.contains("renew the profile"),
        "the explanation carries the fix guidance: {text}"
    );

    // The provisioningProfiles map pins the profile by name: the
    // release-testing method must select the named ad-hoc profile even
    // with the full candidate set present, and a map entry naming an
    // absent profile refuses with the naming detail.
    let named = ExportOptions {
        method: Some(ExportMethod::ReleaseTesting),
        provisioning_profiles: vec![(PIN_BUNDLE.to_owned(), "MyApp Ad Hoc".to_owned())],
        ..ExportOptions::default()
    };
    let plan = plan_export(ExportMethod::ReleaseTesting, &named, &request, &profiles)
        .expect("the named profile plans");
    assert_eq!(plan.profile_uuid, "uuid-adhoc");
    let absent = ExportOptions {
        provisioning_profiles: vec![(PIN_BUNDLE.to_owned(), "Not Issued".to_owned())],
        ..ExportOptions::default()
    };
    let error = plan_export(ExportMethod::ReleaseTesting, &absent, &request, &profiles)
        .expect_err("the absent named profile must fail");
    assert!(
        error.to_string().contains("Not Issued"),
        "the refusal names the missing profile: {error}"
    );
}

/// **A3** "The IPA is byte-identical across runs and roots modulo
/// signature bytes." (T2): the deterministic zip written from two
/// different roots is byte-identical (relative entry names, fixed DOS
/// timestamps, sorted entries, fixed modes), the container parses back
/// through its central directory with every CRC intact, and the entries
/// carry the `Payload/<app>` shape.
#[test]
fn a3_t2_the_ipa_is_byte_identical_across_runs_and_roots() {
    let root_a = common::scratch("hm83-a3-a");
    let root_b = common::scratch("hm83-a3-b");
    let (app_a, _dsym_a) = build_fixture(&root_a);
    let (app_b, _dsym_b) = build_fixture(&root_b);

    let ipa_a = root_a.join("MyApp.ipa");
    let ipa_b = root_b.join("MyApp.ipa");
    let layout_a = write_ipa(&ipa_a, &app_a).expect("the ipa writes");
    let layout_b = write_ipa(&ipa_b, &app_b).expect("the ipa writes");
    assert_eq!(
        layout_a.entries, layout_b.entries,
        "identical inputs yield identical entry lists"
    );

    let bytes_a = std::fs::read(&ipa_a).expect("the ipa bytes read");
    let bytes_b = std::fs::read(&ipa_b).expect("the ipa bytes read");
    assert_eq!(
        bytes_a, bytes_b,
        "the IPA is byte-identical across runs and roots"
    );

    // The container parses back: the EOCD closes it, the central
    // directory carries the entries, every CRC matches the payload.
    let eocd = read_eocd(&bytes_a);
    assert_eq!(
        eocd.0,
        u16::try_from(layout_a.entries.len()).expect("the entry count fits u16"),
        "the EOCD counts the entries"
    );
    let entries = read_central_directory(&bytes_a, eocd.1);
    assert_eq!(
        entries.len(),
        layout_a.entries.len(),
        "the central directory carries every entry"
    );
    assert_eq!(
        layout_a.entries.first().map(String::as_str),
        Some("Payload/"),
        "the Payload root leads the sorted entries"
    );
    assert!(
        layout_a
            .entries
            .iter()
            .any(|name| name == "Payload/MyApp.app/Contents/MacOS/MyApp"),
        "the executable rides Payload/<app>: {:?}",
        layout_a.entries
    );
    for (name, crc, size) in &entries {
        let data = read_local_entry(&bytes_a, name, *size)
            .unwrap_or_else(|| panic!("the local entry {name} reads"));
        assert_eq!(
            hbr_dist::ipa_crc32(&data),
            *crc,
            "the CRC of {name} matches"
        );
    }
}

/// The EOCD fields the A3 parse-back needs: (entry count, central
/// directory offset). The EOCD layout from its signature: disk numbers
/// (4+2+2), the entry counts at +8/+10, the size at +12, the offset at
/// +16, the comment length at +20 — the writer emits no comment.
fn read_eocd(bytes: &[u8]) -> (u16, u32) {
    let end = bytes.len();
    assert!(end >= 22, "an EOCD needs 22 bytes");
    let sig = u32::from_le_bytes(bytes[end - 22..end - 18].try_into().expect("sig"));
    assert_eq!(sig, 0x0605_4b50, "the EOCD signature");
    let count = u16::from_le_bytes(bytes[end - 14..end - 12].try_into().expect("count"));
    let offset = u32::from_le_bytes(bytes[end - 6..end - 2].try_into().expect("offset"));
    (count, offset)
}

/// The central-directory entries: (name, crc32, uncompressed size).
fn read_central_directory(bytes: &[u8], offset: u32) -> Vec<(String, u32, u32)> {
    let mut at = offset as usize;
    let mut entries = Vec::new();
    while u32::from_le_bytes(bytes[at..at + 4].try_into().expect("sig")) == 0x0201_4b50 {
        let crc = u32::from_le_bytes(bytes[at + 16..at + 20].try_into().expect("crc"));
        let size = u32::from_le_bytes(bytes[at + 24..at + 28].try_into().expect("size"));
        let name_len = u16::from_le_bytes(bytes[at + 28..at + 30].try_into().expect("len"));
        let extra_len = u16::from_le_bytes(bytes[at + 30..at + 32].try_into().expect("extra"));
        let comment_len = u16::from_le_bytes(bytes[at + 32..at + 34].try_into().expect("comment"));
        let name = String::from_utf8(bytes[at + 46..at + 46 + name_len as usize].to_vec())
            .expect("the entry name");
        entries.push((name, crc, size));
        at += 46 + name_len as usize + extra_len as usize + comment_len as usize;
    }
    entries
}

/// Reads one stored local entry's payload by name.
fn read_local_entry(bytes: &[u8], name: &str, size: u32) -> Option<Vec<u8>> {
    let mut at = 0usize;
    loop {
        let sig = u32::from_le_bytes(bytes[at..at + 4].try_into().ok()?);
        if sig != 0x0403_4b50 {
            return None;
        }
        let name_len = u16::from_le_bytes(bytes[at + 26..at + 28].try_into().ok()?) as usize;
        let extra_len = u16::from_le_bytes(bytes[at + 28..at + 30].try_into().ok()?) as usize;
        let entry_name = String::from_utf8(bytes[at + 30..at + 30 + name_len].to_vec()).ok()?;
        let data_at = at + 30 + name_len + extra_len;
        if entry_name == name {
            return Some(bytes[data_at..data_at + size as usize].to_vec());
        }
        let size = u32::from_le_bytes(bytes[at + 18..at + 22].try_into().ok()?) as usize;
        at = data_at + size;
    }
}
