//! HM-102 (the Linux-only ship path): the FLAT bundle re-seal.
//!
//! Plan pin (quoted verbatim from `milestones/HM-102.md`):
//!
//! > **A2** "The Linux pipeline from sources to a validated, signed IPA runs with zero macOS processes when the app has no unsupported resources (T4)."
//!
//! The pin's "signed" clause over a flat (iOS-family) bundle: `reseal`
//! seals the `Contents` layout only (HM-13 / HM-82); an iOS app keeps
//! `Info.plist`, the executable and the resources at its bundle root.
//! `reseal_flat` reads them there, hashes every bundle-root-relative
//! resource into `CodeResources`, and writes the signature at
//! `_CodeSignature/CodeResources` — with zero tool invocations (the
//! pipeline's driver ledger proves none is consulted).

mod common;

use hbr_fixtures::macho_object;
use hbr_sign::{reseal, reseal_flat, verify_image};

/// The canonical flat `Info.plist` the fixture tree carries.
const INFO_PLIST: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
<dict>
\t<key>CFBundleExecutable</key>
\t<string>HelloShip</string>
\t<key>CFBundleIdentifier</key>
\t<string>dev.elcoosp.helloship</string>
</dict>
</plist>
";

/// Writes one file, creating its parent directories.
///
/// # Panics
///
/// Panics when the fixture tree cannot be written (a scratch disk
/// failure).
fn write(path: &std::path::Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("parent dir");
    std::fs::write(path, bytes).expect("file written");
}

/// Builds the flat fixture bundle: root plist, root executable, one
/// compiled locale and one privacy manifest.
fn flat_app(label: &str) -> (std::path::PathBuf, Vec<u8>) {
    let root = common::scratch(label);
    let app = root.join("HelloShip.app");
    write(&app.join("Info.plist"), INFO_PLIST);
    let executable = macho_object(b"flat ship executable").expect("the fixture builds");
    write(&app.join("HelloShip"), &executable);
    write(
        &app.join("en.lproj/Localizable.strings"),
        b"bplist00-compiled-en",
    );
    write(
        &app.join("PrivacyInfo.xcprivacy"),
        b"<plist version=\"1.0\"/>",
    );
    (app, executable)
}

/// HM-102 A2 (quoted verbatim from `milestones/HM-102.md`):
///
/// > "The Linux pipeline from sources to a validated, signed IPA runs with zero macOS processes when the app has no unsupported resources (T4)."
///
/// The "signed" clause over the flat layout: the seal reads the root
/// plist and executable, lists every bundle-root-relative resource, and
/// verifies.
#[test]
fn a2_the_flat_bundle_reseals_with_root_relative_resources() {
    let (app, executable) = flat_app("hm102-flat");

    let report = reseal_flat(&app).expect("the flat bundle re-seals");
    assert_eq!(report.identifier, "dev.elcoosp.helloship");
    assert_eq!(report.special_slots, 3, "info, requirements, resources");

    // The signature sits at the bundle root, and the resource list names
    // the resources by their bundle-root-relative paths (the renderer
    // nests directory components) — never under `Contents/`, never the
    // plist, the executable or the signature itself.
    let resources = std::fs::read_to_string(app.join("_CodeSignature/CodeResources"))
        .expect("the flat CodeResources writes at the bundle root");
    let locale_dir = resources
        .find("<key>en.lproj</key>")
        .expect("the locale directory rides the resource list");
    let locale_file = resources
        .find("<key>Localizable.strings</key>")
        .expect("the compiled locale rides the resource list");
    assert!(
        locale_dir < locale_file,
        "the locale file nests under its .lproj directory: {resources}"
    );
    assert!(
        resources.contains("<key>PrivacyInfo.xcprivacy</key>"),
        "the flat resource is a bundle-root-relative top-level key: {resources}"
    );
    assert!(
        !resources.contains("<key>HelloShip</key>"),
        "the executable is a code slot, never a resource: {resources}"
    );
    assert!(
        !resources.contains("<file>Info.plist</key>"),
        "the plist rides its special slot: {resources}"
    );
    assert!(
        !resources.contains("_CodeSignature"),
        "the signature never covers itself: {resources}"
    );
    assert!(
        !resources.contains("Contents"),
        "a flat bundle has no Contents tree: {resources}"
    );

    // The executable is sealed and verifies.
    let sealed = std::fs::read(app.join("HelloShip")).expect("the sealed executable");
    assert_ne!(sealed, executable, "the seal changed the executable");
    let verify = verify_image(&sealed).expect("the sealed image parses");
    assert_eq!(verify.identifier, "dev.elcoosp.helloship");
    assert!(
        verify.mismatches.is_empty(),
        "the seal verifies: {:?}",
        verify.mismatches
    );

    // Sealing an already-sealed flat tree is idempotent.
    let again = reseal_flat(&app).expect("the sealed flat tree re-seals");
    assert_eq!(
        again, report,
        "an identical tree re-seals to identical bytes"
    );
    assert_eq!(
        std::fs::read(app.join("HelloShip")).expect("the re-sealed executable"),
        sealed
    );
}

/// The layout gap that motivates the flat re-seal: the `Contents` seal
/// refuses a flat tree typed (no `Contents/Info.plist`), so the two
/// seals can never be confused for one another.
#[test]
fn the_contents_seal_refuses_a_flat_tree() {
    let (app, _executable) = flat_app("hm102-contents-gap");
    let error = reseal(&app).expect_err("the Contents seal does not read a flat tree");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0807");
}
