//! HM-102 acceptance pins (`milestones/HM-102.md`) over the REAL
//! surfaces: the `hobereau doctor --host linux` argv (A.12 T2), the
//! `hbr-cli` ship census and the composed Linux ship pipeline over the
//! real `ToolDriver` seam (T2 with `FakeDriver`/`ScriptStep`; the
//! real-toolchain halves are the ignored T4 tests the
//! `.github/workflows/linux-ship-t4.yml` lane runs).
//!
//! The fixture app (`tests/fixtures/linux-ship/HelloShip`) is the
//! "fixture app" the pins name: one Swift source, a string catalog and
//! a privacy manifest — native engines only. The A3 variant adds one
//! storyboard, one asset catalog and one Metal shader on top of it.
//!
//! Plan pins exercised here:
//! - A1: "For the fixture app the pre-signature binary digest from a
//!   Linux host equals the macOS host's (T4 comparison job)."
//!   (the `hbr-dist` identity-gate half lives in
//!   `crates/hbr-dist/tests/hm102_pins.rs`; the cross-host T4 comparison
//!   is the ignored test at the bottom of this file)
//! - A2: "The Linux pipeline from sources to a validated, signed IPA
//!   runs with zero macOS processes when the app has no unsupported
//!   resources (T4)."
//! - A3: "An unsupported resource on a Linux host yields a typed
//!   diagnostic naming the remote-execution or native-engine option."
//! - Scope: "Guide: Ship iOS from Linux; doctor --host linux."

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_cli::cli::run_argv_with_output;
use hbr_cli::error::CliError;
use hbr_dist::upload::UploadFileRecord;
use hbr_dist::{
    ChunkJournal, ChunkOperation, ChunkResumeReport, DeliveryState, DistResult, PreflightSeverity,
    UploadBackend, UploadBackendKind, UploadSession, UploadSpec, read_ipa,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::xip::{iphoneos_sdk_tree, write_sdk_xip};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_resources::{PlistValue, parse_binary_plist, parse_xml_plist};
use hbr_sdk::import_archive;
use hbr_sign::verify_image;

/// The fixture app's source directory, relative to this crate.
const FIXTURE: &str = "tests/fixtures/linux-ship/HelloShip";

/// An `ld64.lld`-shaped `MH_EXECUTE`: a `__TEXT` header page and a
/// `__LINKEDIT` segment whose `vmsize` equals its `filesize` (`lld`
/// emits the unaligned size, Apple's `ld` the 16 KiB page-aligned one).
/// The shape the HM-102 T4 Linux run produces; sealing must not change
/// the pre-signature digest the pipeline reports for it.
fn lld_shaped_executable(payload: &[u8]) -> Vec<u8> {
    const PAGE: usize = 4096;
    const SEGMENT_SIZE: u32 = 72;
    let fixed_name = |out: &mut Vec<u8>, name: &str| {
        let mut bytes = [0_u8; 16];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        out.extend_from_slice(&bytes);
    };
    let mut out = Vec::with_capacity(PAGE + payload.len());
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&2_u32.to_le_bytes()); // MH_EXECUTE
    out.extend_from_slice(&2_u32.to_le_bytes()); // ncmds
    out.extend_from_slice(&(SEGMENT_SIZE * 2).to_le_bytes()); // sizeofcmds
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    // LC_SEGMENT_64 __TEXT: the header page.
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    fixed_name(&mut out, "__TEXT");
    out.extend_from_slice(&0_u64.to_le_bytes()); // vmaddr
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmsize
    out.extend_from_slice(&0_u64.to_le_bytes()); // fileoff
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // filesize
    out.extend_from_slice(&5_u32.to_le_bytes()); // maxprot R|X
    out.extend_from_slice(&5_u32.to_le_bytes()); // initprot R|X
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    // LC_SEGMENT_64 __LINKEDIT: lld's unaligned vmsize == filesize.
    let payload_len = payload.len();
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    fixed_name(&mut out, "__LINKEDIT");
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmaddr
    out.extend_from_slice(&u64::try_from(payload_len).expect("vmsize").to_le_bytes());
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // fileoff
    out.extend_from_slice(&u64::try_from(payload_len).expect("filesize").to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes()); // maxprot R
    out.extend_from_slice(&1_u32.to_le_bytes()); // initprot R
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.resize(PAGE, 0);
    out.extend_from_slice(payload);
    out
}

/// A fresh scratch worktree (the "repo" the pins run over).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-hm102-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Recursive copy of the fixture app (files only).
fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_files(source) {
        let relative = entry.strip_prefix(source).expect("entry under source");
        let target = destination.join(relative);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("dir");
        std::fs::copy(&entry, &target).expect("file copy");
    }
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Writes one fixture file, creating its parent directories.
fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, bytes).expect("file written");
}

/// Copies the fixture app into a fresh scratch root: `<root>/HelloShip`.
/// The scratch root is the "repo" the census and the ship pipeline run
/// over; the app directory is one tree under it.
fn install_fixture(label: &str) -> PathBuf {
    let root = scratch(label);
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    copy_tree(&source, &root.join("HelloShip"));
    root
}

/// Adds the unsupported trio to the fixture app's resources: a
/// storyboard, an asset catalog and a Metal shader — all remote-only
/// for a Linux host (the native .car engine option was withdrawn by
/// the HM-74 spike ADR, `docs/adr/0032-native-car-writer-no-go.md`).
fn add_unsupported_resources(root: &Path) {
    let resources = root.join("HelloShip/Resources");
    write(
        &resources.join("Base.lproj/Main.storyboard"),
        b"<document>stub</document>",
    );
    write(
        &resources.join("Assets.xcassets/AppIcon.appiconset/Contents.json"),
        b"{\"images\":[{\"idiom\":\"universal\"}]}",
    );
    write(&resources.join("Shaders.metal"), b"kernel void noop() {}");
}

// ===== HM-102 A3: "An unsupported resource on a Linux host yields a
// typed diagnostic naming the remote-execution or native-engine
// option." =====

/// HM-102 A3 (quoted verbatim from `milestones/HM-102.md`):
///
/// > "An unsupported resource on a Linux host yields a typed diagnostic naming the remote-execution or native-engine option."
///
/// Three legs: the ship census refuses typed before any tool runs (the
/// error names the resource, its macOS-only tool and the option); the
/// census names every unsupported kind with its real tool; and
/// `hobereau doctor --host linux` reports the same typed diagnostic.
#[test]
fn a3_unsupported_resource_yields_a_typed_diagnostic_naming_the_option() {
    let root = install_fixture("a3-unsupported");
    add_unsupported_resources(&root);

    // (1) The ship gate refuses typed: the sorted-first unsupported
    //     resource, its closed tool and the option, exit code 1.
    let error = hbr_cli::ship::require_ship_ready(&root)
        .expect_err("an unsupported resource refuses the Linux ship path");
    let CliError::ShipResourceUnsupported {
        path,
        kind,
        tool,
        options,
    } = &error
    else {
        panic!("a typed ShipResourceUnsupported, got {error:?}");
    };
    assert_eq!(path, "HelloShip/Resources/Assets.xcassets");
    assert_eq!(kind, "asset catalog");
    assert_eq!(tool, "actool");
    // ADR-0032 (the HM-74 spike, `docs/adr/0032-native-car-writer-no-go.md`)
    // withdrew the native .car engine option: the catalog names remote
    // execution only.
    assert_eq!(options, "remote execution");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-0912",
        "the diagnostic is registered: {}",
        diagnostic.message()
    );
    assert!(
        diagnostic.message().contains("remote execution"),
        "the message names the remote-execution option: {}",
        diagnostic.message()
    );
    assert!(
        !diagnostic.message().contains("native"),
        "the withdrawn native-engine option is never advertised: {}",
        diagnostic.message()
    );
    assert_eq!(error.exit_code(), 1);

    // (2) The census names every unsupported kind with its real tool.
    let census = hbr_cli::ship::census(&root).expect("the census runs");
    assert!(census.unsupported.len() == 3, "{census:?}");
    let listed: Vec<(&str, &str, &str)> = census
        .unsupported
        .iter()
        .map(|resource| (resource.path.as_str(), resource.tool, resource.options()))
        .collect();
    assert_eq!(
        listed,
        vec![
            (
                "HelloShip/Resources/Assets.xcassets",
                "actool",
                "remote execution"
            ),
            (
                "HelloShip/Resources/Base.lproj/Main.storyboard",
                "ibtool",
                "remote execution"
            ),
            (
                "HelloShip/Resources/Shaders.metal",
                "metal",
                "remote execution"
            ),
        ],
        "one row per resource root — nested files never double-count"
    );
    assert!(
        !census.ship_ready(),
        "an unsupported resource leaves the app not ship-ready"
    );

    // (3) `hobereau doctor --host linux` reports the typed diagnostic.
    let argv = [
        "hobereau",
        "--json",
        "--repo",
        root.to_str().expect("utf-8 scratch path"),
        "doctor",
        "--host",
        "linux",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
        .expect("the doctor argv runs");
    assert_eq!(
        exit,
        0,
        "doctor never fails; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("doctor prints one final JSON object");
    let linux_ship = &value["linux_ship"];
    assert_eq!(linux_ship["ship_ready"], false, "{linux_ship}");
    assert_eq!(
        linux_ship["unsupported"][0]["path"],
        "HelloShip/Resources/Assets.xcassets"
    );
    assert_eq!(
        linux_ship["unsupported"][0]["code"], "HBR-0912",
        "{linux_ship}"
    );
    let check = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|check| check["name"] == "linux_ship")
        .expect("the doctor carries the linux_ship check");
    assert_eq!(check["status"], "fail", "{check}");
    assert_eq!(check["code"], "HBR-0912", "{check}");
    assert!(
        check["remediation"]
            .as_str()
            .is_some_and(|text| text.contains("remote execution")),
        "{check}"
    );
}

/// The A3 pin's other leg: a resource whose only option is remote
/// execution never advertises the native engine (the FENCE: "No Metal
/// or storyboards natively").
#[test]
fn a3_remote_only_resources_never_name_the_native_engine() {
    let root = install_fixture("a3-remote-only");
    write(
        &root.join("HelloShip/Resources/Base.lproj/Main.storyboard"),
        b"<document>stub</document>",
    );
    let error = hbr_cli::ship::require_ship_ready(&root).expect_err("a storyboard refuses");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0912");
    assert!(
        diagnostic.message().contains("remote execution"),
        "{}",
        diagnostic.message()
    );
    assert!(
        !diagnostic.message().contains("native"),
        "a storyboard has no native-engine option: {}",
        diagnostic.message()
    );
}

/// The native half of the limits registry: the fixture app (catalog,
/// privacy manifest, app Info.plist) is ship-ready — no diagnostic, and
/// every native resource is listed with the real engine that compiles it.
#[test]
fn a3_native_only_fixture_is_ship_ready() {
    let root = install_fixture("a3-native");
    let census =
        hbr_cli::ship::require_ship_ready(&root).expect("the fixture app ships from a Linux host");
    assert!(census.ship_ready(), "{census:?}");
    let supported: Vec<(&str, &str)> = census
        .supported
        .iter()
        .map(|resource| (resource.path.as_str(), resource.engine.as_str()))
        .collect();
    assert_eq!(
        supported,
        vec![
            ("HelloShip/Resources/Localizable.xcstrings", "catalog"),
            ("HelloShip/Resources/PrivacyInfo.xcprivacy", "privacy"),
        ],
        "the app's own Info.plist is the synthesized plist's input, not a resource"
    );
    assert_eq!(census.to_json()["ship_ready"], true);

    let argv = [
        "hobereau",
        "--json",
        "--repo",
        root.to_str().expect("utf-8 scratch path"),
        "doctor",
        "--host",
        "linux",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
        .expect("the doctor argv runs");
    assert_eq!(exit, 0);
    let value: serde_json::Value = serde_json::from_slice(&out).expect("one JSON object");
    assert_eq!(value["linux_ship"]["ship_ready"], true, "{value}");
    let check = value["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|check| check["name"] == "linux_ship")
        .expect("the linux_ship check");
    assert_eq!(check["status"], "ok", "{check}");
}

/// A scratch env the CLI's config stage accepts (a HOME, the PATH).
fn env_with_home() -> std::collections::BTreeMap<String, String> {
    let mut env = std::collections::BTreeMap::new();
    let home = std::env::temp_dir().join(format!("hbr-cli-hm102-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    env.insert("HOME".to_owned(), home.display().to_string());
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    env
}

// ===== HM-102 A2: "The Linux pipeline from sources to a validated,
// signed IPA runs with zero macOS processes when the app has no
// unsupported resources (T4)." =====

/// A recording `hbr_dist::UploadBackend` — the REAL object-safe trait of
/// the external crate, implemented by the test to observe the pipeline
/// driving it: each call's name in order, and the spec the start saw.
struct RecordingBackend {
    calls: Mutex<Vec<String>>,
    last: Mutex<Option<UploadSpec>>,
}

impl RecordingBackend {
    /// One file record over the spec: a single chunk covering the bytes,
    /// in the delivery state the call reports.
    fn record(id: &str, spec: &UploadSpec, state: DeliveryState) -> UploadFileRecord {
        UploadFileRecord {
            id: id.to_owned(),
            file_name: Some(spec.file_name.clone()),
            file_size: Some(spec.bytes.len() as u64),
            chunks: vec![ChunkOperation {
                index: 0,
                offset: 0,
                length: spec.bytes.len() as u64,
                url: "https://upload.example.invalid/chunk-0".to_owned(),
                headers: Vec::new(),
            }],
            state,
            errors: Vec::new(),
        }
    }

    fn log(&self, call: &str) {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(call.to_owned());
    }

    fn spec(&self) -> UploadSpec {
        self.last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .expect("the start recorded a spec")
    }
}

impl UploadBackend for RecordingBackend {
    fn kind(&self) -> UploadBackendKind {
        UploadBackendKind::AscApi
    }

    fn start(&self, now: u64, spec: &UploadSpec) -> DistResult<UploadSession> {
        self.log("start");
        *self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(spec.clone());
        Ok(UploadSession {
            upload_id: format!("upload-{now}"),
            file: Self::record("file-1", spec, DeliveryState::AwaitingUpload),
            journal: ChunkJournal::new(),
        })
    }

    fn resume(&self, session: &mut UploadSession, bytes: &[u8]) -> DistResult<ChunkResumeReport> {
        self.log("resume");
        let mut sent = Vec::new();
        for chunk in &session.file.chunks {
            assert!(
                chunk.offset + chunk.length <= bytes.len() as u64,
                "the chunk plan never exceeds the uploaded bytes"
            );
            session.journal.record(chunk.index);
            sent.push(chunk.index);
        }
        Ok(ChunkResumeReport { sent, skipped: 0 })
    }

    fn commit(
        &self,
        now: u64,
        session: &UploadSession,
        bytes: &[u8],
    ) -> DistResult<UploadFileRecord> {
        self.log("commit");
        assert_eq!(session.journal.completed_count(&session.file.chunks), 1);
        assert_eq!(
            u64::try_from(bytes.len()).expect("a byte length fits a u64"),
            session.file.file_size.unwrap_or_default(),
            "the commit rides the exact spec bytes"
        );
        let _ = now;
        Ok(Self::record(
            &session.file.id,
            &self.spec(),
            DeliveryState::Complete,
        ))
    }

    fn status(&self, now: u64, upload_id: &str) -> DistResult<Vec<UploadFileRecord>> {
        self.log("status");
        let _ = now;
        Ok(vec![Self::record(
            &format!("file-of-{upload_id}"),
            &self.spec(),
            DeliveryState::Complete,
        )])
    }
}

/// The imported fixture SDK (the `hobereau sdk import` destination): the
/// cache root guard and the SDK root.
fn imported_sdk() -> (tempfile::TempDir, PathBuf) {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source_dir = tempfile::tempdir().expect("the source dir creates");
    let fixture_xip = write_sdk_xip(source_dir.path(), &iphoneos_sdk_tree());
    let import = import_archive(&fixture_xip, cache.path()).expect("the import succeeds");
    let sdk_root = cache
        .path()
        .join(&import.destination)
        .join(import.top_level[0].clone());
    (cache, sdk_root)
}

/// One ship request over the fixture app (the go row of ADR-0031's
/// matrix: Swift 6.2.1 against the fixture SDK's 26.4).
fn ship_request<'a>(
    root: &'a Path,
    work: &'a Path,
    sdk_root: &'a Path,
    upload: Option<Arc<dyn UploadBackend>>,
) -> hbr_cli::ship::LinuxShipRequest<'a> {
    hbr_cli::ship::LinuxShipRequest {
        root,
        app: "HelloShip",
        name: "HelloShip",
        bundle_identifier: "dev.elcoosp.helloship",
        version: "1.0.0",
        build: "1",
        min_os: "17.0",
        sdk_root,
        swift_resource_dir: None,
        swift_version: "Swift version 6.2.1 (swift-6.2.1-RELEASE)",
        work_dir: work,
        as_of: "2026-12-16",
        upload,
    }
}

/// A recording backend over the real `UploadBackend` trait.
fn recording_backend() -> Arc<RecordingBackend> {
    Arc::new(RecordingBackend {
        calls: Mutex::new(Vec::new()),
        last: Mutex::new(None),
    })
}

/// The bytes of one IPA entry (empty when the entry is absent).
fn entry_bytes(entries: &[(String, Vec<u8>)], name: &str) -> Vec<u8> {
    entries
        .iter()
        .find(|(entry, _)| entry == name)
        .map(|(_, bytes)| bytes.clone())
        .unwrap_or_default()
}

/// The table of a compiled `.strings` entry: a binary plist read back
/// through the engine's own reader, string keys to string values.
fn string_table(
    entries: &[(String, Vec<u8>)],
    name: &str,
) -> std::collections::BTreeMap<String, String> {
    let value = parse_binary_plist(&entry_bytes(entries, name), Path::new(name))
        .expect("the compiled .strings parses back");
    let PlistValue::Dictionary(table) = value else {
        panic!("a compiled .strings is a dictionary, got {value:?}");
    };
    table
        .into_iter()
        .map(|(key, value)| {
            let PlistValue::String(text) = value else {
                panic!("a string value, got {value:?}");
            };
            (key, text)
        })
        .collect()
}

/// Step (3) of the A2 pin: the IPA is the deterministic container of the
/// FLAT bundle — the executable, the plist, the compiled catalog locales,
/// the raw privacy manifest and the signature, never a Contents tree and
/// never the catalog's source — and its synthesized plist carries the
/// generated keys, the app's own keys under them and the SDK-derived
/// per-destination keys (never anything from the host). Returns the sealed
/// executable's bytes for the verification step.
fn assert_the_ipa_carries_the_flat_bundle(entries: &[(String, Vec<u8>)], root: &Path) -> Vec<u8> {
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    for expected in [
        "Payload/HelloShip.app/HelloShip",
        "Payload/HelloShip.app/Info.plist",
        "Payload/HelloShip.app/_CodeSignature/CodeResources",
        "Payload/HelloShip.app/en.lproj/Localizable.strings",
        "Payload/HelloShip.app/de.lproj/Localizable.strings",
        "Payload/HelloShip.app/PrivacyInfo.xcprivacy",
    ] {
        assert!(
            names.contains(&expected),
            "missing {expected:?} in {names:?}"
        );
    }
    assert!(
        !names.iter().any(|name| name.contains("/Contents/")),
        "an iOS app is a flat bundle: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name.ends_with(".xcstrings")),
        "the catalog ships compiled, never its source: {names:?}"
    );
    // The compiled locales are binary plists (the engine's own reader
    // parses them back): each carries its catalog value under the key.
    for (locale, greeting) in [("en", "Hello from Linux"), ("de", "Hallo von Linux")] {
        assert_eq!(
            string_table(
                entries,
                &format!("Payload/HelloShip.app/{locale}.lproj/Localizable.strings")
            ),
            [("greeting".to_owned(), greeting.to_owned())]
                .into_iter()
                .collect(),
            "the compiled {locale} locale carries the catalog value"
        );
    }
    assert_eq!(
        entry_bytes(entries, "Payload/HelloShip.app/PrivacyInfo.xcprivacy"),
        std::fs::read(root.join("HelloShip/Resources/PrivacyInfo.xcprivacy"))
            .expect("the manifest"),
        "the privacy manifest ships raw (the .validated report is validation evidence, not a resource)"
    );
    // The synthesized plist reads back through the real reader: the
    // generated keys, the app's own keys under them, and the
    // SDK-derived per-destination keys (never anything from the host).
    let info_bytes = entry_bytes(entries, "Payload/HelloShip.app/Info.plist");
    let info = parse_xml_plist(
        std::str::from_utf8(&info_bytes).expect("the plist is UTF-8"),
        Path::new("Info.plist"),
    )
    .expect("the synthesized plist parses");
    let PlistValue::Dictionary(info) = info else {
        panic!("the Info.plist is a dictionary");
    };
    let text = |key: &str| {
        info.get(key).and_then(|value| {
            if let PlistValue::String(text) = value {
                Some(text.as_str())
            } else {
                None
            }
        })
    };
    for (key, expected) in [
        ("CFBundleExecutable", "HelloShip"),
        ("CFBundleIdentifier", "dev.elcoosp.helloship"),
        ("CFBundleName", "HelloShip"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", "1.0.0"),
        ("CFBundleVersion", "1"),
        ("MinimumOSVersion", "17.0"),
        ("DTMinimumOSVersion", "17.0"),
        ("DTPlatformName", "iphoneos"),
        ("DTSDKName", "iphoneos26.4"),
        // The app's own file rides under the generated keys.
        ("CFBundleDisplayName", "HelloShip"),
        ("CFBundleDevelopmentRegion", "en"),
    ] {
        assert_eq!(text(key), Some(expected), "{key}: {info:?}");
    }
    assert!(
        matches!(
            &info["CFBundleSupportedPlatforms"],
            PlistValue::Array(items) if matches!(items.as_slice(), [PlistValue::String(_)])
        ),
        "the platform policy's key: {:?}",
        info["CFBundleSupportedPlatforms"]
    );
    assert!(
        matches!(
            &info["UIDeviceFamily"],
            PlistValue::Array(items) if matches!(items.as_slice(), [PlistValue::Integer(1), PlistValue::Integer(2)])
        ),
        "the default device family: {:?}",
        info["UIDeviceFamily"]
    );
    assert_eq!(info["LSRequiresIPhoneOS"], PlistValue::Bool(true));
    assert!(
        !info.contains_key("DTXcodeBuild") && !info.contains_key("DTPlatformBuild"),
        "no Xcode-derived key is ever synthesized: {info:?}"
    );
    entry_bytes(entries, "Payload/HelloShip.app/HelloShip")
}

/// Step (6) of the A2 pin: the upload rode the REAL `UploadBackend` trait
/// — start → resume → commit → status — carrying the IPA bytes under the
/// IOS platform, and the report records the backend's final state.
fn assert_the_upload_rode_the_real_trait(
    backend: &RecordingBackend,
    ship: &hbr_cli::ship::LinuxShipReport,
) {
    assert_eq!(
        backend.calls.lock().expect("calls").as_slice(),
        ["start", "resume", "commit", "status"]
    );
    let spec = backend.spec();
    assert_eq!(spec.file_name, "HelloShip.ipa");
    assert_eq!(spec.platform, "IOS");
    assert_eq!(
        spec.bytes,
        std::fs::read(&ship.ipa_path).expect("the ipa"),
        "the upload rides the exact IPA bytes"
    );
    let upload = ship.upload.as_ref().expect("an upload outcome");
    assert_eq!(upload.backend, "asc-api");
    assert_eq!(upload.state, DeliveryState::Complete);
    assert_eq!(upload.bytes, spec.bytes.len() as u64);
}

/// HM-102 A2 (quoted verbatim from `milestones/HM-102.md`):
///
/// > "The Linux pipeline from sources to a validated, signed IPA runs with zero macOS processes when the app has no unsupported resources (T4)."
///
/// The T2 half: the fixture app (native engines only) ships end to end
/// through the REAL seams — the census gate, the `hbr-sdk` cross-compile
/// over the `ToolDriver`, the native resource compile, the flat bundle
/// assembly, the re-seal, the IPA writer, the preflight and the
/// `UploadBackend` trait — with a ledger proving the only process the
/// run spawned is `swiftc`. The T4 half (a real swift.org toolchain and
/// a user-supplied SDK) is the ignored `ship-t4` test at the bottom of
/// this file, run by `.github/workflows/linux-ship-t4.yml`.
#[test]
fn a2_sources_to_a_validated_signed_ipa_with_zero_macos_processes() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a2-ship");
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let backend = recording_backend();

    let request = ship_request(
        &root,
        work.path(),
        &sdk_root,
        Some(backend.clone() as Arc<dyn UploadBackend>),
    );

    // The scripted step answers the one `swiftc` invocation with a REAL
    // Mach-O (the fixture builder's) created at the staged executable
    // path, relative to the invocation's cwd.
    let artifact = macho_object(b"hello from the linux ship lane").expect("the fixture builds");
    let pre_seal_digest = hbr_fs::Digest::of_bytes(&artifact).to_hex();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("HelloShip", artifact),
    ]);
    let ship = run_linux_ship(&request, &driver).expect("the Linux ship pipeline runs");

    // (1) The census gate ran first: the fixture app is ship-ready.
    assert!(ship.census.ship_ready(), "{:?}", ship.census);
    assert_eq!(ship.census.supported.len(), 2, "catalog + privacy manifest");

    // (2) The zero-macOS-process ledger: exactly one process ran and it
    //     is the cross-compiler; no macOS-only tool was even consulted.
    assert_eq!(ship.tools, vec!["swiftc".to_owned()], "{:?}", ship.tools);
    assert_eq!(ship.macos_processes, 0);
    assert_eq!(
        driver.invocations().len(),
        1,
        "the ledger and the driver agree"
    );
    assert!(
        driver.invocations()[0]
            .argv
            .iter()
            .any(|arg| arg == "arm64-apple-ios"),
        "the one invocation is the iOS device cross-compile"
    );

    // (3) The IPA is the deterministic container of the FLAT bundle:
    //     executable, plist, compiled catalog locales, the raw privacy
    //     manifest and the signature — never a Contents tree (the helper
    //     below pins each of those and hands back the sealed executable).
    assert_eq!(ship.ipa_path, work.path().join("HelloShip.ipa"));
    let entries = read_ipa(&ship.ipa_path).expect("the ipa reads back");
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let executable = assert_the_ipa_carries_the_flat_bundle(&entries, &root);

    // (4) Signed: the shipped executable verifies — the bundle identifier
    //     is the sealed identity and every page and special slot hashes.
    let verify = verify_image(&executable).expect("the sealed image parses");
    assert_eq!(verify.identifier, "dev.elcoosp.helloship");
    assert!(
        verify.mismatches.is_empty(),
        "the seal verifies: {:?}",
        verify.mismatches
    );
    assert_eq!(ship.seal.identifier, "dev.elcoosp.helloship");

    // (5) Validated: the preflight evaluated the IPA's rules and found no
    //     error-severity finding.
    assert!(ship.preflight.rules_evaluated > 0, "{:?}", ship.preflight);
    assert!(
        !ship
            .preflight
            .findings
            .iter()
            .any(|finding| finding.severity == PreflightSeverity::Error),
        "{:?}",
        ship.preflight.findings
    );

    // (6) Uploaded through the REAL trait: start → resume → commit →
    //     status, with the IPA bytes as the upload.
    assert_the_upload_rode_the_real_trait(&backend, &ship);

    // (7) The one-final-JSON report.
    let json = ship.to_json();
    assert_eq!(json["schema"], "linux-ship-report-v1");
    assert_eq!(json["macos_processes"], 0, "{json}");
    assert_eq!(json["tools"], serde_json::json!(["swiftc"]));
    // A1's Linux half: the report carries the pre-signature digest —
    // the digest of the compiled binary BEFORE the seal (the sealed
    // image's stripped bytes are not identical on an lld-shaped image).
    assert_eq!(
        json["seal"]["pre_signature_digest"],
        serde_json::json!(pre_seal_digest),
        "{json}"
    );
    // The layout the writer reported is the tree the reader reads back:
    // every file entry is in the layout, beside the directory records.
    let files: Vec<&str> = ship
        .ipa_layout
        .entries
        .iter()
        .map(String::as_str)
        .filter(|entry| !entry.ends_with('/'))
        .collect();
    assert_eq!(files, names, "the writer's layout and the reader agree");
    assert_eq!(
        json["ipa"]["entries"],
        serde_json::json!(ship.ipa_layout.entries)
    );
    assert_eq!(json["upload"]["backend"], "asc-api");
}

/// The A2 pin's "no unsupported resources" clause is a gate AHEAD of every
/// tool: the pipeline refuses the A3 tree typed and never consults the
/// seam.
#[test]
fn a2_an_unsupported_resource_stops_the_pipeline_before_any_tool_runs() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a2-unsupported");
    add_unsupported_resources(&root);
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let request = ship_request(&root, work.path(), &sdk_root, None);
    let driver = FakeDriver::new(Vec::new());

    let error = run_linux_ship(&request, &driver).expect_err("the A3 tree refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0912", "{error}");
    assert!(driver.invocations().is_empty(), "no tool ran");
    assert!(
        !work.path().join("HelloShip.ipa").exists(),
        "no IPA lands for a refused tree"
    );
}

/// The source gate: the cross-compile lane compiles exactly one Swift
/// source, so an app with two (or none) refuses typed before any tool —
/// the count rides the diagnostic.
#[test]
fn a2_the_source_count_gate_refuses_before_any_tool_runs() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a2-two-sources");
    write(
        &root.join("HelloShip/Extra.swift"),
        b"print(\"a second source\")",
    );
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let driver = FakeDriver::new(Vec::new());

    let error = run_linux_ship(&ship_request(&root, work.path(), &sdk_root, None), &driver)
        .expect_err("two sources refuse");
    let CliError::ShipSourceInvalid { app, count } = &error else {
        panic!("a typed ShipSourceInvalid, got {error:?}");
    };
    assert_eq!((app.as_str(), *count), ("HelloShip", 2));
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0914", "{error}");
    assert_eq!(error.exit_code(), 1);

    std::fs::remove_file(root.join("HelloShip/main.swift")).expect("the source removes");
    std::fs::remove_file(root.join("HelloShip/Extra.swift")).expect("the source removes");
    let error = run_linux_ship(&ship_request(&root, work.path(), &sdk_root, None), &driver)
        .expect_err("no source refuses");
    let CliError::ShipSourceInvalid { count, .. } = &error else {
        panic!("a typed ShipSourceInvalid, got {error:?}");
    };
    assert_eq!(*count, 0);
    assert!(driver.invocations().is_empty(), "no tool ever ran");
}

/// A failing cross-compiler surfaces its own seam refusal (`hbr-sdk`'s
/// registered `HBR-2608`, the tool's stderr in the detail) — never a
/// silent drop and never an IPA.
#[test]
fn a2_a_failing_cross_compile_surfaces_the_seam_refusal() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a2-failing-swiftc");
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let backend = recording_backend();
    let request = ship_request(
        &root,
        work.path(),
        &sdk_root,
        Some(backend.clone() as Arc<dyn UploadBackend>),
    );
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swiftc"],
        ToolResponse::plain(2, Vec::new(), b"error: no such module 'Foundation'"),
    )]);

    let error = run_linux_ship(&request, &driver).expect_err("the failing swiftc refuses");
    let CliError::Failure(diagnostic) = &error else {
        panic!("the sdk's own registered refusal, got {error:?}");
    };
    assert_eq!(diagnostic.code().to_string(), "HBR-2608", "{diagnostic:?}");
    assert!(
        diagnostic.message().contains("no such module"),
        "{}",
        diagnostic.message()
    );
    assert_eq!(driver.invocations().len(), 1, "the one invocation ran");
    assert!(
        backend.calls.lock().expect("calls").is_empty(),
        "no upload was ever started"
    );
}

/// Without an explicit backend the run stops at the validated, signed
/// IPA: uploading is an outward action, never a side effect.
#[test]
fn a2_without_a_backend_the_run_stops_at_the_validated_ipa() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a2-no-upload");
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            "HelloShip",
            macho_object(b"a second staged executable").expect("the fixture builds"),
        ),
    ]);

    let ship = run_linux_ship(&ship_request(&root, work.path(), &sdk_root, None), &driver)
        .expect("the pipeline runs to the IPA");
    assert!(ship.upload.is_none(), "{:?}", ship.upload);
    assert!(ship.to_json()["upload"].is_null());
    assert!(ship.ipa_path.is_file(), "{}", ship.ipa_path.display());
    assert_eq!(ship.macos_processes, 0);
}

/// A1's pre-signature digest is the digest of the binary BEFORE the
/// seal, not a lossy strip of the sealed one. `ld64.lld` writes
/// `__LINKEDIT.vmsize == filesize` (unaligned); the seal resizes
/// `__LINKEDIT` to the 16 KiB page, so `strip_signature` of the sealed
/// image restores `vmsize` page-aligned — a different image. The digest
/// the pipeline reports must be the pre-seal binary's.
#[test]
fn a1_the_pre_signature_digest_is_the_binary_before_sealing() {
    use hbr_cli::ship::run_linux_ship;

    let root = install_fixture("a1-pre-seal");
    let (_cache, sdk_root) = imported_sdk();
    let work = tempfile::tempdir().expect("the work dir creates");
    let artifact = lld_shaped_executable(b"an lld-shaped executable");
    let artifact_digest = hbr_fs::Digest::of_bytes(&artifact).to_hex();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("HelloShip", artifact),
    ]);

    let ship = run_linux_ship(&ship_request(&root, work.path(), &sdk_root, None), &driver)
        .expect("the pipeline runs");
    assert_eq!(
        ship.pre_signature_digest, artifact_digest,
        "the pre-signature digest is taken before the seal"
    );
    assert_eq!(
        ship.to_json()["seal"]["pre_signature_digest"],
        serde_json::json!(artifact_digest)
    );
    // The lossy strip of the sealed image really does differ: the bug
    // this test guards is observable on the lld shape.
    let sealed = entry_bytes(
        &read_ipa(&ship.ipa_path).expect("the ipa reads back"),
        "Payload/HelloShip.app/HelloShip",
    );
    assert_ne!(
        hbr_dist::identity::pre_signature_digest(&sealed).expect("the sealed image digests"),
        artifact_digest,
        "stripping the sealed lld image is not byte-identical to the pre-seal image"
    );
}

/// The (same pin, T4 clause) "…runs with zero macOS processes… (T4)":
///
/// > "The Linux pipeline from sources to a validated, signed IPA runs with zero macOS processes when the app has no unsupported resources (T4)."
///
/// The REAL toolchain half: the `RealDriver` runs the Linux swift.org
/// `swiftc` against a user-supplied iPhoneOS SDK (`HBR_SDK_ROOT`, an
/// imported SDK root) and the whole pipeline runs unchanged. Ignored —
/// `.github/workflows/linux-ship-t4.yml` runs it where the SDK exists.
#[cfg(feature = "ship-t4")]
#[test]
#[ignore = "T4: needs HBR_SDK_ROOT (an imported iPhoneOS SDK) and a swift.org toolchain on PATH"]
fn a2_t4_the_real_toolchain_ships_the_fixture_app() {
    let (_work, ship) = ship_with_the_real_toolchain("a2-t4");
    assert_eq!(ship.tools, vec!["swiftc".to_owned()], "{:?}", ship.tools);
    assert_eq!(ship.macos_processes, 0);
    assert!(ship.compile.output_bytes > 0);
    let entries = read_ipa(&ship.ipa_path).expect("the ipa reads back");
    let executable = entry_bytes(&entries, "Payload/HelloShip.app/HelloShip");
    assert!(!executable.is_empty(), "the real executable rides the IPA");
    let verify = verify_image(&executable).expect("the real image's seal parses");
    assert!(verify.mismatches.is_empty(), "{:?}", verify.mismatches);
    assert!(
        ship.preflight
            .findings
            .iter()
            .all(|finding| finding.severity != PreflightSeverity::Error),
        "{:?}",
        ship.preflight.findings
    );
}

/// The T4 lane's real run: the fixture app shipped over the `RealDriver`
/// with the imported SDK (`HBR_SDK_ROOT`) and the `swift` on `PATH`; the
/// probe's `swift --version` first line is the matrix's input.
// The callers are all `#[cfg(feature = "ship-t4")]` T4 pins; gating the
// helper too keeps the G7 1.90 check (which runs without the feature)
// from seeing it as dead code (the session-126 handoff micro-debt).
#[cfg(feature = "ship-t4")]
fn ship_with_the_real_toolchain(
    label: &str,
) -> (tempfile::TempDir, hbr_cli::ship::LinuxShipReport) {
    use hbr_cli::ship::{LinuxShipRequest, run_linux_ship};
    use hbr_exec::{RealDriver, ToolDriver};

    let sdk_root = PathBuf::from(
        std::env::var_os("HBR_SDK_ROOT").expect("HBR_SDK_ROOT names the imported SDK root"),
    );
    let resource_root = std::env::var_os("HBR_SWIFT_RESOURCE_DIR").map(PathBuf::from);
    let root = install_fixture(label);
    let work = tempfile::tempdir().expect("the work dir creates");
    let driver = RealDriver::new();
    let probe = hbr_exec::ToolRequest::new(&["swift", "--version"], work.path(), "ship-probe");
    let swift_version =
        String::from_utf8_lossy(&driver.run(&probe).expect("swift --version").stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
    let request = LinuxShipRequest {
        root: &root,
        app: "HelloShip",
        name: "HelloShip",
        bundle_identifier: "dev.elcoosp.helloship",
        version: "1.0.0",
        build: "1",
        min_os: "17.0",
        sdk_root: &sdk_root,
        swift_resource_dir: resource_root.as_deref(),
        swift_version: &swift_version,
        work_dir: work.path(),
        as_of: "2026-12-16",
        upload: None,
    };
    let ship = run_linux_ship(&request, &driver).expect("the real lane ships");
    (work, ship)
}

/// HM-102 A1 (quoted verbatim from `milestones/HM-102.md`):
///
/// > "For the fixture app the pre-signature binary digest from a Linux host equals the macOS host's (T4 comparison job)."
///
/// The macOS reference half: the macOS job of
/// `.github/workflows/linux-ship-t4.yml` ships the fixture app with the
/// host's real toolchain and writes the pre-signature digest to
/// `HBR_REFERENCE_DIGEST` — the artifact the Linux job compares against.
#[cfg(feature = "ship-t4")]
#[cfg(target_os = "macos")]
#[test]
#[ignore = "T4: the macOS reference job of linux-ship-t4.yml only (HBR_REFERENCE_DIGEST names the output file)"]
fn a1_t4_the_macos_reference_digest() {
    let (_work, ship) = ship_with_the_real_toolchain("a1-macos");
    let output = PathBuf::from(
        std::env::var_os("HBR_REFERENCE_DIGEST")
            .expect("HBR_REFERENCE_DIGEST names the output file"),
    );
    std::fs::write(&output, format!("{}\n", ship.pre_signature_digest))
        .expect("the reference digest writes");
}

/// A1's Linux half: the same fixture app shipped by the Linux
/// swift.org toolchain digests, through the real
/// `hbr_dist::identity::require_identity` gate, to the macOS reference.
#[cfg(feature = "ship-t4")]
#[cfg(target_os = "linux")]
#[test]
#[ignore = "T4: needs HBR_REFERENCE_DIGEST (the macOS job's artifact), HBR_SDK_ROOT and a swift.org toolchain"]
fn a1_t4_the_linux_digest_equals_the_macos_reference() {
    let reference = std::fs::read_to_string(PathBuf::from(
        std::env::var_os("HBR_REFERENCE_DIGEST")
            .expect("HBR_REFERENCE_DIGEST names the macOS artifact"),
    ))
    .expect("the reference reads")
    .trim()
    .to_owned();
    let (_work, ship) = ship_with_the_real_toolchain("a1-linux");
    let comparison = hbr_dist::identity::require_identity(&ship.pre_signature_digest, &reference)
        .expect("A1: the Linux digest equals the macOS reference");
    assert!(comparison.identical);
}

/// A1's host-path invariance leg (quoted verbatim from
/// `milestones/HM-102.md`):
///
/// > "For the fixture app the pre-signature binary digest from a Linux host equals the macOS host's (T4 comparison job)."
///
/// The digest is a function of the compiled image alone, never of the
/// host paths that produced it: two runs of the same fixture app from
/// different scratch roots (different source path, work dir and output
/// path) digest identically. The measured A1 mismatch is the compiler
/// and linker lineage (`docs/linux-ship.md`, Residual), not a leaked
/// path.
#[cfg(feature = "ship-t4")]
#[test]
#[ignore = "T4: needs HBR_SDK_ROOT (an imported iPhoneOS SDK) and a swift.org toolchain on PATH"]
fn a1_t4_the_digest_is_invariant_to_host_paths() {
    let (_work_a, first) = ship_with_the_real_toolchain("a1-path-a");
    let (_work_b, second) = ship_with_the_real_toolchain("a1-path-with-a-longer-label");
    assert_eq!(
        first.pre_signature_digest, second.pre_signature_digest,
        "the pre-signature digest is host-path invariant"
    );
}
