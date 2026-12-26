//! The pkg-build demo (HM-86): builds a fixture payload tree in a
//! scratch directory, assembles the flat .pkg (`PackageInfo` XML, gzip
//! cpio payload, mkbom-shaped Bom, SHA-256-checksummed xar), then loads
//! the in-repo test PKCS#12 identity (a file — no Keychain), signs the
//! package through the `hbr-sign` CMS seam and verifies the signature
//! closed-loop. Everything runs on every host: the crypto is pure Rust
//! and the payload tree is synthesized — the `pkgutil --check-signature`
//! and `installer` acceptance is the macOS T3 lane (HM-86 A2).
//!
//! Run: `cargo run -p hbr-dist --example pkg_build`

use std::path::PathBuf;

use hbr_dist::{
    PkgSpec, build_pkg, read_pkg_bom, read_pkg_members, sign_pkg, verify_pkg_signature,
};

fn main() {
    // The scratch root: a deterministic fixture tree, the payload the
    // pins ride (an executable, a private file, a nested directory and
    // a symlink).
    let root = std::env::temp_dir().join(format!("hbr-dist-pkg-build-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let payload = root.join("payload");
    std::fs::create_dir_all(payload.join("bin")).expect("the bin dir");
    std::fs::create_dir_all(payload.join("etc")).expect("the etc dir");
    std::fs::write(payload.join("bin/run"), b"#!/bin/sh\necho carrot\n").expect("the exe");
    std::fs::write(payload.join("etc/carrot.txt"), b"carrot\n").expect("the resource");
    std::os::unix::fs::symlink("bin/run", payload.join("link")).expect("the link");

    let spec = PkgSpec {
        identifier: "dev.elcoosp.hobereau.demo".to_owned(),
        version: "1.2.3".to_owned(),
        title: "Hobereau Demo".to_owned(),
    };
    let pkg: PathBuf = root.join("demo.pkg");
    let layout = build_pkg(&spec, &payload, &pkg).expect("the pkg builds");
    println!("wrote {}", pkg.display());
    println!("members: {:?}", layout.members);
    println!("toc: {:?}", read_pkg_members(&pkg).expect("the TOC parses"));
    for record in read_pkg_bom(&pkg).expect("the Bom parses back") {
        println!(
            "bom: {} mode={:o} kind={:?}{}",
            record.path,
            record.mode,
            record.kind,
            record
                .link_target
                .as_ref()
                .map_or(String::new(), |target| format!(" -> {target}"))
        );
    }

    // The file identity: the openssl-produced PKCS#12 the HM-80 pins
    // ride (a throwaway test CA; the password is the fixture's).
    let container = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../hbr-sign/tests/fixtures/hm80/identity.p12");
    let container = std::fs::read(&container).expect("the PKCS#12 fixture is present");
    let identity = hbr_sign::CodeSignIdentity::from_pkcs12(&container, "hbr-test-pass")
        .expect("the file identity loads");
    let signature = sign_pkg(&pkg, &identity, 1_767_225_600).expect("the pkg signs");
    println!(
        "signed: cms {} bytes, {} certificates",
        signature.cms_len, signature.cert_count
    );
    let verification = verify_pkg_signature(&pkg).expect("the verification runs");
    println!(
        "verified: signature={} digest={} chain={}",
        verification.signature_valid, verification.digest_matched, verification.chain_verified
    );
    let _ = std::fs::remove_dir_all(&root);
}
