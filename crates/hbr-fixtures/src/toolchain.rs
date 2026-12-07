//! A fake developer-dir layout for the probe/fingerprint/doctor tests and
//! the probe example (HM-16 scope: "Fake layout builder in hbr-fixtures"):
//! the `XcodeDefault.xctoolchain` tool set, a toolchain `version.plist` and
//! one stub SDK — everything `probe` and `fingerprint` read, no real tools.

use std::path::{Path, PathBuf};

/// The built fake layout: the developer dir `probe` resolves.
#[derive(Debug)]
pub struct FakeToolchain {
    /// The developer directory (feed it to `DEVELOPER_DIR`).
    pub developer_dir: PathBuf,
}

/// Builds a fake developer dir under `root` with the three required tools
/// carrying `tool_payload` as their bytes, a version.plist, and a stub
/// SDK. Deterministic content, so fingerprints of two identical builds are
/// equal (HM-16 A2).
///
/// # Errors
///
/// [`std::io::Error`] when any directory or file cannot be created.
pub fn fake_toolchain(root: &Path, tool_payload: &[u8]) -> std::io::Result<FakeToolchain> {
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin)?;
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), tool_payload)?;
    }
    std::fs::write(
        root.join("Toolchains/XcodeDefault.xctoolchain/version.plist"),
        b"<?xml version=\"1.0\"?><plist><string>15.0</string></plist>",
    )?;
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX15.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/include"))?;
    std::fs::write(sdk.join("usr/include/Stub.h"), b"stub sdk header v1")?;
    Ok(FakeToolchain {
        developer_dir: root.to_path_buf(),
    })
}
