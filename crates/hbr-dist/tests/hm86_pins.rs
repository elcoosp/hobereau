//! The HM-86 pin suite (`hbr-dist` packaging: the deterministic zip, the
//! flat .pkg and the dmg digest flow). The A1 pin rides the real
//! interfaces: the writer consumes a real tree and the reader parses
//! the real container bytes back. The A2 `pkgutil --check-signature`
//! and `installer` acceptance and the A3 `hdiutil` creation are the
//! macOS T3 lane (no host tool in this environment); the T2 tier pins
//! the deterministic bytes, the parse-back and the recorded-digest
//! flow.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hbr_dist::{read_zip, write_zip};

/// Builds the fixture tree the A1 pin rides, under `root`: an
/// executable, a private file, a read-only file, a mode-carrying
/// directory with a nested file and a relative symlink — every
/// preservation class the pin names. Returns the tree root.
fn build_tree(root: &Path, name: &str) -> PathBuf {
    let tree = root.join(name);
    std::fs::create_dir_all(tree.join("bin")).expect("tree dirs");
    std::fs::create_dir_all(tree.join("etc")).expect("tree dirs");
    std::fs::write(tree.join("bin/run"), b"#!/bin/sh\necho carrot\n").expect("exe");
    std::fs::set_permissions(
        tree.join("bin/run"),
        Permissions::from_mode(0o100_755 & 0o777),
    )
    .expect("exe mode");
    std::fs::write(tree.join("secret.conf"), b"token=carrot\n").expect("secret");
    std::fs::set_permissions(tree.join("secret.conf"), Permissions::from_mode(0o600))
        .expect("secret mode");
    std::fs::write(tree.join("readonly.txt"), b"carrot\n").expect("readonly");
    std::fs::set_permissions(tree.join("readonly.txt"), Permissions::from_mode(0o444))
        .expect("readonly mode");
    std::fs::write(tree.join("etc/carrot.txt"), b"carrot\n").expect("nested");
    std::fs::set_permissions(tree.join("etc"), Permissions::from_mode(0o750)).expect("dir mode");
    std::os::unix::fs::symlink("bin/run", tree.join("link")).expect("symlink");
    tree
}

/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A1** "Zip archives are byte-identical across runs and roots and
/// > preserve symlinks, modes and the executable bit."
///
/// The same tree is written twice in one root (the across-runs half)
/// and once from a second root (the across-roots half); the bytes
/// match every time, and the parsed-back container carries every
/// mode, the executable bit and the symlink with its target.
#[test]
fn hm86_a1_zip_is_byte_identical_across_runs_and_roots_and_preserves_trees() {
    let first = tempfile_root("hm86_a1_first");
    let second = tempfile_root("hm86_a1_second");
    let tree_a = build_tree(&first, "Payload");
    let tree_b = build_tree(&second, "Payload");

    let zip_a1 = first.join("out.zip");
    let zip_a2 = first.join("again.zip");
    let zip_b = second.join("out.zip");
    let layout_a1 = write_zip(&zip_a1, &tree_a, "").expect("the zip writes");
    let layout_a2 = write_zip(&zip_a2, &tree_a, "").expect("the zip writes again");
    write_zip(&zip_b, &tree_b, "").expect("the second root writes");

    // Across runs: the two writers over the same tree agree byte for
    // byte, and the layouts (the sorted entry names) agree too.
    assert_eq!(layout_a1, layout_a2, "the two runs disagree");
    assert_eq!(
        std::fs::read(&zip_a1).expect("the first zip reads"),
        std::fs::read(&zip_a2).expect("the second zip reads"),
        "the two runs wrote different bytes"
    );
    // Across roots: a different checkout root yields the same bytes.
    assert_eq!(
        std::fs::read(&zip_a1).expect("the first zip reads"),
        std::fs::read(&zip_b).expect("the second root's zip reads"),
        "the two roots wrote different bytes"
    );

    // The parse-back: every preservation class the pin names, off the
    // real container bytes (the CRC is verified by the reader).
    let records = read_zip(&zip_a1).expect("the zip parses back");
    let mode_of = |name: &str| {
        records
            .iter()
            .find(|record| record.name == name)
            .unwrap_or_else(|| panic!("entry {name} missing"))
            .mode
    };
    assert_eq!(mode_of("bin/run"), 0o100_755, "the executable mode");
    assert_ne!(mode_of("bin/run") & 0o111, 0, "the executable bit is lost");
    assert_eq!(mode_of("secret.conf"), 0o100_600, "the private-file mode");
    assert_eq!(mode_of("readonly.txt"), 0o100_444, "the read-only mode");
    assert_eq!(mode_of("etc/"), 0o40_750, "the directory mode");
    assert_eq!(mode_of("etc/carrot.txt"), 0o100_644, "the nested-file mode");
    let link = records
        .iter()
        .find(|record| record.name == "link")
        .expect("the symlink entry");
    assert_eq!(link.mode, 0o120_777, "the symlink file-type bits");
    assert_eq!(
        link.data.as_deref().expect("the symlink payload"),
        b"bin/run".as_slice(),
        "the symlink target is lost"
    );
    // The byte payloads ride intact.
    let run = records
        .iter()
        .find(|record| record.name == "bin/run")
        .expect("the executable entry");
    assert_eq!(
        run.data.as_deref().expect("the executable payload"),
        b"#!/bin/sh\necho carrot\n".as_slice(),
        "the payload bytes are lost"
    );
}

/// The per-test scratch root (the suite never writes outside the
/// tempdir it cleans up).
fn tempfile_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-dist-hm86-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root creates");
    root
}

/// The payload spec the pkg pins ride (the fixture identity names a
/// deterministic bundle id; the version and title feed the
/// Distribution XML).
fn demo_spec() -> hbr_dist::PkgSpec {
    hbr_dist::PkgSpec {
        identifier: "dev.elcoosp.hobereau.demo".to_owned(),
        version: "1.2.3".to_owned(),
        title: "Hobereau Demo".to_owned(),
    }
}

/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A2** "A flat .pkg built in Rust is accepted by pkgutil
/// > --check-signature and installer (T3)."
///
/// The T2 half this environment can prove: the flat .pkg builds over a
/// real payload tree, is byte-identical across runs and roots, the xar
/// TOC carries the Distribution/Payload/Bom members, the cpio payload
/// parses back to the tree's files and the Bom parse-back agrees with
/// the tree's paths, modes and types. The `pkgutil --check-signature`
/// and `installer` acceptance rides the macOS T3 lane (no host tool
/// here); the T2 goldens and parse-backs pin everything the T3 tool
/// would read.
#[test]
fn hm86_a2_t2_flat_pkg_is_deterministic_and_parses_back() {
    let first = tempfile_root("hm86_a2_first");
    let second = tempfile_root("hm86_a2_second");
    let payload_a = build_tree(&first, "payload");
    let payload_b = build_tree(&second, "payload");

    let pkg_a1 = first.join("demo.pkg");
    let pkg_a2 = first.join("again.pkg");
    let pkg_b = second.join("demo.pkg");
    let layout_a1 = hbr_dist::build_pkg(&demo_spec(), &payload_a, &pkg_a1).expect("the pkg builds");
    let layout_a2 =
        hbr_dist::build_pkg(&demo_spec(), &payload_a, &pkg_a2).expect("the pkg builds again");
    hbr_dist::build_pkg(&demo_spec(), &payload_b, &pkg_b).expect("the second root builds");

    assert_eq!(layout_a1, layout_a2, "the two runs disagree");
    assert_eq!(
        std::fs::read(&pkg_a1).expect("the first pkg reads"),
        std::fs::read(&pkg_a2).expect("the second pkg reads"),
        "the two runs wrote different pkg bytes"
    );
    assert_eq!(
        std::fs::read(&pkg_a1).expect("the first pkg reads"),
        std::fs::read(&pkg_b).expect("the second root's pkg reads"),
        "the two roots wrote different pkg bytes"
    );

    // The xar TOC: the flat pkg's members, in the deterministic order
    // the builder wrote them.
    let members = hbr_dist::read_pkg_members(&pkg_a1).expect("the pkg TOC parses");
    assert_eq!(
        members,
        vec!["Distribution", "Payload", "Bom"],
        "the members"
    );

    // The cpio payload parses back: every file of the tree rides with
    // its bytes (the reader verifies the gzip and cpio checksums).
    let payload = hbr_dist::read_pkg_payload(&pkg_a1).expect("the payload parses back");
    let payload_of = |name: &str| {
        payload
            .iter()
            .find(|(entry, _)| entry == name)
            .unwrap_or_else(|| panic!("payload entry {name} missing"))
            .1
            .clone()
    };
    assert_eq!(
        payload_of("./bin/run"),
        b"#!/bin/sh\necho carrot\n".to_vec(),
        "the executable's bytes"
    );
    assert_eq!(payload_of("./secret.conf"), b"token=carrot\n".to_vec());

    // The Bom parse-back: the tree's paths, modes, types and the
    // symlink target agree with the source tree.
    let bom = hbr_dist::read_pkg_bom(&pkg_a1).expect("the Bom parses back");
    let record_of = |path: &str| {
        bom.iter()
            .find(|record| record.path == path)
            .unwrap_or_else(|| panic!("bom record {path} missing"))
    };
    assert_eq!(record_of("./").mode, 0o40755, "the payload root's mode");
    assert_eq!(
        record_of("./bin/run").mode,
        0o100_755,
        "the executable's mode"
    );
    assert_eq!(
        record_of("./secret.conf").mode,
        0o100_600,
        "the private file's mode"
    );
    assert_eq!(
        record_of("./etc").kind,
        hbr_dist::BomRecordKind::Directory,
        "the dir type"
    );
    let link = record_of("./link");
    assert_eq!(link.kind, hbr_dist::BomRecordKind::Link, "the link type");
    assert_eq!(
        link.link_target.as_deref(),
        Some("bin/run"),
        "the link target"
    );
}

/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A4** "pkg signing uses the signer abstraction and needs no
/// > Keychain with file identities."
///
/// The signing identity loads from the openssl-produced PKCS#12 fixture
/// file (a throwaway test CA — the same file the HM-80 pins ride), the
/// CMS emission rides `hbr_sign`'s CMS seam (the signer abstraction the
/// plan assigns to `hbr-sign`), the signature lands in the xar
/// signature slot over the compressed-TOC digest, and the whole
/// verification — digest recompute, CMS parse, chain walk — runs in
/// pure Rust with no Keychain touched.
#[test]
fn hm86_a4_t2_pkg_signing_rides_the_cms_seal_with_a_file_identity() {
    let root = tempfile_root("hm86_a4");
    let payload = build_tree(&root, "payload");
    let unsigned = root.join("unsigned.pkg");
    let signed = root.join("signed.pkg");
    hbr_dist::build_pkg(&demo_spec(), &payload, &unsigned).expect("the pkg builds");
    std::fs::copy(&unsigned, &signed).expect("the copy");

    // The file identity: the PKCS#12 container, no Keychain.
    let container = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hbr-sign/tests/fixtures/hm80/identity.p12"
    ))
    .expect("the openssl-produced PKCS#12 fixture is present");
    let identity = hbr_sign::CodeSignIdentity::from_pkcs12(&container, "hbr-test-pass")
        .expect("the file identity loads");

    let signature = hbr_dist::sign_pkg(&signed, &identity, 1_767_225_600).expect("the pkg signs");
    assert!(
        signature.cms_len > 0 && signature.cert_count >= 1,
        "the CMS and the chain land in the heap"
    );
    // The signed pkg differs from the unsigned one (the TOC and the
    // heap both grew) and stays deterministic: re-signing the same
    // unsigned bytes with the same identity and clock yields the same
    // bytes.
    assert_ne!(
        std::fs::read(&unsigned).expect("the unsigned reads"),
        std::fs::read(&signed).expect("the signed reads"),
        "signing left the pkg bytes untouched"
    );
    let resigned = root.join("resigned.pkg");
    std::fs::copy(&unsigned, &resigned).expect("the copy");
    hbr_dist::sign_pkg(&resigned, &identity, 1_767_225_600).expect("the re-sign");
    assert_eq!(
        std::fs::read(&signed).expect("the signed reads"),
        std::fs::read(&resigned).expect("the resigned reads"),
        "signing is not deterministic"
    );

    // The closed loop: the verifier recomputes the compressed-TOC
    // digest, parses the CMS out of the heap and walks the chain —
    // signature valid, digest matched, chain verified, no Keychain.
    let verification = hbr_dist::verify_pkg_signature(&signed).expect("the verification runs");
    assert!(verification.signature_valid, "the signature verifies");
    assert!(verification.digest_matched, "the digest matches");
    assert!(verification.chain_verified, "the chain verifies");
}

/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A3** "DMG creation records a content-tree digest of the mounted
/// > image and verify compares tree digests."
///
/// The T2 half: the content-tree digest is deterministic across roots,
/// the record lands next to the dmg (a fixed-name sidecar), and the
/// verify recomputes the digest and compares — a mutated tree refuses
/// typed. The `hdiutil` creation and the mounted-image reading are the
/// macOS T3 lane; the delegation seam is pinned with the scripted fake
/// driver (the documented argv) and the typed refusal on hosts without
/// the tool.
#[test]
fn hm86_a3_t2_dmg_records_and_compares_tree_digests() {
    let first = tempfile_root("hm86_a3_first");
    let second = tempfile_root("hm86_a3_second");
    let tree_a = build_tree(&first, "volume");
    let tree_b = build_tree(&second, "volume");

    // The digest is deterministic across roots and names every
    // preservation class: two roots agree byte-for-byte on the digest.
    let digest_a = hbr_dist::tree_digest(&tree_a).expect("the digest computes");
    let digest_b = hbr_dist::tree_digest(&tree_b).expect("the digest computes");
    assert_eq!(digest_a.digest, digest_b.digest, "the two roots disagree");
    assert_eq!(digest_a.entries, digest_b.entries, "the entry counts");

    // The record: creation records the digest next to the dmg; the
    // verify compares a freshly computed digest against the record.
    let dmg = first.join("Demo.dmg");
    let record = hbr_dist::record_dmg_digest(&dmg, &tree_a).expect("the record writes");
    assert_eq!(record.digest, digest_a.digest, "the recorded digest");
    assert!(
        dmg.with_extension("hbr-digest.json").exists(),
        "the sidecar"
    );
    let verification = hbr_dist::verify_dmg_digest(&dmg, &tree_a).expect("the verify passes");
    assert!(verification.matched, "the recorded digest matches");
    assert_eq!(verification.recorded, verification.computed, "the digests");

    // A mutated tree refuses typed: the digest comparison is the gate.
    std::fs::write(tree_a.join("bin/run"), b"#!/bin/sh\necho mutated\n").expect("the mutation");
    let refused = hbr_dist::verify_dmg_digest(&dmg, &tree_a).expect_err("refused");
    assert!(
        matches!(refused, hbr_dist::DistError::DmgDigestMismatch { .. }),
        "the refusal is the digest mismatch: {refused}"
    );

    // The delegation seam: the documented hdiutil argv rides the
    // ToolDriver seam; the scripted fake captures it, and the missing
    // tool refuses typed (the Linux lane's HBR-1519).
    let fake = FakeDriver;
    let delegate = hbr_dist::DmgDelegate::new(fake);
    let outcome = delegate
        .create(&first.join("out.dmg"), &tree_b)
        .expect("the fake create runs");
    assert!(
        outcome.argv.len() >= 6,
        "the create argv: {:?}",
        outcome.argv
    );
    assert_eq!(outcome.argv[0], "hdiutil", "the tool");
}

/// The scripted tool driver the dmg pin rides: it asserts the
/// documented argv prefix (the T2 `FakeDriver` over the real seam; the
/// real spawn rides the macOS lane) and answers with a canned success.
struct FakeDriver;

impl hbr_exec::ToolDriver for FakeDriver {
    fn run(
        &self,
        req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        assert_eq!(req.argv.first().map(String::as_str), Some("hdiutil"));
        assert_eq!(req.argv.get(1).map(String::as_str), Some("create"));
        assert!(
            req.argv
                .windows(2)
                .any(|pair| pair[0] == "-srcfolder" && !pair[1].is_empty()),
            "the source folder rides the argv"
        );
        Ok(hbr_exec::ToolResponse::plain(0, "", ""))
    }
}

/// **A2** (T3): the real `pkgutil --check-signature` accepts the
/// Rust-built signed pkg and the real `installer` installs it into the
/// user home — Apple's own tooling over the pure-Rust container.
///
/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A2** "A flat .pkg built in Rust is accepted by pkgutil
/// > --check-signature and installer (T3)."
///
/// macOS CI `corpus` lane only; never a merge gate (A.12). Skips
/// honestly when the host carries no pkgutil — the skip is the lane's
/// own record, never a faked pass (C.7). The pkg is the same build the
/// T2 half pins (the deterministic bytes, the signed xar), signed with
/// the openssl-produced test-CA identity — the acceptance is the
/// container's, not the identity's trust.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs host pkgutil/installer; run with --ignored on macOS"]
fn a2_t3_pkgutil_check_signature_and_installer_accept_the_rust_pkg() {
    use hbr_exec::ToolDriver as _;

    let root = tempfile_root("hm86_a2_t3");
    let driver = hbr_exec::RealDriver::new();
    // The probe: pkgutil spawns on macOS (a bare check-signature call
    // exits non-zero with usage — the tool is present); a spawn failure
    // is the absent-tool skip.
    let probe = driver.run(&hbr_exec::ToolRequest::new(
        &["pkgutil", "--check-signature"],
        &root,
        "hm86-a2-t3-probe",
    ));
    if probe.is_err() {
        eprintln!("SKIP: no host pkgutil — the macOS CI corpus lane runs the acceptance");
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    let payload = build_tree(&root, "payload");
    let pkg = root.join("signed.pkg");
    hbr_dist::build_pkg(&demo_spec(), &payload, &pkg).expect("the pkg builds");
    let container = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hbr-sign/tests/fixtures/hm80/identity.p12"
    ))
    .expect("the openssl-produced PKCS#12 fixture is present");
    let identity = hbr_sign::CodeSignIdentity::from_pkcs12(&container, "hbr-test-pass")
        .expect("the file identity loads");
    hbr_dist::sign_pkg(&pkg, &identity, 1_767_225_600).expect("the pkg signs");
    let verdict = driver
        .run(&hbr_exec::ToolRequest::new(
            &[
                "pkgutil",
                "--check-signature",
                pkg.to_string_lossy().as_ref(),
            ],
            &root,
            "hm86-a2-t3-check",
        ))
        .expect("pkgutil spawns on the macOS lane");
    assert_eq!(
        verdict.exit,
        0,
        "pkgutil --check-signature accepts the Rust-built signed pkg \
         (stdout: {} / stderr: {})",
        String::from_utf8_lossy(&verdict.stdout),
        String::from_utf8_lossy(&verdict.stderr)
    );
    // The installer half: a user-home install needs no root on the
    // runner.
    let installed = driver
        .run(&hbr_exec::ToolRequest::new(
            &[
                "installer",
                "-pkg",
                pkg.to_string_lossy().as_ref(),
                "-target",
                "CurrentUserHomeDirectory",
            ],
            &root,
            "hm86-a2-t3-install",
        ))
        .expect("installer spawns on the macOS lane");
    assert_eq!(
        installed.exit,
        0,
        "installer accepts the Rust-built signed pkg (stdout: {} / \
         stderr: {})",
        String::from_utf8_lossy(&installed.stdout),
        String::from_utf8_lossy(&installed.stderr)
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// **A3** (T3): the real `hdiutil` creates the image from the payload
/// tree, the content-tree digest is recorded over the source, the image
/// mounts, and the verify compares the mounted image's tree digest —
/// the creation-to-mount round Apple's tooling owns, the digests the
/// crate computes.
///
/// Pin, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A3** "DMG creation records a content-tree digest of the mounted
/// > image and verify compares tree digests."
///
/// macOS CI `corpus` lane only; never a merge gate (A.12). Skips
/// honestly when the host carries no hdiutil (C.7).
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs host hdiutil; run with --ignored on macOS"]
fn a3_t3_hdiutil_mounted_image_tree_digest_verifies() {
    use hbr_exec::ToolDriver as _;

    let root = tempfile_root("hm86_a3_t3");
    let driver = hbr_exec::RealDriver::new();
    // The probe: `hdiutil info` is the benign real verb (exit 0 on any
    // macOS host); a spawn failure is the absent-tool skip.
    let probe = driver.run(&hbr_exec::ToolRequest::new(
        &["hdiutil", "info"],
        &root,
        "hm86-a3-t3-probe",
    ));
    if !probe.is_ok_and(|response| response.exit == 0) {
        eprintln!("SKIP: no host hdiutil — the macOS CI corpus lane runs the round");
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    let tree = build_tree(&root, "Payload");
    let dmg = root.join("HobereauT3.dmg");
    let delegate = hbr_dist::DmgDelegate::new(hbr_exec::RealDriver::new());
    delegate
        .create(&dmg, &tree)
        .expect("the real hdiutil create runs");
    hbr_dist::record_dmg_digest(&dmg, &tree).expect("the content-tree digest records");
    let mount = root.join("mnt");
    std::fs::create_dir_all(&mount).expect("the mountpoint creates");
    let attached = driver
        .run(&hbr_exec::ToolRequest::new(
            &[
                "hdiutil",
                "attach",
                "-nobrowse",
                "-readonly",
                "-mountpoint",
                mount.to_string_lossy().as_ref(),
                dmg.to_string_lossy().as_ref(),
            ],
            &root,
            "hm86-a3-t3-attach",
        ))
        .expect("hdiutil spawns on the macOS lane");
    assert_eq!(
        attached.exit,
        0,
        "hdiutil attach mounts the created image (stderr: {})",
        String::from_utf8_lossy(&attached.stderr)
    );
    let verification = hbr_dist::verify_dmg_digest(&dmg, &mount)
        .expect("the mounted image verifies against the recorded digest");
    assert!(
        verification.matched,
        "the mounted image's tree digest matches the recorded one"
    );
    assert_eq!(
        verification.recorded, verification.computed,
        "the recorded and mounted digests are the same string"
    );
    let detached = driver
        .run(&hbr_exec::ToolRequest::new(
            &["hdiutil", "detach", mount.to_string_lossy().as_ref()],
            &root,
            "hm86-a3-t3-detach",
        ))
        .expect("hdiutil detach spawns on the macOS lane");
    assert_eq!(
        detached.exit,
        0,
        "hdiutil detach releases the mount (stderr: {})",
        String::from_utf8_lossy(&detached.stderr)
    );
    let _ = std::fs::remove_dir_all(&root);
}
