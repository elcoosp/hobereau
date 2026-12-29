//! The HM-118 fuzz-program manager: the machine-readable manifest binding
//! every untrusted-input parser to its cargo-fuzz target (A1), the parser-
//! crate detector, the repository check (`cargo xtask fuzz-check`) and the
//! stable corpus replay the example and the pins tests run on Linux (the
//! libFuzzer runs themselves are the nightly/PR-smoke CI lanes).
//!
//! # Layout
//!
//! - [`load_manifest`]: parse and validate `fuzz/manifest.toml`.
//! - [`detect_parser_crates`]: the deterministic scan that finds every
//!   workspace crate exposing public untrusted-input entry points
//!   (`parse*`/`decode*`/`load`/`from_str`/`from_bytes`/`read_*` over
//!   in-memory bytes or paths).
//! - [`check`]: the A1 repository check — coverage (a new parser without a
//!   target fails), target assets (the fuzz target file really exercises
//!   the declared entry symbols), the A2 limits test (the declared test
//!   file exists and quotes the A2 pin verbatim) and the A4 seed corpora
//!   (checked in, non-empty, minimized).
//! - [`replay_target`]/[`replay_seed`]: every seed of one target parsed
//!   through the target's real public seam on stable (the fuzz target's
//!   exact call sites) — the Linux-runnable fake for the libFuzzer run.
//!
//! All failures map to the registered `HBR-1004` (a check failed) through
//! [`crate::error::XtaskError::diagnostic`], following the HM-32/HM-33/
//! HM-39 infra precedent: HM-118's front matter allocates no diagnostic
//! block, codes are never reused or renumbered, and the allocation
//! question rides the PR drift section.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{XtaskError, XtaskResult, io_repo};

/// The verbatim HM-118 A2 pin: every manifest-declared limits test must
/// quote this line (the check enforces it, so the property can never
/// silently lose its test).
pub const A2_PIN: &str =
    "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests).";

/// The manifest schema this module parses (versioned, additive).
pub const MANIFEST_SCHEMA: &str = "hbr-fuzz-manifest-v1";

/// A seed larger than this is not minimized (A4); the check refuses it.
pub const MAX_SEED_BYTES: u64 = 4096;

/// The checked-in manifest: the fuzz targets (one per untrusted-input
/// parser family) and the allowlist of parser crates that deliberately
/// carry no target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzManifest {
    /// The cargo-fuzz targets, in manifest order.
    pub targets: Vec<FuzzTarget>,
    /// Parser crates with a recorded no-target reason.
    pub allowlist: Vec<AllowlistedCrate>,
}

/// One cargo-fuzz target and the seams it exercises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzTarget {
    /// The target name (`fuzz/fuzz_targets/<name>.rs`, the `[[bin]]` name
    /// and the corpus directory stem).
    pub name: String,
    /// The workspace crates the target's entry symbols belong to.
    pub crates: Vec<String>,
    /// The public entry symbols the target file must exercise (the check
    /// greps them in the target file).
    pub entries: Vec<String>,
    /// The crate-relative test file that quotes the A2 pin and proves the
    /// limits enforcement.
    pub limits_test: PathBuf,
    /// The checked-in seed corpus directory (`fuzz/`-relative).
    pub corpora: PathBuf,
}

/// One allowlisted parser crate: deliberately no target, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowlistedCrate {
    /// The workspace crate name.
    pub name: String,
    /// The one-line reason (reviewed in the PR drift section).
    pub reason: String,
}

/// The summary the check reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzReport {
    /// Targets checked (each with target file, limits test and corpus).
    pub targets_checked: usize,
    /// Crates covered by at least one target.
    pub covered_crates: usize,
    /// Crates allowlisted with a recorded reason.
    pub allowlisted_crates: usize,
    /// Crates the detector flagged as parser crates.
    pub detected_parser_crates: usize,
    /// Seed files found across all corpora.
    pub seeds: usize,
    /// The largest seed in bytes (the minimization witness, A4).
    pub max_seed_bytes: u64,
}

#[derive(Deserialize)]
struct ManifestFile {
    schema: String,
    #[serde(default)]
    target: Vec<TargetToml>,
    #[serde(default)]
    allowlist: Vec<AllowToml>,
}

#[derive(Deserialize)]
struct TargetToml {
    name: String,
    crates: Vec<String>,
    entries: Vec<String>,
    limits_test: PathBuf,
    corpora: PathBuf,
}

#[derive(Deserialize)]
struct AllowToml {
    #[serde(rename = "crate")]
    crate_name: String,
    reason: String,
}

/// Loads and validates `fuzz/manifest.toml` against the repo root.
///
/// # Errors
///
/// [`XtaskError::Fuzz`] when the file is unreadable, the schema is not
/// [`MANIFEST_SCHEMA`], a target name or entry is empty, names are not
/// unique, or an allowlist entry carries an empty reason.
pub fn load_manifest(root: &Path) -> XtaskResult<FuzzManifest> {
    let path = root.join("fuzz/manifest.toml");
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let file: ManifestFile = toml::from_str(&text).map_err(|error| XtaskError::Fuzz {
        check: "manifest".to_owned(),
        detail: format!("{} does not parse: {error}", path.display()),
    })?;
    if file.schema != MANIFEST_SCHEMA {
        return Err(XtaskError::Fuzz {
            check: "manifest".to_owned(),
            detail: format!(
                "schema {} is not the supported {}",
                file.schema, MANIFEST_SCHEMA
            ),
        });
    }
    let mut targets = Vec::with_capacity(file.target.len());
    let mut seen = BTreeSet::new();
    for target in file.target {
        if target.name.is_empty() {
            return Err(XtaskError::Fuzz {
                check: "manifest".to_owned(),
                detail: "a target has an empty name".to_owned(),
            });
        }
        if !seen.insert(target.name.clone()) {
            return Err(XtaskError::Fuzz {
                check: "manifest".to_owned(),
                detail: format!("target {} is declared twice", target.name),
            });
        }
        if target.entries.is_empty() {
            return Err(XtaskError::Fuzz {
                check: "manifest".to_owned(),
                detail: format!("target {} declares no entry symbols", target.name),
            });
        }
        if target.crates.is_empty() {
            return Err(XtaskError::Fuzz {
                check: "manifest".to_owned(),
                detail: format!("target {} declares no crates", target.name),
            });
        }
        targets.push(FuzzTarget {
            name: target.name,
            crates: target.crates,
            entries: target.entries,
            limits_test: target.limits_test,
            corpora: target.corpora,
        });
    }
    if targets.is_empty() {
        return Err(XtaskError::Fuzz {
            check: "manifest".to_owned(),
            detail: "the manifest declares no targets".to_owned(),
        });
    }
    let mut allowlist = Vec::with_capacity(file.allowlist.len());
    for entry in file.allowlist {
        if entry.crate_name.is_empty() || entry.reason.is_empty() {
            return Err(XtaskError::Fuzz {
                check: "manifest".to_owned(),
                detail: "an allowlist entry has an empty crate or reason".to_owned(),
            });
        }
        allowlist.push(AllowlistedCrate {
            name: entry.crate_name,
            reason: entry.reason,
        });
    }
    Ok(FuzzManifest { targets, allowlist })
}

/// The entry-point prefixes the detector counts as untrusted-input parse
/// seams (public functions taking in-memory bytes, text or paths).
const PARSER_ENTRY_PREFIXES: [&str; 6] =
    ["parse", "decode", "load", "from_str", "from_bytes", "read_"];

/// Scans `crates/*/src/**/*.rs` for public parser entry points and returns
/// the crate names that expose at least one. Deterministic: a lexical scan
/// for `pub fn` items whose name starts with one of the
/// the parser-entry prefixes — the same lexical convention the fuzz
/// targets exercise.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a source file cannot be read.
pub fn detect_parser_crates(root: &Path) -> XtaskResult<BTreeSet<String>> {
    let crates_dir = root.join("crates");
    let mut detected = BTreeSet::new();
    let mut crate_dirs: Vec<PathBuf> = std::fs::read_dir(&crates_dir)
        .map_err(|source| io_repo(&crates_dir, source))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    crate_dirs.sort();
    for crate_dir in crate_dirs {
        let Some(name) = crate_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if scan_crate_for_parser_entries(&crate_dir)? {
            detected.insert(name.to_owned());
        }
    }
    Ok(detected)
}

/// Walks one crate's `src/` tree and reports whether any file declares a
/// public parser entry point.
fn scan_crate_for_parser_entries(crate_dir: &Path) -> XtaskResult<bool> {
    let src = crate_dir.join("src");
    let mut stack = vec![src];
    let mut found = false;
    while let Some(dir) = stack.pop() {
        // A crate without src/ (or an unreadable auxiliary tree) is
        // simply not a parser crate.
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && file_declares_parser_entry(&path)?
            {
                found = true;
            }
        }
    }
    Ok(found)
}

/// The lexical test for one source file: any `pub fn` whose name starts
/// with a parser-entry prefix.
fn file_declares_parser_entry(path: &Path) -> XtaskResult<bool> {
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    Ok(text.lines().any(|line| {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("pub fn ") else {
            return false;
        };
        let name = rest
            .split(|character: char| {
                character == '(' || character == '<' || character.is_whitespace()
            })
            .next()
            .unwrap_or_default();
        PARSER_ENTRY_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    }))
}

/// The HM-118 repository check (A1, A2, A4): the manifest's coverage is
/// complete, every target's assets are real, every declared limits test
/// quotes the A2 pin, and every seed corpus is checked in and minimized.
///
/// # Errors
///
/// [`XtaskError::Fuzz`] naming the failing check and the offending
/// targets/crates.
pub fn check(root: &Path) -> XtaskResult<FuzzReport> {
    let manifest = load_manifest(root)?;
    let detected = detect_parser_crates(root)?;

    let mut covered = BTreeSet::new();
    for target in &manifest.targets {
        for crate_name in &target.crates {
            covered.insert(crate_name.clone());
        }
    }

    // A1: every detected parser crate is covered by a target or recorded
    // in the allowlist — a new parser without a target fails right here.
    let uncovered = coverage_violations(&manifest, &detected);
    if !uncovered.is_empty() {
        return Err(XtaskError::Fuzz {
            check: "coverage".to_owned(),
            detail: format!(
                "parser crates without a fuzz target or allowlist reason: {} — \
                 add a cargo-fuzz target under fuzz/ (with limits test and seed \
                 corpus) and a fuzz/manifest.toml entry",
                uncovered.join(", ")
            ),
        });
    }
    // Manifest hygiene: a stale allowlist entry (a crate the detector no
    // longer flags, or one a target already covers) must be removed.
    let stale = stale_allowlist_entries(&manifest, &detected);
    if !stale.is_empty() {
        return Err(XtaskError::Fuzz {
            check: "manifest".to_owned(),
            detail: format!(
                "stale allowlist entries (not detected, or already covered): {}",
                stale.join(", ")
            ),
        });
    }

    let fuzz_cargo_toml = std::fs::read_to_string(root.join("fuzz/Cargo.toml"))
        .map_err(|source| io_repo(&root.join("fuzz/Cargo.toml"), source))?;
    let mut seeds = 0_usize;
    let mut max_seed_bytes = 0_u64;
    for target in &manifest.targets {
        check_target_assets(root, target, &fuzz_cargo_toml)?;
        let (target_seeds, target_max) = check_corpora(root, target)?;
        seeds += target_seeds;
        max_seed_bytes = max_seed_bytes.max(target_max);
    }

    Ok(FuzzReport {
        targets_checked: manifest.targets.len(),
        covered_crates: covered.len(),
        allowlisted_crates: manifest.allowlist.len(),
        detected_parser_crates: detected.len(),
        seeds,
        max_seed_bytes,
    })
}

/// The A1 violation set: detected parser crates neither covered by a
/// target nor recorded in the allowlist (a new parser without a target
/// lands here). Pure: unit-testable without a repository.
#[must_use]
pub fn coverage_violations(manifest: &FuzzManifest, detected: &BTreeSet<String>) -> Vec<String> {
    let covered: BTreeSet<&String> = manifest
        .targets
        .iter()
        .flat_map(|target| target.crates.iter())
        .collect();
    detected
        .iter()
        .filter(|crate_name| {
            !covered.contains(*crate_name)
                && !manifest
                    .allowlist
                    .iter()
                    .any(|entry| &entry.name == *crate_name)
        })
        .cloned()
        .collect()
}

/// The stale-allowlist violation set: allowlist entries the detector no
/// longer flags, or that a target already covers. Pure.
#[must_use]
pub fn stale_allowlist_entries(
    manifest: &FuzzManifest,
    detected: &BTreeSet<String>,
) -> Vec<String> {
    let covered: BTreeSet<&String> = manifest
        .targets
        .iter()
        .flat_map(|target| target.crates.iter())
        .collect();
    manifest
        .allowlist
        .iter()
        .filter(|entry| !detected.contains(&entry.name) || covered.contains(&entry.name))
        .map(|entry| entry.name.clone())
        .collect()
}

/// Verifies one target's assets: the fuzz target file exists and
/// exercises every declared entry symbol; the `[[bin]]` is declared; the
/// limits test exists and quotes the A2 pin verbatim (A2).
fn check_target_assets(root: &Path, target: &FuzzTarget, fuzz_cargo_toml: &str) -> XtaskResult<()> {
    let target_path = root
        .join("fuzz")
        .join("fuzz_targets")
        .join(format!("{}.rs", target.name));
    let target_text =
        std::fs::read_to_string(&target_path).map_err(|source| io_repo(&target_path, source))?;
    for entry in &target.entries {
        if !target_text.contains(entry) {
            return Err(XtaskError::Fuzz {
                check: "target-assets".to_owned(),
                detail: format!(
                    "fuzz target {} does not exercise the declared entry {entry}",
                    target.name
                ),
            });
        }
    }
    if !fuzz_cargo_toml.contains(&format!("name = \"{}\"", target.name)) {
        return Err(XtaskError::Fuzz {
            check: "target-assets".to_owned(),
            detail: format!(
                "fuzz/Cargo.toml declares no [[bin]] for target {}",
                target.name
            ),
        });
    }
    let limits_path = root.join(&target.limits_test);
    let limits_text =
        std::fs::read_to_string(&limits_path).map_err(|source| io_repo(&limits_path, source))?;
    if !limits_text.contains(A2_PIN) {
        return Err(XtaskError::Fuzz {
            check: "limits-test".to_owned(),
            detail: format!(
                "limits test {} does not quote the HM-118 A2 pin verbatim",
                target.limits_test.display()
            ),
        });
    }
    Ok(())
}

/// Verifies one target's seed corpus (A4): checked in, non-empty, every
/// seed at most [`MAX_SEED_BYTES`]. Returns the seed count and the largest
/// seed.
fn check_corpora(root: &Path, target: &FuzzTarget) -> XtaskResult<(usize, u64)> {
    let corpora = root.join("fuzz").join(&target.corpora);
    let entries = std::fs::read_dir(&corpora).map_err(|source| io_repo(&corpora, source))?;
    let mut count = 0_usize;
    let mut max = 0_u64;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let len = entry
            .metadata()
            .map_err(|source| io_repo(&path, source))?
            .len();
        if len > MAX_SEED_BYTES {
            return Err(XtaskError::Fuzz {
                check: "corpora".to_owned(),
                detail: format!(
                    "seed {} is {len} bytes over the {}-byte minimization cap",
                    path.display(),
                    MAX_SEED_BYTES
                ),
            });
        }
        count += 1;
        max = max.max(len);
    }
    if count == 0 {
        return Err(XtaskError::Fuzz {
            check: "corpora".to_owned(),
            detail: format!("seed corpus {} is empty", target.corpora.display()),
        });
    }
    Ok((count, max))
}

/// Replays every seed of one target through the target's real public seam
/// on stable (the exact call sites the cargo-fuzz target runs under
/// libFuzzer). Returns the number of seeds replayed.
///
/// # Errors
///
/// [`XtaskError::Fuzz`] for an unknown target name or an unreadable seed.
pub fn replay_target(root: &Path, name: &str) -> XtaskResult<usize> {
    let manifest = load_manifest(root)?;
    let Some(target) = manifest.targets.iter().find(|target| target.name == name) else {
        return Err(XtaskError::Fuzz {
            check: "replay".to_owned(),
            detail: format!("unknown fuzz target {name}"),
        });
    };
    let corpora = root.join("fuzz").join(&target.corpora);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&corpora)
        .map_err(|source| io_repo(&corpora, source))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    paths.sort();
    for path in &paths {
        let data = std::fs::read(path).map_err(|source| io_repo(path, source))?;
        replay_seed(name, &data)?;
    }
    Ok(paths.len())
}

/// Parses one seed through the real public seam of the named target —
/// the same call the libFuzzer harness makes. Every outcome (a successful
/// parse or the parser's typed refusal) is fine; the property under fuzz
/// is "returns, never panics or aborts".
///
/// # Errors
///
/// [`XtaskError::Fuzz`] for an unknown target name.
pub fn replay_seed(name: &str, data: &[u8]) -> XtaskResult<()> {
    let text = std::str::from_utf8(data).ok();
    match name {
        "pbxproj" => {
            if let Some(text) = text {
                let limits = hbr_pbxproj::ParseLimits::default();
                let _ = hbr_pbxproj::parse(text, "fuzz.pbxproj", &limits);
            }
        }
        "xcconfig" => {
            if let Some(text) = text {
                let _ = hbr_xcconfig::parse_str(text, "fuzz.xcconfig");
            }
        }
        "plists" => {
            if data.starts_with(b"bplist00") {
                let _ = hbr_resources::parse_binary_plist(data, Path::new("fuzz.plist"));
            } else if let Some(text) = text {
                let _ = hbr_pbxproj::parse_value(text);
                let _ = hbr_bundle::parse_info_plist_xml(data);
            }
        }
        "package_swift" => {
            if let Some(text) = text {
                let _ = hbr_swiftpm::parse_manifest(text);
            }
        }
        "depfile" => {
            if let Some(text) = text {
                let config = hbr_graph::DiscoveryConfig::new(".");
                let parser = hbr_graph::DepfileParser::new(config);
                let _ = parser.parse(text);
            }
        }
        "cas_pack" => replay_cas_pack(data)?,
        "daemon_frames" => {
            let mut reader = std::io::Cursor::new(data);
            let mut scratch = Vec::new();
            let _ = hbr_daemon::proto::read_frame(&mut reader, &mut scratch);
        }
        "export_options" => {
            let _ = hbr_dist::export_options::parse_export_options(data);
        }
        "xcstrings" => {
            if let Some(text) = text {
                let options = hbr_resources::CatalogCompileOptions::default();
                let _ = hbr_resources::compile_catalog(
                    text,
                    Path::new("Localizable.xcstrings"),
                    &options,
                );
            }
        }
        "jsonrpc_framing" => {
            if data.starts_with(b"Content-Length:") {
                let mut reader = std::io::Cursor::new(data);
                let _ = hbr_bsp::rpc::read_message(&mut reader);
            } else if let Some(text) = text {
                let mut reader = std::io::BufReader::new(std::io::Cursor::new(text.as_bytes()));
                let _ = hbr_mcp::rpc::read_message(&mut reader);
            }
        }
        "registry_loader" => {
            if let Some(text) = text {
                let _ = hbr_diag::Registry::load(text);
            }
        }
        "code_signature" => {
            let _ = hbr_sign::blob::SuperBlob::parse(data);
        }
        "reapi_digest" => {
            if let Some(text) = text {
                let function = hbr_remote::digest::DigestFunction::parse_name(text)
                    .unwrap_or(hbr_remote::digest::DigestFunction::Sha256);
                let _ = hbr_remote::digest::RemoteDigest::of(function, data);
            }
        }
        "link_formats" => {
            let _ = hbr_link::read_archive(data);
            let _ = hbr_link::read_fat(data);
            let _ = hbr_link::decode_dependency_info(data);
        }
        "yamlish" => {
            if let Some(text) = text {
                let _ = hbr_import::yamlish::parse(text);
            }
        }
        "settings_values" => {
            if let Some(text) = text {
                replay_settings_values(text);
            }
        }
        "swiftpm_dump" => {
            if let Some(text) = text
                && let Ok(description) = hbr_swiftpm::PackageDescription::from_json(text)
            {
                let _ = description.into_manifest();
            }
        }
        "plist_readers" => {
            let _ = hbr_toolchain::plist::parse_xml_plist(data);
            if let Some(text) = text {
                let _ = hbr_resources::parse_xml_plist(text, Path::new("fuzz.plist"));
            }
            let _ = hbr_swiftpm::XcFramework::from_plist(data);
            let _ = hbr_bundle::parse_info_plist_xml(data);
        }
        "xcresult" => {
            if let Some(text) = text {
                let _ = hbr_test::parse_xcresult_summary(text);
            }
        }
        "cpio_pbzx" => replay_cpio_pbzx(data),
        "bundle_settings" => {
            if let Some(text) = text {
                replay_bundle_settings(text);
            }
        }
        other => {
            return Err(XtaskError::Fuzz {
                check: "replay".to_owned(),
                detail: format!("unknown fuzz target {other}"),
            });
        }
    }
    Ok(())
}

/// Replays the bogus pack segment and the append/read round-trip of the
/// `cas_pack` target.
fn replay_cas_pack(data: &[u8]) -> XtaskResult<()> {
    let cache = tempfile::tempdir().map_err(|error| XtaskError::Fuzz {
        check: "replay".to_owned(),
        detail: format!("the replay tempdir failed: {error}"),
    })?;
    let pack_root = cache.path().join("pack").join("v1");
    std::fs::create_dir_all(&pack_root).map_err(|error| XtaskError::Fuzz {
        check: "replay".to_owned(),
        detail: format!("the replay pack layout failed: {error}"),
    })?;
    let segment = pack_root.join("pack-000001.pack");
    std::fs::write(&segment, data).map_err(|error| XtaskError::Fuzz {
        check: "replay".to_owned(),
        detail: format!("the replay segment write failed: {error}"),
    })?;
    let _ = hbr_cas::PackStore::open(cache.path());
    let store_dir = tempfile::tempdir().map_err(|error| XtaskError::Fuzz {
        check: "replay".to_owned(),
        detail: format!("the replay tempdir failed: {error}"),
    })?;
    if let Ok(mut store) = hbr_cas::PackStore::open(store_dir.path()) {
        let digest = hbr_cas::Digest::of_bytes(data);
        if store.append(&[(&digest, data)]).is_ok() {
            let _ = store.get(&digest);
        }
    }
    Ok(())
}

/// Replays the compile settings-value path of the `settings_values`
/// target (the WMO mode and warning-enum value tables).
fn replay_settings_values(text: &str) {
    let mut settings = BTreeMap::new();
    for setting in [
        "SWIFT_COMPILATION_MODE",
        "SWIFT_OPTIMIZATION_LEVEL",
        "SWIFT_VERSION",
        "SWIFT_STRICT_CONCURRENCY",
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
        "GCC_OPTIMIZATION_LEVEL",
        "GCC_GENERATE_DEBUGGING_SYMBOLS",
        "DEBUG_INFORMATION_FORMAT",
        "ENABLE_TESTABILITY",
        "GCC_TREAT_WARNINGS_AS_ERRORS",
        "GCC_WARN_ABOUT_RETURN_TYPE",
        "CLANG_WARN_UNREACHABLE_CODE",
        "CLANG_WARN_ENUM_CONVERSION",
        "GCC_WARN_UNUSED_VARIABLE",
        "LLVM_LTO",
        "ENABLE_ADDRESS_SANITIZER",
        "GCC_PREPROCESSOR_DEFINITIONS",
        "OTHER_SWIFT_FLAGS",
    ] {
        settings.insert(setting.to_owned(), text.to_owned());
    }
    let sources = ["Sources/Fuzz/Fuzz.swift".to_owned()];
    let _ = hbr_compile::swift_compile_argv(
        Path::new("."),
        None,
        hbr_compile::SwiftCompilePlan {
            module_name: "Fuzz",
            module_dir: "build/Fuzz",
            sources: &sources,
            triple: "arm64-apple-macos13.0",
            min_os: "13.0",
            settings: &settings,
            toolchain_fingerprint: "fuzz",
            parse_as_library: true,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        },
    );
    let _ = hbr_compile::clang_compile_argv(
        Path::new("."),
        None,
        hbr_compile::ClangCompilePlan {
            language: "c",
            source: "Sources/Fuzz/Fuzz.c",
            output: "build/Fuzz/Fuzz.o",
            dep_file: "build/Fuzz/Fuzz.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings,
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: hbr_compile::LinkBackend::Ld64,
        },
    );
    let _ = hbr_compile::classify_setting(text);
    let _ = hbr_compile::settings_notices(&settings);
}

/// Replays the canonical build-settings expansion of the
/// `bundle_settings` target.
fn replay_bundle_settings(text: &str) {
    let mut stack = hbr_model::SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("INFOPLIST_FILE".to_owned(), text.to_owned()),
            ("PRODUCT_BUNDLE_IDENTIFIER".to_owned(), text.to_owned()),
            ("PRODUCT_NAME".to_owned(), text.to_owned()),
            ("TARGETED_DEVICE_FAMILY".to_owned(), text.to_owned()),
            ("KEY".to_owned(), text.to_owned()),
        ]),
    );
    let _ = stack.expand(text);
    let _ = stack.resolve("INFOPLIST_FILE");
    let _ = stack.resolve("PRODUCT_BUNDLE_IDENTIFIER");
    let _ = stack.resolve("KEY");
}

/// Replays the XIP payload readers of the `cpio_pbzx` target.
fn replay_cpio_pbzx(data: &[u8]) {
    let mut sink = std::io::sink();
    let _ = hbr_sdk::pbzx::decode(&mut std::io::Cursor::new(data), &mut sink);
    let mut reader = hbr_sdk::CpioReader::new(std::io::Cursor::new(data));
    for _ in 0..1024 {
        match reader.next_entry() {
            Ok(Some(_)) => {}
            _ => break,
        }
    }
}
