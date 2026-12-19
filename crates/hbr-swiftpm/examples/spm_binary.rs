//! HM-50 demo (milestones/HM-50.md): the binary-target consumption lane
//! end-to-end over the §5.4 seam — the declared-checksum verification
//! with its typed refusal (A1), the CAS-cached fetch that is skipped on
//! the second resolve (A3), the `XCFramework` slice selection by
//! platform, arch and simulator variant (A2), and the package-traits
//! activation that enables and disables dependencies (A4) — every
//! refusal backed by the HBR registry. Zero real tools: the archive
//! rides a scripted `curl`, the extraction a scripted `unzip`, on Linux
//! and everywhere.
//!
//! Run with: `cargo run -p hbr-swiftpm --example spm_binary`

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_cas::CasStore;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    ArtifactLedger, ArtifactResolution, BinaryArtifact, PackageManifest, SliceDestination,
    TraitRequest, XcFramework, XcVariant, binary_artifact_digest, parse_manifest,
    resolve_binary_artifacts, resolve_trait_gated_dependencies,
};
use sha2::{Digest as ShaDigest, Sha256};

/// The remote artifact the demo fetches (a stored zip of the framework
/// layout; the declared checksum pins exactly these bytes).
const ARCHIVE: &[u8] = b"PK\x03\x04 demo archive: CartHost.xcframework, pinned by checksum";

/// The demo manifest: one remote binary target, one vendored framework,
/// two trait-gated dependencies, the SE-0450 trait set.
const MANIFEST: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "BinDemo",
    dependencies: [
        .package(url: "https://github.com/example/logging.git", from: "1.0.0", condition: .when(traits: ["Logging"])),
        .package(url: "https://github.com/example/cloudsync.git", from: "1.2.0", condition: .when(traits: ["Logging"]), traits: [.defaults, "FastPath"]),
        .package(url: "https://github.com/example/core.git", from: "3.0.0"),
    ],
    targets: [
        .binaryTarget(
            name: "CartHost",
            url: "https://example.com/CartHost.xcframework.zip",
            checksum: "<checksum>"
        ),
        .binaryTarget(name: "Vendored", path: "Vendor/Vendored.xcframework"),
    ],
    traits: [
        .default(enabledTraits: ["Logging"]),
        .trait(name: "Logging"),
        .trait(name: "Telephony", enabledTraits: ["Logging"]),
    ]
)
"#;

/// The extracted `XCFramework` layout (one device slice, one simulator
/// slice) the scripted `unzip` materializes.
const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>AvailableLibraries</key>
	<array>
		<dict>
			<key>LibraryIdentifier</key>
			<string>ios-arm64</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>ios</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key>
			<string>ios-arm64_x86_64-simulator</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
				<string>x86_64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>ios</string>
			<key>SupportedPlatformVariant</key>
			<string>simulator</string>
		</dict>
	</array>
	<key>CFBundlePackageType</key>
	<string>XFWK</string>
	<key>XCFrameworkFormatVersion</key>
	<string>1.0</string>
</dict>
</plist>
"#;

/// A per-demo scratch root (removed when the guard drops).
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-swiftpm-demo-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("scratch root");
        Scratch { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Writes a fixture file under `root`.
fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdirs");
    fs::write(&path, body).expect("write fixture file");
}

/// The SHA-256 hex the manifest declares (`SwiftPM`'s checksum recipe).
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The scripted seam: `curl` hands out the archive bytes, `unzip`
/// materializes the extracted layout inside the `.partial` staging
/// directory the code renames into the identity digest.
fn scripted_driver(checksum: &str) -> FakeDriver {
    let digest = binary_artifact_digest("https://example.com/CartHost.xcframework.zip", checksum);
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    unzip = unzip.creates(
        PathBuf::from(format!("{digest}.partial/Info.plist")),
        PLIST.as_bytes().to_vec(),
    );
    unzip = unzip.creates(
        PathBuf::from(format!(
            "{digest}.partial/ios-arm64_x86_64-simulator/CartHost.framework/CartHost"
        )),
        b"simulator slice bytes".to_vec(),
    );
    FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, ARCHIVE.to_vec(), Vec::new()),
        ),
        unzip,
    ])
}

/// The count of curl invocations recorded so far (the A3 evidence).
fn curl_count(driver: &FakeDriver) -> usize {
    driver
        .invocations()
        .iter()
        .filter(|request| request.argv.first().map(String::as_str) == Some("curl"))
        .count()
}

/// A1+A3: the cold pass fetches, verifies and caches; the warm pass
/// skips the network on the ledger hit.
fn demo_resolves(
    pkg: &Path,
    artifacts: &Path,
    cas: &CasStore,
    driver: &FakeDriver,
    manifest: &PackageManifest,
    raw_env: &BTreeMap<String, String>,
) -> ArtifactResolution {
    println!("-- resolve 1 (cold): the archive downloads, verifies, caches");
    let mut ledger = ArtifactLedger::new();
    let first =
        resolve_binary_artifacts(driver, pkg, raw_env, manifest, cas, artifacts, &mut ledger)
            .expect("the declared checksum matches the archive");
    for artifact in &first.artifacts {
        match artifact {
            BinaryArtifact::Verified {
                identity,
                url,
                checksum,
                fetched,
                artifact_dir,
                ..
            } => println!(
                "  {identity}: url {url} checksum {} fetched {fetched} cas-blob {}",
                &checksum[..8],
                artifact_dir
                    .file_name()
                    .map(|name| name.to_string_lossy())
                    .expect("named")
            ),
            BinaryArtifact::Path { identity, path } => println!(
                "  {identity}: vendored {}",
                path.strip_prefix(pkg).unwrap_or(path).display()
            ),
        }
    }

    println!();
    println!("-- resolve 2 (warm): the ledger record skips the network");
    let before = curl_count(driver);
    let warm =
        resolve_binary_artifacts(driver, pkg, raw_env, manifest, cas, artifacts, &mut ledger)
            .expect("the warm resolve skips the network");
    println!(
        "  curl invocations: {before} -> {} (A3: skipped on cache hit)",
        curl_count(driver)
    );
    for artifact in &warm.artifacts {
        if let BinaryArtifact::Verified {
            identity, fetched, ..
        } = artifact
        {
            println!("  {identity}: fetched {fetched}");
        }
    }
    first
}

/// A1's refusal half: a wrong declared checksum refuses typed and
/// nothing extracts.
fn demo_mismatch(
    pkg: &Path,
    artifacts: &Path,
    cas: &CasStore,
    driver: &FakeDriver,
    raw_env: &BTreeMap<String, String>,
) {
    println!();
    println!("-- A1: a wrong declared checksum refuses, nothing extracts");
    let wrong = MANIFEST.replace("<checksum>", &"0".repeat(64));
    let wrong_manifest = parse_manifest(&wrong).expect("parses");
    let error = resolve_binary_artifacts(
        driver,
        pkg,
        raw_env,
        &wrong_manifest,
        cas,
        artifacts,
        &mut ArtifactLedger::new(),
    )
    .expect_err("the checksum does not match");
    let diagnostic = error.diagnostic();
    println!("  {} — {}", diagnostic.code(), diagnostic.message());
    println!("  fix: {}", diagnostic.remediation());
}

/// A2: the slice selection matrix over the real extracted `Info.plist`.
fn demo_slices(artifact_dir: &Path) {
    println!();
    println!("-- A2: slice selection over the extracted framework");
    let framework = XcFramework::open(artifact_dir).expect("the extracted plist parses");
    for destination in [
        SliceDestination::new("ios", "arm64", None),
        SliceDestination::new("ios", "arm64", Some(XcVariant::Simulator)),
        SliceDestination::new("ios", "x86_64", Some(XcVariant::Simulator)),
    ] {
        let slice = framework
            .select_slice(&destination)
            .expect("the destination matches a slice");
        println!(
            "  {} on {} -> {}",
            destination.arch,
            destination
                .variant
                .map_or(destination.platform.clone(), |variant| format!(
                    "{}-{}",
                    destination.platform, variant
                )),
            slice.library_identifier
        );
    }
}

/// A4: the trait activation — defaults on, then the empty request.
fn demo_traits(manifest: &PackageManifest) {
    println!();
    println!("-- A4: traits enable and disable dependencies (SE-0450)");
    let activation = resolve_trait_gated_dependencies(manifest, &TraitRequest::Defaults)
        .expect("the trait graph is well-formed");
    println!("  active traits: {:?}", activation.active_traits);
    for dependency in &activation.enabled_dependencies {
        println!("  enabled: {}", dependency.identity);
    }
    for dependency in &activation.disabled_dependencies {
        println!(
            "  disabled: {} gated_by {:?}",
            dependency.identity, dependency.gated_by
        );
    }

    println!();
    println!("-- A4: the empty request disables everything, default included");
    let activation =
        resolve_trait_gated_dependencies(manifest, &TraitRequest::None).expect("well-formed");
    println!(
        "  active traits: {:?}; enabled {:?}",
        activation.active_traits,
        activation
            .enabled_dependencies
            .iter()
            .map(|dependency| dependency.identity.as_str())
            .collect::<Vec<_>>()
    );
}

fn main() {
    let scratch = Scratch::new("binary");
    let pkg = scratch.path("pkg");
    let artifacts = scratch.path("artifacts");
    fs::create_dir_all(&artifacts).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");

    let checksum = sha256_hex(ARCHIVE);
    let manifest_text = MANIFEST.replace("<checksum>", &checksum);
    let manifest = parse_manifest(&manifest_text).expect("the demo manifest parses");
    let driver = scripted_driver(&checksum);
    let cas = CasStore::open(&scratch.path("cache")).expect("cas opens");
    let raw_env: BTreeMap<String, String> = [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]
        .into_iter()
        .collect();

    println!("== HM-50: binary targets, XCFramework consumption, traits");
    println!();
    let first = demo_resolves(&pkg, &artifacts, &cas, &driver, &manifest, &raw_env);
    demo_mismatch(&pkg, &artifacts, &cas, &driver, &raw_env);
    let artifact_dir = first
        .artifacts
        .iter()
        .find_map(|artifact| match artifact {
            BinaryArtifact::Verified { artifact_dir, .. } => Some(artifact_dir.clone()),
            BinaryArtifact::Path { .. } => None,
        })
        .expect("the remote artifact extracted");
    demo_slices(&artifact_dir);
    demo_traits(&manifest);

    println!();
    println!(
        "registry: HBR-0517..HBR-0522 (append-only); CAS: hbr-cas content family; seam: ToolDriver"
    );
}
