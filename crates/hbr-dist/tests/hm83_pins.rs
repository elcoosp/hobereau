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
