//! HM-50 pin contract tests (`SwiftPM` IV: binary targets, `XCFramework`
//! consumption, traits). Every acceptance pin from `milestones/HM-50.md`
//! is quoted verbatim above the test that encodes it (§10 testing tiers).
//! The network edge is the real `curl` argv driven through the
//! [`ToolDriver`] seam and scripted by the `FakeDriver` (the T2 tier:
//! real files on disk, zero real tool invocations); the CAS is the real
//! [`hbr_cas::CasStore`] over a scratch root.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::CasStore;
use hbr_diag::Code;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{
    ArtifactLedger, BinaryArtifact, PackageManifest, SliceDestination, TraitDecl, TraitRequest,
    XcFramework, XcVariant, binary_artifact_digest, parse_manifest, resolve_binary_artifacts,
    resolve_trait_gated_dependencies,
};
use sha2::{Digest as ShaDigest, Sha256};

/// The golden render sink (`format_push_string` wants `fmt::Write`).
use std::fmt::Write as _;

/// The SHA-256 hex of `bytes` (the declared-checksum recipe, `SwiftPM`'s
/// SHA-256 over the archive bytes).
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Writes a fixture file under `root`, creating parent directories.
fn write(root: &Path, rel: &str, body: &str) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdirs");
    fs::write(&path, body).expect("write fixture file");
    path
}

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-swiftpm-hm50-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The raw environment map the resolver scrubs (the A.6 shape).
fn raw_env() -> BTreeMap<String, String> {
    [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]
        .into_iter()
        .collect()
}

/// The A1 fixture: one remote binary target whose archive is the stored
/// zip below, plus one vendored framework.
const ARTIFACT_ZIP: &[u8] = b"PK\x03\x04 fixture archive bytes (the checksum pins these)";

/// The demo manifest for the binary lane (parsed by the REAL parser).
fn binary_manifest(declared: &str) -> PackageManifest {
    let text = format!(
        r#"// swift-tools-version:5.9
let package = Package(
    name: "BinPkg",
    targets: [
        .binaryTarget(
            name: "CartHost",
            url: "https://example.com/CartHost.xcframework.zip",
            checksum: "{declared}"
        ),
        .binaryTarget(name: "Vendored", path: "Vendor/Vendored.xcframework"),
    ]
)
"#
    );
    parse_manifest(&text).expect("the binary manifest parses")
}

/// Scripts the fake `curl` (the archive bytes ride stdout) and `unzip`
/// (the extraction writes the xcframework layout relative to its cwd).
fn binary_driver(zip: &[u8], extracted: &[(PathBuf, Vec<u8>)]) -> FakeDriver {
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    for (relative, bytes) in extracted {
        unzip = unzip.creates(relative.clone(), bytes.clone());
    }
    FakeDriver::new(vec![
        ScriptStep::new(&["curl"], ToolResponse::plain(0, zip.to_vec(), Vec::new())),
        unzip,
    ])
}

/// A real `XCFramework` `Info.plist`: the `AvailableLibraries` array in the
/// documented plist shape.
const XCFRAMEWORK_PLIST_TEMPLATE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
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
		<dict>
			<key>LibraryIdentifier</key>
			<string>macos-arm64</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>macos</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key>
			<string>ios-arm64_x86_64-maccatalyst</string>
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
			<string>maccatalyst</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key>
			<string>watchos-arm64</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>watchos</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key>
			<string>watchos-arm64_i386-simulator</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedPlatform</key>
			<string>watchos</string>
			<key>SupportedPlatformVariant</key>
			<string>simulator</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key>
			<string>tvos-arm64</string>
			<key>LibraryPath</key>
			<string>CartHost.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>tvos</string>
		</dict>
	</array>
	<key>CFBundlePackageType</key>
	<string>XFWK</string>
	<key>XCFrameworkFormatVersion</key>
	<string>1.0</string>
</dict>
</plist>
"#;

/// The demo traits manifest (A4): one default trait, one composed trait,
/// two trait-gated dependencies and one unconditional.
const TRAITS_MANIFEST: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "TraitPkg",
    dependencies: [
        .package(url: "https://github.com/example/logging.git", from: "1.0.0", condition: .when(traits: ["Logging"])),
        .package(url: "https://github.com/example/telephony.git", from: "2.0.0", condition: .when(traits: ["Telephony"])),
        .package(url: "https://github.com/example/cloudsync.git", from: "1.2.0", condition: .when(traits: ["Logging"]), traits: [.defaults, "FastPath"]),
        .package(url: "https://github.com/example/core.git", from: "3.0.0"),
    ],
    targets: [
        .target(name: "TraitHost", dependencies: ["Core"]),
    ],
    traits: [
        .default(enabledTraits: ["Logging"]),
        .trait(name: "Logging"),
        .trait(name: "Telephony", enabledTraits: ["Logging"]),
    ]
)
"#;

// ---------------------------------------------------------------------------
// A1 — "A binary target download is verified against its declared checksum
// before use; mismatch is a typed diagnostic and nothing is extracted."
// ---------------------------------------------------------------------------

/// A1: the mismatch refuses with the typed diagnostic and nothing is
/// extracted (no artifact directory, no CAS blob, empty ledger).
#[test]
fn a1_checksum_mismatch_refuses_and_extracts_nothing() {
    let guard = FixtureGuard::new("a1-mismatch");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(b"the checksum declared in Package.swift");
    let manifest = binary_manifest(&declared);
    let driver = binary_driver(ARTIFACT_ZIP, &[]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let error = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect_err("the declared checksum does not match the archive");

    assert!(
        matches!(
            error,
            hbr_swiftpm::SwiftpmError::BinaryChecksumMismatch { .. }
        ),
        "the mismatch is the typed diagnostic: {error:?}"
    );
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0517").expect("registered"),
        "the registry code is HBR-0517"
    );
    let message = error.diagnostic().message().to_owned();
    assert!(
        message.contains(&declared),
        "the message names the declared checksum: {message}"
    );
    assert!(
        message.contains(&sha256_hex(ARTIFACT_ZIP)),
        "the message names the observed checksum: {message}"
    );
    // Nothing was extracted: the artifacts root holds no directories and
    // the CAS holds no blob.
    let extracted: Vec<_> = fs::read_dir(guard.path("artifacts"))
        .expect("artifacts root")
        .collect();
    assert!(
        extracted.is_empty(),
        "nothing is extracted on mismatch: {extracted:?}"
    );
    assert_eq!(cas.stats().expect("stats").blobs, 0, "no blob stored");
    assert!(ledger.is_empty(), "the ledger records nothing");
}

/// A1: the matching download verifies before use, caches in the CAS and
/// extracts exactly once.
#[test]
fn a1_matching_checksum_verifies_then_caches_in_the_cas() {
    let guard = FixtureGuard::new("a1-match");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(ARTIFACT_ZIP);
    let manifest = binary_manifest(&declared);
    let driver = binary_driver(ARTIFACT_ZIP, &[]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let resolution = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("the matching archive verifies and resolves");

    assert_eq!(resolution.artifacts.len(), 2, "one entry per binary target");
    let fetched = resolution
        .artifacts
        .iter()
        .map(|artifact| match artifact {
            BinaryArtifact::Verified {
                identity,
                url,
                checksum,
                fetched,
                artifact_dir,
                content_digest,
            } if identity == "CartHost" => Some((
                url.clone(),
                checksum.clone(),
                *fetched,
                artifact_dir.clone(),
                content_digest.clone(),
            )),
            other => panic!("unexpected artifact entry: {other:?}"),
        })
        .next()
        .expect("the remote artifact resolves")
        .expect("the CartHost artifact rides");
    let (url, checksum, fetched, artifact_dir, content_digest) = fetched;
    assert_eq!(url, "https://example.com/CartHost.xcframework.zip");
    assert_eq!(checksum, declared);
    assert!(fetched, "the first resolve performs the fetch");
    assert!(
        artifact_dir.is_dir(),
        "the verified artifact is extracted for use"
    );
    // The CAS holds the verified bytes under their content digest.
    let stats = cas.stats().expect("stats");
    assert_eq!(stats.blobs, 1, "exactly the verified archive is cached");
    assert_eq!(
        content_digest.len(),
        64,
        "the CAS content digest (BLAKE3 hex) rides the record: {content_digest}"
    );
    assert!(
        ledger.contains(&url, &declared),
        "the ledger records the verified identity"
    );
    let _ = fs::remove_dir_all(artifact_dir); // guard drop needs no children
}

/// A1 (boundary): a malformed checksum refuses BEFORE the network runs.
#[test]
fn a1_malformed_checksum_refuses_before_the_network() {
    let guard = FixtureGuard::new("a1-malformed");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    let manifest = binary_manifest("not-a-sha256");
    let driver = binary_driver(ARTIFACT_ZIP, &[]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let error = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect_err("the checksum form is invalid");

    assert!(
        matches!(
            error,
            hbr_swiftpm::SwiftpmError::BinaryArtifactInvalid { .. }
        ),
        "the malformed checksum is a typed refusal: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0518");
    assert!(
        driver.invocations().is_empty(),
        "the refusal happens before any network I/O"
    );
}

/// A1 (boundary): a vendored path target must be a real `.xcframework`
/// on disk; missing or mis-typed paths refuse typed.
#[test]
fn a1_path_target_verifies_the_vendored_framework() {
    let guard = FixtureGuard::new("a1-path");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(ARTIFACT_ZIP);
    let manifest = binary_manifest(&declared);
    let driver = binary_driver(ARTIFACT_ZIP, &[]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let resolution = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("the vendored framework resolves without any network");
    let vendored = resolution
        .artifacts
        .iter()
        .find_map(|artifact| match artifact {
            BinaryArtifact::Path { identity, path } if identity == "Vendored" => Some(path.clone()),
            BinaryArtifact::Path { .. } | BinaryArtifact::Verified { .. } => None,
        })
        .expect("the vendored artifact rides");
    assert!(
        vendored.ends_with("Vendored.xcframework"),
        "the vendored path rides unchanged: {vendored:?}"
    );

    // A path target pointing at a missing directory refuses typed.
    let text = r#"// swift-tools-version:5.9
let package = Package(
    name: "BinPkg",
    targets: [.binaryTarget(name: "Ghost", path: "Vendor/Ghost.xcframework")]
)
"#;
    let manifest = parse_manifest(text).expect("parses");
    let error = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect_err("the vendored framework is missing");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0518");
}

// ---------------------------------------------------------------------------
// A3 — "Network access occurs only for declared URLs and is skipped on
// cache hit."
// ---------------------------------------------------------------------------

/// A3: every network invocation names a declared URL, and the second
/// resolve (warm ledger, then a fresh ledger over the same artifacts
/// root) performs zero network invocations.
#[test]
fn a3_network_only_for_declared_urls_and_skipped_on_cache_hit() {
    let guard = FixtureGuard::new("a3-cache");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(ARTIFACT_ZIP);
    let manifest = binary_manifest(&declared);
    let driver = binary_driver(ARTIFACT_ZIP, &[]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let first = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("the first resolve fetches");
    assert_eq!(first.artifacts.len(), 2);

    // Every curl invocation fetched exactly a declared URL.
    let declared_urls = ["https://example.com/CartHost.xcframework.zip"];
    let curls = driver
        .invocations()
        .iter()
        .filter(|request| request.argv.first().map(String::as_str) == Some("curl"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(curls.len(), 1, "exactly one fetch for one remote artifact");
    for request in &curls {
        let fetched_url = request
            .argv
            .iter()
            .find(|argv| argv.starts_with("https://"))
            .map(String::as_str)
            .expect("the curl argv names its URL");
        assert!(
            declared_urls.contains(&fetched_url),
            "network only for declared URLs: {fetched_url}"
        );
    }

    // Warm-ledger resolve: zero new invocations, the skip is recorded.
    let warm = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("the warm resolve skips the network");
    assert_eq!(
        driver.invocations().len(),
        curls.len() + 1,
        "the vendored path never drives the seam; the unzip ran once in the first pass"
    );
    let warm_hit = warm
        .artifacts
        .iter()
        .find_map(|artifact| match artifact {
            BinaryArtifact::Verified { fetched, .. } => Some(*fetched),
            BinaryArtifact::Path { .. } => None,
        })
        .expect("the remote artifact rides");
    assert!(!warm_hit, "the cache hit skips the fetch");

    // Fresh ledger over the same artifacts root: the extracted artifact
    // IS the cache — still zero network.
    let mut fresh = ArtifactLedger::new();
    let cold_dir = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut fresh,
    )
    .expect("the extracted artifact is the cache");
    let cold_hit = cold_dir
        .artifacts
        .iter()
        .find_map(|artifact| match artifact {
            BinaryArtifact::Verified { fetched, .. } => Some(*fetched),
            BinaryArtifact::Path { .. } => None,
        })
        .expect("the remote artifact rides");
    assert!(
        !cold_hit,
        "the content-addressed artifact directory skips the network"
    );
    let network_calls = driver
        .invocations()
        .iter()
        .filter(|request| request.argv.first().map(String::as_str) == Some("curl"))
        .count();
    assert_eq!(
        network_calls, 1,
        "exactly one network call across three resolves"
    );
}

// ---------------------------------------------------------------------------
// A2 — "XCFramework slice selection picks the variant matching platform,
// arch and simulator/catalyst variant (matrix test)."
// ---------------------------------------------------------------------------

/// A2: the selection matrix over a real plist — every (platform, arch,
/// variant) destination picks its slice.
#[test]
fn a2_slice_selection_matrix() {
    let framework = XcFramework::from_plist(XCFRAMEWORK_PLIST_TEMPLATE.as_bytes())
        .expect("the real plist parses");
    let cases: [(SliceDestination, &str); 8] = [
        (SliceDestination::new("ios", "arm64", None), "ios-arm64"),
        (
            SliceDestination::new("ios", "arm64", Some(XcVariant::Simulator)),
            "ios-arm64_x86_64-simulator",
        ),
        (
            SliceDestination::new("ios", "x86_64", Some(XcVariant::Simulator)),
            "ios-arm64_x86_64-simulator",
        ),
        (SliceDestination::new("macos", "arm64", None), "macos-arm64"),
        (
            SliceDestination::new("maccatalyst", "arm64", Some(XcVariant::MacCatalyst)),
            "ios-arm64_x86_64-maccatalyst",
        ),
        (SliceDestination::new("tvos", "arm64", None), "tvos-arm64"),
        (
            SliceDestination::new("watchos", "arm64", None),
            "watchos-arm64",
        ),
        (
            SliceDestination::new("watchos", "i386", Some(XcVariant::Simulator)),
            "watchos-arm64_i386-simulator",
        ),
    ];
    for (destination, expected) in cases {
        let slice = framework
            .select_slice(&destination)
            .unwrap_or_else(|error| panic!("{destination:?} selects a slice: {error:?}"));
        assert_eq!(
            slice.library_identifier, expected,
            "the {destination:?} destination picks its variant"
        );
    }

    // A destination with no matching slice is a typed refusal.
    let missing = framework
        .select_slice(&SliceDestination::new("visionos", "arm64", None))
        .expect_err("no visionos slice ships in the fixture");
    assert_eq!(missing.diagnostic().code().to_string(), "HBR-0520");
    let message = missing.diagnostic().message().to_owned();
    assert!(
        message.contains("visionos") && message.contains("arm64"),
        "the refusal names the destination: {message}"
    );
}

/// A2 (boundary): a binary plist or an `AvailableLibraries` array that is
/// not the documented shape fails closed with the typed diagnostic.
#[test]
fn a2_unsupported_plist_shapes_fail_closed() {
    let error = XcFramework::from_plist(b"bplist00-binary-form")
        .expect_err("the binary plist is outside the subset");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0519");

    let no_libraries = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundlePackageType</key><string>XFWK</string></dict></plist>
"#;
    let error = XcFramework::from_plist(no_libraries.as_bytes())
        .expect_err("a framework without AvailableLibraries is invalid");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0519");
}

/// A2 (e2e): the pipeline through the REAL seams — fetch (scripted curl),
/// verify, extract (scripted unzip), then the slice selection reads the
/// REAL extracted `Info.plist` bytes and picks the simulator slice.
#[test]
fn a2_selection_over_the_extracted_artifact_end_to_end() {
    let guard = FixtureGuard::new("a2-e2e");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(ARTIFACT_ZIP);
    let manifest = binary_manifest(&declared);
    let digest = binary_artifact_digest("https://example.com/CartHost.xcframework.zip", &declared);
    // The fake unzip materializes the extracted layout inside the
    // `.partial` staging directory the real `unzip` writes into; the
    // rename into the identity digest happens in the code under test.
    let extraction: Vec<(PathBuf, Vec<u8>)> = vec![
        (
            PathBuf::from(format!("{digest}.partial/Info.plist")),
            XCFRAMEWORK_PLIST_TEMPLATE.to_owned().into_bytes(),
        ),
        (
            PathBuf::from(format!(
                "{digest}.partial/ios-arm64_x86_64-simulator/CartHost.framework/CartHost"
            )),
            b"simulator slice bytes".to_vec(),
        ),
    ];
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    for (relative, bytes) in &extraction {
        unzip = unzip.creates(relative.clone(), bytes.clone());
    }
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, ARTIFACT_ZIP.to_vec(), Vec::new()),
        ),
        unzip,
    ]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();

    let resolution = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("the archive verifies and extracts");
    let artifact_dir = resolution
        .artifacts
        .iter()
        .find_map(|artifact| match artifact {
            BinaryArtifact::Verified { artifact_dir, .. } => Some(artifact_dir.clone()),
            BinaryArtifact::Path { .. } => None,
        })
        .expect("the remote artifact extracted");

    let framework = XcFramework::open(&artifact_dir).expect("the extracted plist parses");
    let slice = framework
        .select_slice(&SliceDestination::new(
            "ios",
            "arm64",
            Some(XcVariant::Simulator),
        ))
        .expect("the simulator slice matches");
    assert_eq!(slice.library_identifier, "ios-arm64_x86_64-simulator");
    assert_eq!(slice.library_path, "CartHost.framework");
}

// ---------------------------------------------------------------------------
// A4 — "Traits enable and disable dependencies per Package.swift semantics
// (fixtures)."
// ---------------------------------------------------------------------------

/// A4: the default trait activates its gated dependency; a trait that is
/// not requested leaves its dependency disabled.
#[test]
fn a4_default_traits_enable_and_disable_dependencies() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("the traits manifest parses");
    let activation = resolve_trait_gated_dependencies(&manifest, &TraitRequest::Defaults)
        .expect("the trait graph is well-formed");

    assert_eq!(
        activation.active_traits,
        vec!["Logging".to_owned()],
        "the default trait list composes the active set"
    );
    let enabled: Vec<&str> = activation
        .enabled_dependencies
        .iter()
        .map(|dependency| dependency.identity.as_str())
        .collect();
    assert_eq!(
        enabled,
        vec!["logging", "cloudsync", "core"],
        "the Logging-gated dependency, the gated dependency with a trait
         selection, and the unconditional dependency ride (declaration order)"
    );
    let disabled: Vec<&str> = activation
        .disabled_dependencies
        .iter()
        .map(|dependency| dependency.identity.as_str())
        .collect();
    assert_eq!(
        disabled,
        vec!["telephony"],
        "the Telephony-gated dependency is disabled: its trait is not active"
    );
    let telephony = &activation.disabled_dependencies[0];
    assert_eq!(
        telephony.gated_by,
        vec!["Telephony".to_owned()],
        "the disabled record names the gate"
    );
}

/// A4: requesting a composed trait activates its transitive closure; the
/// default list stays off when defaults are excluded.
#[test]
fn a4_requested_traits_compose_transitively() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("parses");

    let activation = resolve_trait_gated_dependencies(
        &manifest,
        &TraitRequest::explicit(vec!["Telephony".to_owned()], false),
    )
    .expect("well-formed");
    assert_eq!(
        activation.active_traits,
        vec!["Logging".to_owned(), "Telephony".to_owned()],
        "Telephony composes Logging"
    );
    let enabled: Vec<&str> = activation
        .enabled_dependencies
        .iter()
        .map(|dependency| dependency.identity.as_str())
        .collect();
    assert_eq!(
        enabled,
        vec!["logging", "telephony", "cloudsync", "core"],
        "every gated dependency rides once Logging is active"
    );

    // Requesting Logging WITHOUT defaults: the default-only CloudSync
    // gate stays off.
    let activation = resolve_trait_gated_dependencies(
        &manifest,
        &TraitRequest::explicit(vec!["Logging".to_owned()], false),
    )
    .expect("well-formed");
    assert_eq!(activation.active_traits, vec!["Logging".to_owned()]);
    let disabled: Vec<&str> = activation
        .disabled_dependencies
        .iter()
        .map(|dependency| dependency.identity.as_str())
        .collect();
    assert_eq!(disabled, vec!["telephony"]);
}

/// A4: the empty request disables everything, including the default
/// trait (`--disable-default-traits` semantics); unconditional
/// dependencies always ride.
#[test]
fn a4_empty_request_disables_everything_including_the_default() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("parses");
    let activation =
        resolve_trait_gated_dependencies(&manifest, &TraitRequest::None).expect("well-formed");
    assert!(
        activation.active_traits.is_empty(),
        "the empty request activates nothing"
    );
    let enabled: Vec<&str> = activation
        .enabled_dependencies
        .iter()
        .map(|dependency| dependency.identity.as_str())
        .collect();
    assert_eq!(
        enabled,
        vec!["core"],
        "only the unconditional dependency rides"
    );
}

/// A4: the dependency-side `traits: [.defaults, "Name"]` selection rides
/// into the enabled record (the trait set the resolver would enable in
/// the dependency — SE-0450 consumer semantics).
#[test]
fn a4_dependency_trait_selection_rides() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("parses");
    let activation =
        resolve_trait_gated_dependencies(&manifest, &TraitRequest::Defaults).expect("well-formed");
    let cloudsync = activation
        .enabled_dependencies
        .iter()
        .find(|dependency| dependency.identity == "cloudsync")
        .expect("the dependency rides (defaults requested)");
    assert_eq!(
        cloudsync.trait_selection.len(),
        2,
        "the selection list rides: {cloudsync:?}"
    );
    assert!(
        cloudsync.trait_selection_includes_defaults(),
        "`.defaults` re-enables the dependency's default traits"
    );
    assert!(
        cloudsync
            .trait_selection
            .iter()
            .any(|selection| matches!(selection, hbr_swiftpm::TraitSelection::Named(name) if name == "FastPath")),
        "the named trait selection rides: {cloudsync:?}"
    );
}

/// A4 (boundaries): unknown trait names, duplicate declarations,
/// reserved names and composition cycles all fail closed with typed
/// diagnostics.
#[test]
fn a4_malformed_trait_graphs_fail_closed() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("parses");
    let error = resolve_trait_gated_dependencies(
        &manifest,
        &TraitRequest::explicit(vec!["Ghost".to_owned()], true),
    )
    .expect_err("an unknown requested trait fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0521");

    let cycle = "// swift-tools-version:5.9
let package = Package(
    name: \"CyclePkg\",
    targets: [.target(name: \"T\")],
    traits: [
        .trait(name: \"A\", enabledTraits: [\"B\"]),
        .trait(name: \"B\", enabledTraits: [\"A\"]),
    ]
)
";
    let manifest = parse_manifest(cycle).expect("the cycle manifest parses");
    let error = resolve_trait_gated_dependencies(
        &manifest,
        &TraitRequest::explicit(vec!["A".to_owned()], false),
    )
    .expect_err("the composition cycle fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0522");

    let duplicate = "// swift-tools-version:5.9
let package = Package(
    name: \"DupPkg\",
    targets: [.target(name: \"T\")],
    traits: [.trait(name: \"A\"), \"A\"]
)
";
    let manifest = parse_manifest(duplicate).expect("parses");
    let error = resolve_trait_gated_dependencies(&manifest, &TraitRequest::None)
        .expect_err("a duplicate trait declaration fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0521");

    let reserved = "// swift-tools-version:5.9
let package = Package(
    name: \"ResvPkg\",
    targets: [.target(name: \"T\")],
    traits: [.trait(name: \"Default\")]
)
";
    let manifest = parse_manifest(reserved).expect("parses");
    let error = resolve_trait_gated_dependencies(&manifest, &TraitRequest::None)
        .expect_err("the reserved name fails closed (any casing)");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0521");
}

/// A4 (parse): the traits array parses into the manifest model — the
/// `.default` member, the `.trait(name:...)` member and string-literal
/// traits; the conditional dependency gate parses too.
#[test]
fn a4_traits_parse_into_the_manifest_model() {
    let manifest = parse_manifest(TRAITS_MANIFEST).expect("parses");
    assert_eq!(manifest.traits.len(), 3, "one per declared trait");
    assert!(
        manifest
            .traits
            .iter()
            .any(|decl| decl.is_default && decl.enabled_traits == vec!["Logging".to_owned()]),
        "the .default member rides with its enabled list"
    );
    let telephony = manifest
        .traits
        .iter()
        .find(|decl: &&TraitDecl| decl.name == "Telephony")
        .expect("the composed trait parses");
    assert_eq!(telephony.enabled_traits, vec!["Logging".to_owned()]);
    let gated = &manifest.dependencies[0];
    assert_eq!(
        gated.condition.as_ref().expect("the gate parses").traits,
        vec!["Logging".to_owned()],
        "the .when(traits:) gate rides"
    );
}

// ---------------------------------------------------------------------------
// Scope — systemLibrary with module map and pkg-config (HM-50 Scope in).
// ---------------------------------------------------------------------------

/// Scope: a `.systemLibrary` target lowers its ON-DISK `module.modulemap`
/// (never synthesized) and carries `pkgConfig:` on the record.
#[test]
fn scope_system_library_lowers_the_on_disk_module_map_and_pkg_config() {
    let guard = FixtureGuard::new("scope-syslib");
    let pkg = guard.path("pkg");
    let map =
        "module SysLib [system] {\n    header \"shim.h\"\n    link \"xml2\"\n    export *\n}\n";
    write(&pkg, "Sources/SysLib/module.modulemap", map);
    write(&pkg, "Sources/SysLib/shim.h", "#include <libxml/parser.h>");
    let text = r#"// swift-tools-version:5.9
let package = Package(
    name: "SysPkg",
    targets: [
        .systemLibrary(name: "SysLib", pkgConfig: "libxml-2.0"),
    ]
)
"#;
    let manifest = parse_manifest(text).expect("parses");
    let lowered =
        hbr_swiftpm::lower_package_at(&pkg, &manifest, None).expect("the system library lowers");
    let record = lowered
        .module_maps
        .iter()
        .find(|map| map.target == "SysLib")
        .expect("the system library lowers its module map");
    assert!(
        !record.synthesized,
        "the on-disk map is carried, not synthesized"
    );
    assert_eq!(
        record.pkg_config.as_deref(),
        Some("libxml-2.0"),
        "pkgConfig rides on the record"
    );
    assert_eq!(record.content, map, "the on-disk content rides verbatim");

    // A system library without an on-disk map fails closed: the target
    // directory resolves, then the map read refuses.
    let guard2 = FixtureGuard::new("scope-syslib-missing");
    let pkg2 = guard2.path("pkg");
    write(&pkg2, "Sources/SysLib/shim.h", "#include <libxml/parser.h>");
    let error = hbr_swiftpm::lower_package_at(&pkg2, &manifest, None)
        .expect_err("a system library needs its module.modulemap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0506");
}

// ---------------------------------------------------------------------------
// Deliverable — the golden over the demo resolution (the e2e shape the
// example prints).
// ---------------------------------------------------------------------------

/// The binary+trait resolution renders the golden (the e2e output shape).
#[test]
fn the_demo_resolution_matches_the_golden() {
    let guard = FixtureGuard::new("golden");
    let pkg = guard.path("pkg");
    fs::create_dir_all(guard.path("artifacts")).expect("artifacts root");
    write(&pkg, "Vendor/Vendored.xcframework/Info.plist", "<plist/>");
    let declared = sha256_hex(ARTIFACT_ZIP);
    let manifest = binary_manifest(&declared);
    let digest = binary_artifact_digest("https://example.com/CartHost.xcframework.zip", &declared);
    let extraction: Vec<(PathBuf, Vec<u8>)> = vec![(
        PathBuf::from(format!("{digest}.partial/Info.plist")),
        XCFRAMEWORK_PLIST_TEMPLATE.to_owned().into_bytes(),
    )];
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    for (relative, bytes) in &extraction {
        unzip = unzip.creates(relative.clone(), bytes.clone());
    }
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, ARTIFACT_ZIP.to_vec(), Vec::new()),
        ),
        unzip,
    ]);
    let cas = CasStore::open(&guard.path("cache")).expect("cas opens");
    let mut ledger = ArtifactLedger::new();
    let resolution = resolve_binary_artifacts(
        &driver,
        &pkg,
        &raw_env(),
        &manifest,
        &cas,
        &guard.path("artifacts"),
        &mut ledger,
    )
    .expect("resolves");

    let traits = parse_manifest(TRAITS_MANIFEST).expect("parses");
    let activation =
        resolve_trait_gated_dependencies(&traits, &TraitRequest::Defaults).expect("activates");

    let digest = binary_artifact_digest("https://example.com/CartHost.xcframework.zip", &declared);
    let mut rendered = String::new();
    for artifact in &resolution.artifacts {
        match artifact {
            BinaryArtifact::Verified {
                identity,
                url,
                checksum,
                fetched,
                artifact_dir,
                ..
            } => {
                let _ = writeln!(
                    rendered,
                    "artifact {identity}: url {url} checksum {checksum} fetched {fetched} \
                     digest {digest} dir {}",
                    artifact_dir
                        .file_name()
                        .map(|name| name.to_string_lossy())
                        .expect("named")
                );
            }
            BinaryArtifact::Path { identity, path } => {
                // Repo-relative only: a golden never carries an absolute
                // or per-run path (P1).
                let relative = path.strip_prefix(&pkg).unwrap_or(path);
                let _ = writeln!(
                    rendered,
                    "artifact {identity}: vendored {}",
                    relative.display()
                );
            }
        }
    }
    let _ = writeln!(rendered, "traits {:?}", activation.active_traits);
    for dependency in &activation.enabled_dependencies {
        let _ = writeln!(rendered, "enabled {}", dependency.identity);
    }
    for dependency in &activation.disabled_dependencies {
        let _ = writeln!(
            rendered,
            "disabled {} gated_by {:?}",
            dependency.identity, dependency.gated_by
        );
    }
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/spm_binary_resolution_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &rendered).expect("the golden matches");
}
