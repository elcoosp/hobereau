//! The runnable Linux ship demo (HM-102): the fixture app
//! `tests/fixtures/linux-ship/HelloShip` ships end to end through the
//! REAL seams — the census gate, the cross-compile plan, the native
//! resource compile, the flat bundle, the re-seal, the IPA, the preflight
//! and the identity digest — with the scripted driver standing in for
//! `swiftc` and a fixture SDK: no macOS process, no toolchain and no SDK
//! is needed on the host.
//!
//! Run: `cargo run -p hbr-cli --example linux_ship`

use std::path::{Path, PathBuf};

use hbr_cli::ship::{LinuxShipRequest, run_linux_ship};
use hbr_exec::ToolResponse;
use hbr_fixtures::xip::{iphoneos_sdk_tree, write_sdk_xip};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_sdk::import_archive;

fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn main() {
    let manifest =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo runs examples"));
    let scratch = tempfile::tempdir().expect("the scratch dir creates");
    let root = scratch.path().join("app");
    copy_tree(&manifest.join("tests/fixtures/linux-ship"), &root).expect("the fixture app copies");

    // The SDK: the real importer over the fixture xip (a user imports an
    // Apple SDK xip with `hobereau sdk import`).
    let xip_dir = tempfile::tempdir().expect("the xip dir creates");
    let xip = write_sdk_xip(xip_dir.path(), &iphoneos_sdk_tree());
    let import = import_archive(&xip, &scratch.path().join("cache")).expect("the import succeeds");
    let sdk_root = scratch
        .path()
        .join("cache")
        .join(&import.destination)
        .join(import.top_level[0].clone());

    // The one process the run spawns: `swiftc` answered with a Mach-O.
    let work = scratch.path().join("work");
    std::fs::create_dir_all(&work).expect("the work dir creates");
    let executable =
        macho_object(b"hello from the linux ship example").expect("the fixture builds");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("HelloShip", executable),
    ]);

    let ship = run_linux_ship(
        &LinuxShipRequest {
            root: &root,
            app: "HelloShip",
            name: "HelloShip",
            bundle_identifier: "dev.elcoosp.helloship",
            version: "1.0.0",
            build: "1",
            min_os: "17.0",
            sdk_root: &sdk_root,
            swift_resource_dir: None,
            swift_version: "Swift version 6.2.1 (swift-6.2.1-RELEASE)",
            work_dir: &work,
            as_of: "2026-12-16",
            upload: None,
        },
        &driver,
    )
    .expect("the Linux ship pipeline runs");

    println!(
        "{}",
        serde_json::to_string_pretty(&ship.to_json()).expect("the report serializes")
    );
}
