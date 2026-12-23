//! The dependency-fix pins (`xtask/tests/advisory_pins.rs`): the RUSTSEC
//! advisory floors the session's dependency bump landed, quoted verbatim
//! from the advisory records, asserted over the REAL workspace `Cargo.lock`
//! and the REAL consuming manifests. The lockfile ratchet: once the tree
//! resolves above a patched floor, no later `cargo update` may drag it
//! back below the patched range without this test going red.
//!
//! Advisory records (the `rustsec/advisory-db` entries, `[versions]`):
//! - RUSTSEC-2023-0071 (rsa, CVE-2023-49092, Marvin timing sidechannel):
//!   `patched = [">= 0.10.0"]`.
//! - RUSTSEC-2026-0194 (quick-xml, quadratic attribute scan,
//!   tafia/quick-xml#969): `patched = [">= 0.41.0"]`.
//! - RUSTSEC-2026-0195 (quick-xml, uncapped namespace bindings,
//!   tafia/quick-xml#970): `patched = [">= 0.41.0"]`.

use std::fs;
use std::path::PathBuf;

use xtask::release::parse_cargo_lock;

/// The repo root this integration test runs against.
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf()
}

/// Parses a `major.minor.patch` version string into its numeric triple.
/// Third-party version strings in `Cargo.lock` are exact triples; a
/// prerelease suffix never reaches a resolved lockfile row.
fn version_triple(version: &str) -> (u64, u64, u64) {
    let parts: Vec<&str> = version.split('.').collect();
    assert!(
        parts.len() >= 3,
        "expected a semver triple, read {version:?}"
    );
    let digit = |part: &str| -> u64 {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits
            .parse()
            .unwrap_or_else(|_| panic!("expected numeric version component in {version:?}"))
    };
    (digit(parts[0]), digit(parts[1]), digit(parts[2]))
}

/// RUSTSEC-2023-0071: "patched = [\">= 0.10.0\"]" — the resolved `rsa`
/// version in the workspace `Cargo.lock` is at least 0.10.0, and the
/// consuming manifest (`hbr-sign`, the only `rsa` consumer) requires the
/// patched series so a lockfile regeneration cannot resolve below it.
#[test]
fn rsa_resolves_above_the_marvin_patched_floor() {
    let root = repo_root();
    let lock_text =
        fs::read_to_string(root.join("Cargo.lock")).expect("the workspace Cargo.lock exists");
    let components = parse_cargo_lock(&lock_text).expect("the lockfile parses");
    let rsa = components
        .iter()
        .find(|component| component.name == "rsa")
        .expect("rsa is in the resolved dependency graph");
    let floor = (0, 10, 0);
    assert!(
        version_triple(&rsa.version) >= floor,
        "RUSTSEC-2023-0071 (CVE-2023-49092): rsa {} resolves below the \
         patched range `>= 0.10.0`",
        rsa.version
    );
    let manifest =
        fs::read_to_string(root.join("crates/hbr-sign/Cargo.toml")).expect("the manifest exists");
    let rsa_line = manifest
        .lines()
        .find(|line| line.trim_start().starts_with("rsa = "))
        .expect("hbr-sign declares the rsa dependency");
    assert!(
        rsa_line.contains("\"0.10\""),
        "hbr-sign pins the patched rsa series (>= 0.10.0) in its manifest, \
         read {rsa_line:?}"
    );
}

/// RUSTSEC-2026-0194 and RUSTSEC-2026-0195: "patched = [\">= 0.41.0\"]" —
/// the resolved `quick-xml` version in the workspace `Cargo.lock` is at
/// least 0.41.0, and the workspace manifest requires the patched minor so
/// a lockfile regeneration cannot resolve below it.
#[test]
fn quick_xml_resolves_above_the_patched_minor_floor() {
    let root = repo_root();
    let lock_text =
        fs::read_to_string(root.join("Cargo.lock")).expect("the workspace Cargo.lock exists");
    let components = parse_cargo_lock(&lock_text).expect("the lockfile parses");
    let quick_xml = components
        .iter()
        .find(|component| component.name == "quick-xml")
        .expect("quick-xml is in the resolved dependency graph");
    let floor = (0, 41, 0);
    assert!(
        version_triple(&quick_xml.version) >= floor,
        "RUSTSEC-2026-0194 / RUSTSEC-2026-0195: quick-xml {} resolves below \
         the patched range `>= 0.41.0`",
        quick_xml.version
    );
    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("the manifest exists");
    assert!(
        manifest.contains("quick-xml = \"0.41\""),
        "the workspace pins the patched quick-xml minor (>= 0.41.0) in its \
         dependency table"
    );
}
