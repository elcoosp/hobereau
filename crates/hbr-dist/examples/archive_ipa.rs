//! The HM-83 slices-a/b demo: archive a fixture app into an `.xcarchive`
//! (layout, `Info.plist`, dSYM inclusion) and read an
//! `exportOptions.plist` with the unknown-key warnings (A4). No real
//! Apple tool runs here (the recorded `xcodebuild` oracle fixtures are
//! the macOS T3 lane); the demo rides the repo's own plist reader and
//! fs layer.

use std::path::Path;

use hbr_dist::{
    ArchiveSpec, ExportMethod, archive_info_plist, parse_export_options, write_archive,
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

    let _ = std::fs::remove_dir_all(&root);
}
