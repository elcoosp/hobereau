//! The HM-83 demo: archive a fixture app into an `.xcarchive` (layout,
//! `Info.plist`, dSYM inclusion), read an `exportOptions.plist` with the
//! unknown-key warnings (A4), plan the export through the real HM-81
//! matcher (A2) and write the deterministic IPA zip (A3). No real Apple
//! tool runs here (the recorded `xcodebuild` oracle fixtures are the
//! macOS lane); the demo rides the repo's own plist reader, fs layer and
//! the `hbr-sign` matcher.

use std::path::Path;

use hbr_dist::{
    ArchiveSpec, ExportMethod, ExportRequest, archive_info_plist, parse_export_options,
    plan_export, write_archive, write_ipa,
};

/// The fixed demo clock: 2026-01-01T00:00:00Z (the `CreationDate`).
const DEMO_NOW_UNIX: u64 = 1_767_225_600;

/// Builds a fixture app and dSYM tree under `root`.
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
        dsym.join("Contents/Resources/DWARF/MyApp"),
        b"dwarf bytes\n",
    )
    .expect("dsym dwarf");
    (app, dsym)
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-dist-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root");

    // 1. The xcarchive: the layout and Info.plist are deterministic for
    //    the fixed clock (A1's T2 half).
    let (app, dsym) = build_fixture(&root);
    let spec = ArchiveSpec {
        name: "MyApp".to_owned(),
        scheme: "MyApp".to_owned(),
        bundle_identifier: "dev.elcoosp.myapp".to_owned(),
        short_version: "1.2".to_owned(),
        bundle_version: "42".to_owned(),
        app_dir: app.clone(),
        dsym_dirs: vec![dsym],
        created_unix: DEMO_NOW_UNIX,
    };
    let archive = root.join("MyApp.xcarchive");
    let layout = write_archive(&archive, &spec).expect("the archive writes");
    println!("archive: {}", archive.display());
    for file in &layout.files {
        println!("  {file}");
    }
    println!(
        "created: {}",
        archive_info_plist(&spec)
            .expect("the Info.plist renders")
            .lines()
            .find_map(|line| line
                .trim()
                .strip_prefix("<date>")
                .and_then(|rest| rest.strip_suffix("</date>")))
            .unwrap_or("?")
    );

    // 2. The exportOptions: the documented keys parse, the unknown keys
    //    warn by name (A4).
    let options_plist = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>teamID</key><string>TEAM8Q3K9P</string>
<key>signingCertificate</key><string>Apple Distribution</string>
<key>uploadSymbols</key><true/>
<key>thinning</key><string>&lt;none&gt;</string>
</dict></plist>"#;
    let (options, warnings) = parse_export_options(options_plist).expect("the options parse");
    println!(
        "method  : {} (implied style {})",
        options.method.map_or("unset", ExportMethod::as_str),
        options
            .method
            .map_or("unset", ExportMethod::implied_signing_style)
    );
    println!(
        "team    : {}",
        options.team_id.as_deref().unwrap_or("unset")
    );
    for warning in &warnings {
        println!("warning : the exportOptions key {warning:?} is unknown to hobereau");
    }

    // 3. The export flow (A2): the method selects the matching profile
    //    through the real HM-81 matcher — the fixture profile is the
    //    unsigned plist form; a real one rides the attached-CMS parser.
    let profile = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Name</key><string>MyApp Store</string>
<key>UUID</key><string>DEMO-UUID-0001</string>
<key>TeamIdentifier</key><array><string>TEAM8Q3K9P</string></array>
<key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date>
<key>Entitlements</key><dict>
<key>get-task-allow</key><false/>
<key>application-identifier</key><string>TEAM8Q3K9P.dev.elcoosp.myapp</string>
</dict>
</dict></plist>"#;
    let profile = hbr_sign::parse_profile_document(profile).expect("the profile parses");
    let request = ExportRequest {
        bundle_id: "dev.elcoosp.myapp".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: std::collections::BTreeMap::new(),
        signing_fingerprint: None,
        device_udid: None,
        now_unix: DEMO_NOW_UNIX,
    };
    let plan = plan_export(
        options.method.unwrap_or(ExportMethod::AppStoreConnect),
        &options,
        &request,
        std::slice::from_ref(&profile),
    )
    .expect("the export plans");
    println!(
        "export  : profile {} ({}), certificate {}, style {}",
        plan.profile_name, plan.profile_uuid, plan.certificate_type, plan.signing_style
    );

    // 4. The deterministic IPA (A3): the byte-identical zip of the app
    //    tree under Payload/<app>.
    let ipa = root.join("MyApp.ipa");
    let layout = write_ipa(&ipa, &app).expect("the ipa writes");
    println!(
        "ipa     : {} ({} entries)",
        ipa.display(),
        layout.entries.len()
    );

    let _ = std::fs::remove_dir_all(&root);
}
