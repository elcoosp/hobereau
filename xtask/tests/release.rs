//! HM-32 — Release engineering: signed, reproducible, attested artifacts
//! (`milestones/HM-32.md`). The acceptance pins are quoted verbatim in the
//! comments above the tests that encode them (ROADMAP section C.1 step 4,
//! ARCHITECTURE A.12 testing tiers).
//!
//! Round 1 pins the two seams that need no new Rust API: the tag-triggered
//! CI release workflow (A1) and the checksum-verifying installer (A3). The
//! `xtask::release` pipeline itself (matrix, checksums, SBOM, rebuild
//! verdict) is pinned in the same file once the module lands.

use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{RealDriver, ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{GoldenMode, golden_check_pretty_json, golden_check_str};
use sha2::{Digest, Sha256};
use xtask::release::{self, BuildSpec, RELEASE_TARGETS};

/// HM-32 A1, quoted verbatim:
/// "Release artifacts are built from a tag in CI, carry checksums and
/// provenance attestations, and a second build of the same tag yields
/// byte-identical Linux binaries."
const PIN_A1: &str = "Release artifacts are built from a tag in CI, carry \
checksums and provenance attestations, and a second build of the same tag \
yields byte-identical Linux binaries.";

/// HM-32 A3, quoted verbatim:
/// "install.sh verifies the checksum before installing (tampered artifact
/// test)."
const PIN_A3: &str = "install.sh verifies the checksum before installing \
(tampered artifact test).";

/// The repository root: this test lives at `xtask/tests/`, so the workspace
/// root is one level up from the crate manifest's parent (`xtask` sits at
/// the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A fresh scratch directory rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-hm32-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Spawns one argv slice through the `hbr-exec` [`RealDriver`] (HM-07 A1:
/// no process spawns outside the sanctioned seam). The child env is exactly
/// `PATH` — the installer script and its coreutils need nothing else.
fn spawn(argv: &[&str], cwd: &Path) -> ToolResponse {
    let env: std::collections::BTreeMap<String, String> =
        std::env::vars().filter(|(key, _)| key == "PATH").collect();
    let request = ToolRequest::new(argv, cwd, "hm32-install-sh").with_env(env);
    let driver = RealDriver::new();
    driver.run(&request).expect("install.sh spawns")
}

/// SHA-256 of a byte slice, hex-encoded lowercase.
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as FmtWrite;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The A1 CI-contract test: the release workflow is a tag build with
/// checksums, provenance attestations and a byte-identity check.
#[test]
fn a1_release_workflow_builds_from_a_tag_carries_checksums_and_provenance() {
    println!("pin: {PIN_A1}");
    let workflow_path = repo_root().join(".github/workflows/release.yml");
    let workflow = std::fs::read_to_string(&workflow_path)
        .expect("the HM-32 release workflow exists at .github/workflows/release.yml");

    // "built from a tag in CI": the workflow triggers on pushed `v*` tags.
    assert!(
        workflow.contains("tags:"),
        "release workflow must trigger on tags (pin: built from a tag in CI)"
    );

    // The scope matrix (HM-32 scope): macOS arm64/x86_64 and Linux
    // x86_64/aarch64, built `--locked` with `SOURCE_DATE_EPOCH` and
    // remapped paths.
    for triple in [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
    ] {
        assert!(
            workflow.contains(triple),
            "release matrix must build {triple} (HM-32 scope: build matrix)"
        );
    }
    assert!(
        workflow.contains("--locked"),
        "release builds must be --locked (HM-32 scope)"
    );
    assert!(
        workflow.contains("SOURCE_DATE_EPOCH"),
        "release builds must pin SOURCE_DATE_EPOCH (HM-32 scope)"
    );
    assert!(
        workflow.contains("remap-path-prefix"),
        "release builds must remap paths (HM-32 scope)"
    );

    // "carry checksums and provenance attestations": SHA256SUMS is written
    // over the staged artifacts and the build-provenance attestation action
    // runs on the release directory.
    assert!(
        workflow.contains("SHA256SUMS"),
        "release workflow must publish SHA256SUMS (pin: carry checksums)"
    );
    assert!(
        workflow.contains("attest-build-provenance"),
        "release workflow must attest build provenance (pin: provenance attestations)"
    );

    // "a second build of the same tag yields byte-identical Linux
    // binaries": a reproducibility job rebuilds the tag and compares
    // digests.
    assert!(
        workflow.contains("reproducib"),
        "release workflow must run a reproducibility check (pin: second build byte-identical)"
    );
    assert!(
        workflow.contains("rebuild-check"),
        "the reproducibility check drives the xtask rebuild-check pipeline"
    );
}

/// The A3 tampered-artifact test (the pin's own parenthetical):
/// `install.sh` refuses an artifact whose bytes do not match the
/// `SHA256SUMS` entry and installs nothing.
#[test]
fn a3_install_sh_refuses_a_tampered_artifact() {
    println!("pin: {PIN_A3}");
    let root = repo_root();
    let install_sh = root.join("install.sh");
    assert!(
        install_sh.exists(),
        "the HM-32 installer exists at install.sh"
    );

    let dist = scratch("tampered-dist");
    let destination = scratch("tampered-destination");
    let artifact = "hobereau-x86_64-unknown-linux-gnu";
    let tampered_bytes = b"hobereau tampered payload for the HM-32 A3 test";
    std::fs::write(dist.join(artifact), tampered_bytes).expect("tampered artifact fixture");
    // The checksum file claims a digest the artifact does not have.
    let claimed = sha256_hex(b"the bytes the artifact was supposed to carry");
    std::fs::write(dist.join("SHA256SUMS"), format!("{claimed}  {artifact}\n"))
        .expect("checksums fixture");

    let response = spawn(
        &[
            "sh",
            "install.sh",
            "--from",
            dist.to_str().expect("utf-8 scratch path"),
            "--destination",
            destination.to_str().expect("utf-8 scratch path"),
            "--artifact",
            artifact,
        ],
        &root,
    );
    let stderr = String::from_utf8_lossy(&response.stderr).to_string();
    assert_ne!(response.exit, 0, "a tampered artifact must fail: {stderr}");
    assert!(
        stderr.contains("checksum"),
        "the refusal names the checksum verification: {stderr}"
    );
    let installed = std::fs::read_dir(&destination).expect("destination readable");
    assert!(
        installed.count() == 0,
        "a tampered artifact is never installed (pin: verifies the checksum before installing)"
    );
}

/// The A3 positive path: with an honest artifact the installer verifies the
/// checksum and only then installs the binary into the destination.
#[test]
fn a3_install_sh_installs_after_verifying_the_checksum() {
    let root = repo_root();
    let dist = scratch("honest-dist");
    let destination = scratch("honest-destination");
    let artifact = "hobereau-x86_64-unknown-linux-gnu";
    let honest_bytes = b"hobereau honest payload for the HM-32 A3 positive path";
    std::fs::write(dist.join(artifact), honest_bytes).expect("artifact fixture");
    std::fs::write(
        dist.join("SHA256SUMS"),
        format!("{}  {artifact}\n", sha256_hex(honest_bytes)),
    )
    .expect("checksums fixture");

    let response = spawn(
        &[
            "sh",
            "install.sh",
            "--from",
            dist.to_str().expect("utf-8 scratch path"),
            "--destination",
            destination.to_str().expect("utf-8 scratch path"),
            "--artifact",
            artifact,
        ],
        &root,
    );
    let stderr = String::from_utf8_lossy(&response.stderr).to_string();
    assert_eq!(response.exit, 0, "an honest artifact installs: {stderr}");
    let installed = destination.join("hobereau");
    assert!(
        installed.exists(),
        "the binary lands at <destination>/hobereau"
    );
    let bytes = std::fs::read(&installed).expect("installed binary readable");
    assert_eq!(
        bytes, honest_bytes,
        "the installed bytes are the verified ones"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&installed)
            .expect("installed metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "the installed binary is executable");
    }
}

/// The release matrix (HM-32 scope) is pinned in code and mirrored by the
/// release workflow: `cargo xtask release` knows the four triples, and
/// `.github/workflows/release.yml` builds exactly those.
#[test]
fn release_matrix_pins_the_four_scope_targets() {
    let triples: Vec<&str> = RELEASE_TARGETS.iter().map(|target| target.triple).collect();
    assert_eq!(
        triples,
        vec![
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
        ],
        "the scope matrix: macOS arm64/x86_64 and Linux x86_64/aarch64"
    );
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/release.yml"))
        .expect("the release workflow exists");
    for triple in &triples {
        assert!(workflow.contains(triple), "the workflow builds {triple}");
    }
}

/// HM-32 A1, second clause, over the fake seam: "a second build of the same
/// tag yields byte-identical Linux binaries." The scripted runner leaves
/// the binary untouched between the builds (spawn 1 = build, spawn 2 =
/// clean, spawn 3 = second build) — the verdict is reproducible; a
/// tampered second build names the differing artifact.
#[test]
fn a1_second_build_of_the_same_tag_yields_byte_identical_binaries() {
    println!("pin: {PIN_A1}");
    let spec = BuildSpec {
        tag: String::from("v0.1.0"),
        source_date_epoch: 1_700_000_000,
        package: "hbr-cli",
        binary: "hobereau",
    };

    // Honest case: the two builds produce the same bytes.
    let root = scratch("rebuild-honest");
    let binary_path = root.join("target/release/hobereau");
    std::fs::create_dir_all(binary_path.parent().expect("target dir")).expect("target dir");
    std::fs::write(&binary_path, b"hobereau release bytes").expect("first build fixture");
    let mut runner = move |_request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        Ok(ToolResponse::plain(0, "", ""))
    };
    let verdict = release::rebuild_check(&root, &spec, &mut runner).expect("honest verdict");
    assert!(verdict.reproducible, "identical bytes are reproducible");
    assert_eq!(verdict.differing, Vec::<String>::new());
    assert_eq!(verdict.digests[0], verdict.digests[1]);

    // Tampered case: the second build carries different bytes — the
    // verdict names the artifact and reports false.
    let root = scratch("rebuild-tampered");
    let binary_path = root.join("target/release/hobereau");
    std::fs::create_dir_all(binary_path.parent().expect("target dir")).expect("target dir");
    std::fs::write(&binary_path, b"hobereau release bytes").expect("first build fixture");
    let mut spawns = 0u32;
    let mut runner = move |_request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        spawns += 1;
        if spawns == 3 {
            // Spawn 3 is the second `cargo build` of the double build.
            std::fs::write(&binary_path, b"tampered release bytes").expect("second build");
        }
        Ok(ToolResponse::plain(0, "", ""))
    };
    let verdict = release::rebuild_check(&root, &spec, &mut runner).expect("tampered verdict");
    assert!(!verdict.reproducible, "differing bytes are a regression");
    assert_eq!(verdict.differing, vec!["hobereau"]);
    assert_ne!(verdict.digests[0], verdict.digests[1]);
}

/// The `SHA256SUMS` manifest: sorted `<hex>  <name>` lines over the staged
/// artifacts, `sha256sum -c` compatible — the file `install.sh` verifies
/// against (A3) and the release publishes (A1 "carry checksums"). Golden
/// pinned (`HBR_UPDATE_GOLDENS=1` refreshes).
#[test]
fn checksums_manifest_is_sorted_sha256_lines() {
    let dist = scratch("checksums-golden");
    std::fs::write(dist.join("b.bin"), b"hobereau release payload B").expect("fixture");
    std::fs::write(dist.join("a.bin"), b"hobereau release payload A").expect("fixture");
    let text = release::write_checksums(&dist).expect("checksums written");
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm32_checksums_v1.txt");
    golden_check_str(&golden, &text).expect("the checksums golden");
}

/// The `CycloneDX` SBOM over a fixed `Cargo.lock` fixture: the document is
/// deterministic (no timestamp, no serial), names every lockfile package
/// with its `pkg:cargo` purl, and is golden-pinned.
#[test]
fn sbom_is_deterministic_cyclonedx_over_the_lockfile() {
    const LOCK_FIXTURE: &str = "version = 4\n\
\n\
[[package]]\n\
name = \"hbr-cli\"\n\
version = \"0.1.0\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
\n\
[[package]]\n\
name = \"serde\"\n\
version = \"1.0.228\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
checksum = \"1111111111111111111111111111111111111111111111111111111111111111\"\n";
    let components = release::parse_cargo_lock(LOCK_FIXTURE).expect("lock fixture parses");
    let sbom = release::cyclonedx_sbom(&components, "hobereau", "0.1.0");
    assert_eq!(sbom["bomFormat"], "CycloneDX");
    assert_eq!(sbom["specVersion"], "1.5");
    let rendered = sbom["components"].as_array().expect("components array");
    assert_eq!(rendered.len(), 2, "every lockfile package is a component");
    assert_eq!(rendered[0]["purl"], "pkg:cargo/hbr-cli@0.1.0");
    assert_eq!(rendered[1]["purl"], "pkg:cargo/serde@1.0.228");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm32_sbom_v1.json");
    golden_check_pretty_json(&golden, &sbom, GoldenMode::from_env()).expect("the SBOM golden");
}

/// The `cargo-binstall` metadata matches the release workflow's staged
/// archive names exactly (`hobereau-<target>.tar.gz` containing
/// `hobereau`) so `cargo binstall hobereau` resolves the GitHub release.
#[test]
fn binstall_metadata_matches_the_release_artifacts() {
    let manifest = std::fs::read_to_string(repo_root().join("crates/hbr-cli/Cargo.toml"))
        .expect("the hbr-cli manifest");
    let doc: toml::Value = toml::from_str(&manifest).expect("the manifest parses");
    let binstall = &doc["package"]["metadata"]["binstall"];
    let pkg_url = binstall["pkg-url"].as_str().expect("pkg-url present");
    assert!(
        pkg_url.ends_with("hobereau-{ target }.tar.gz"),
        "pkg-url names the workflow's archive: {pkg_url}"
    );
    assert_eq!(
        binstall["pkg-fmt"].as_str(),
        Some("tgz"),
        "the archive format"
    );
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/release.yml"))
        .expect("the release workflow exists");
    assert!(
        workflow.contains("hobereau-$TARGET.tar.gz"),
        "the workflow stages the archive the metadata resolves"
    );
}

/// The REAL A1 byte-identity check: the double release build of the host
/// binary through the `RealDriver` seam, with `SOURCE_DATE_EPOCH` pinned
/// to the checkout commit and paths remapped. T3-class (a full release
/// build run twice) — `#[ignore]` behind the `corpus` feature (A.12),
/// never a session gate; the release workflow's `reproducibility` job runs
/// the same `rebuild_check` pipeline on tags.
#[cfg(feature = "corpus")]
#[ignore = "T3-class: a full release build run twice (A.12, never a session gate); the release workflow runs it on tags"]
#[test]
fn real_rebuild_check_of_the_host_binary_is_byte_identical() {
    let root = repo_root();
    let driver = RealDriver::new();
    let mut runner = |request: &ToolRequest| driver.run(request);
    let epoch = release::commit_epoch(&root, &mut runner).expect("the commit epoch");
    let spec = BuildSpec {
        tag: String::from("local"),
        source_date_epoch: epoch,
        package: "hbr-cli",
        binary: "hobereau",
    };
    let verdict = release::rebuild_check(&root, &spec, &mut runner).expect("the double build");
    assert!(
        verdict.reproducible,
        "the second build must be byte-identical: digests {:?}, differing {:?}",
        verdict.digests, verdict.differing
    );
}
