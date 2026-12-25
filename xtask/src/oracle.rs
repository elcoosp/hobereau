//! The HM-39 settings oracle (`cargo xtask oracle`): the recorded
//! `xcodebuild -showBuildSettings -json` captures, the parity engine that
//! compares them against the `hbr-model` resolution of the same tuples,
//! the shrink-only ratchet file and the one-command refresh.
//!
//! HM-39's goal: "compare resolved settings with `xcodebuild
//! -showBuildSettings -json` captures, checked in as fixtures so Linux
//! T2 enforces parity."
//!
//! HM-39 A1: "For every captured tuple, resolved values equal the oracle
//! for all non-allowlisted keys, or the key is listed in the ratchet
//! file." — enforced by [`diff`]: every captured key is classified
//! (matched, allowlisted, ratcheted, regression) and the parity verdict
//! fails exactly on non-allowlisted mismatches no ratchet entry covers.
//!
//! HM-39 A2: "The ratchet file can only shrink: CI fails when a
//! previously matching key regresses." — enforced by the [`Ratchet`]
//! contract: [`Ratchet::ratchet`] is the only way an entry enters (a
//! human consciously accepting a mismatch, in a reviewed change),
//! [`refresh`] removes the keys that now match and never adds one, and
//! [`diff`] reports every non-covered mismatch as a regression (a
//! matching key is never a ratchet entry, so any non-covered mismatch is
//! a regression against the ratchet state).
//!
//! HM-39 A3: "Captures record Xcode version, build number and SDK version
//! and refresh with one command." — the capture schema carries the three
//! stamps ([`CaptureStamps`], fail-closed in [`parse_capture`]) and
//! [`refresh`] is the one command: probe `xcodebuild -version` for the
//! version/build stamps, capture `xcodebuild -showBuildSettings -json`
//! per tuple, record the SDK version from the capture's own resolved
//! `SDK_VERSION`, then shrink the ratchet. The refresh needs the real
//! `xcodebuild`, so it runs on the nightly macOS job
//! (`.github/workflows/macos.yml`); a host without `xcodebuild` refuses
//! with an honest verdict (the corpus A1 pattern).
//!
//! Every process spawn rides the [`hbr_exec`] seam (HM-07 A1): the
//! [`crate::release::Runner`] alias is the one execution point — the
//! [`hbr_exec::RealDriver`] in production and on macOS CI, a scripted
//! fake in T2 tests. The resolution side is the real `hbr-model` engine
//! ([`hbr_model::resolved_settings`]) over the real import path
//! (`hbr_swiftpm` parse → lower), never a mirror.
//!
//! Failure mapping (the HM-32/HM-33 infra precedent): parse failures of
//! the tuples manifest, a capture or the ratchet file ride
//! [`XtaskError::FrontMatter`] (the manifest-field analogue), spawn and
//! resolution failures ride [`XtaskError::OracleStep`] (shares
//! `HBR-1004`), IO failures ride [`XtaskError::RepoFile`]. A parity
//! regression is never an error: it is an [`OracleReport`] the caller
//! turns into an exit code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hbr_exec::{ToolRequest, ToolResponse};
use hbr_model::{Platform, Project, SettingsContext};
use serde::{Deserialize, Serialize};

use crate::error::{XtaskError, XtaskResult, io_repo};
use crate::release::Runner;

/// The tuples-manifest schema this module validates
/// (`settings-oracle-tuples-v1`).
pub const TUPLES_SCHEMA: &str = "settings-oracle-tuples-v1";

/// The checked-in tuples manifest path (the `refresh` default).
pub const DEFAULT_TUPLES: &str = "tools/oracle/tuples.toml";

/// The captures directory the refresh writes and the diff reads (the
/// checked-in fixtures land here when the macOS job's captures are
/// committed).
pub const DEFAULT_CAPTURES_DIR: &str = "tools/oracle/captures";

/// The shrink-only ratchet file (the `diff`/`refresh` default).
pub const DEFAULT_RATCHET: &str = "tools/oracle/ratchet.json";

/// The capture-file schema (`settings-oracle-capture-v1`).
pub const CAPTURE_SCHEMA: &str = "settings-oracle-capture-v1";

/// The ratchet-file schema (`settings-oracle-ratchet-v1`).
pub const RATCHET_SCHEMA: &str = "settings-oracle-ratchet-v1";

/// The parity-report schema (`settings-oracle-report-v1`).
pub const REPORT_SCHEMA: &str = "settings-oracle-report-v1";

/// The honest refusal reason: the capture needs the real `xcodebuild`
/// (A3: the refresh is one command, run on the macOS CI job).
pub const NO_XCODEBUILD_REFUSAL: &str = "The capture records real xcodebuild output; run `cargo xtask oracle \
refresh` on a macOS host with Xcode (the nightly macOS job).";

/// The intentionally-different hermetic keys (sorted — [`is_allowlisted`]
/// binary-searches, so the order is load-bearing): the builtins ADR-0016
/// re-roots under the hermetic `.hobereau/build` tree, and P1 forbids
/// absolute host paths in anything hobereau keys or prints. The
/// captured `xcodebuild` values for these keys carry the host's
/// DerivedData/intermediate paths, its Xcode and SDK install paths, its
/// per-user temp root or the invoking user/owner name by construction,
/// so no two hosts agree on them and they are never compared (the
/// scope's "allowlist of intentionally different hermetic keys").
pub const ALLOWLISTED_SETTINGS: [&str; 123] = [
    "ALTERNATE_OWNER",
    "BUILD_DIR",
    "BUILD_ROOT",
    "BUILT_PRODUCTS_DIR",
    "CACHE_ROOT",
    "CCHROOT",
    "CLANG_MODULES_BUILD_SESSION_FILE",
    "CLASS_FILE_DIR",
    "CODESIGNING_FOLDER_PATH",
    "COMPILATION_CACHE_CAS_PATH",
    "COMPOSITE_SDK_DIRS",
    "CONFIGURATION_BUILD_DIR",
    "CONFIGURATION_TEMP_DIR",
    "DERIVED_DATA_DIR",
    "DERIVED_FILES_DIR",
    "DERIVED_FILE_DIR",
    "DERIVED_SOURCES_DIR",
    "DEVELOPER_APPLICATIONS_DIR",
    "DEVELOPER_BIN_DIR",
    "DEVELOPER_DIR",
    "DEVELOPER_FRAMEWORKS_DIR",
    "DEVELOPER_FRAMEWORKS_DIR_QUOTED",
    "DEVELOPER_LIBRARY_DIR",
    "DEVELOPER_SDK_DIR",
    "DEVELOPER_TOOLS_DIR",
    "DEVELOPER_USR_DIR",
    "DT_TOOLCHAIN_DIR",
    "DUMP_DEPENDENCIES_OUTPUT_PATH",
    "DWARF_DSYM_FOLDER_PATH",
    "FILE_LIST",
    "FIXED_FILES_DIR",
    "FRAMEWORK_SEARCH_PATHS",
    "GENERATED_MODULEMAP_DIR",
    "HEADER_SEARCH_PATHS",
    "HOME",
    "INSTALL_OWNER",
    "LD_DEPENDENCY_INFO_FILE",
    "LD_MAP_FILE_PATH",
    "LEGACY_DEVELOPER_DIR",
    "LIBRARY_SEARCH_PATHS",
    "LINK_FILE_LIST_normal_arm64",
    "LINK_FILE_LIST_normal_x86_64",
    "LM_AUX_CONST_METADATA_LIST_PATH_normal_arm64",
    "LM_AUX_CONST_METADATA_LIST_PATH_normal_x86_64",
    "LOCAL_ADMIN_APPS_DIR",
    "LOCROOT",
    "LOCSYMROOT",
    "METAL_LIBRARY_OUTPUT_DIR",
    "MODULE_CACHE_DIR",
    "OBJECT_FILE_DIR",
    "OBJECT_FILE_DIR_normal",
    "OBJROOT",
    "PATH",
    "PATH_PREFIXES_EXCLUDED_FROM_HEADER_DEPENDENCIES",
    "PER_ARCH_MODULE_FILE_DIR",
    "PER_ARCH_OBJECT_FILE_DIR",
    "PER_VARIANT_OBJECT_FILE_DIR",
    "PKGINFO_FILE_PATH",
    "PLATFORM_DEVELOPER_APPLICATIONS_DIR",
    "PLATFORM_DEVELOPER_BIN_DIR",
    "PLATFORM_DEVELOPER_LIBRARY_DIR",
    "PLATFORM_DEVELOPER_SDK_DIR",
    "PLATFORM_DEVELOPER_TOOLS_DIR",
    "PLATFORM_DEVELOPER_USR_DIR",
    "PLATFORM_DIR",
    "PRECOMP_DESTINATION_DIR",
    "PROCESSED_INFOPLIST_PATH",
    "PROJECT_DERIVED_FILE_DIR",
    "PROJECT_DIR",
    "PROJECT_FILE_PATH",
    "PROJECT_TEMP_DIR",
    "PROJECT_TEMP_ROOT",
    "REZ_COLLECTOR_DIR",
    "REZ_OBJECTS_DIR",
    "REZ_SEARCH_PATHS",
    "SDKROOT",
    "SDK_DIR",
    "SDK_DIR_macosx",
    "SDK_DIR_macosx26_4",
    "SDK_STAT_CACHE_DIR",
    "SDK_STAT_CACHE_PATH",
    "SHARED_DERIVED_FILE_DIR",
    "SHARED_PRECOMPS_DIR",
    "SOURCE_ROOT",
    "SRCROOT",
    "STRINGSDATA_DIR",
    "STRINGSDATA_ROOT",
    "SWIFT_RESPONSE_FILE_PATH_normal_arm64",
    "SWIFT_RESPONSE_FILE_PATH_normal_x86_64",
    "SYMROOT",
    "SYSTEM_ADMIN_APPS_DIR",
    "SYSTEM_DEMOS_DIR",
    "SYSTEM_DEVELOPER_APPS_DIR",
    "SYSTEM_DEVELOPER_BIN_DIR",
    "SYSTEM_DEVELOPER_DEMOS_DIR",
    "SYSTEM_DEVELOPER_DIR",
    "SYSTEM_DEVELOPER_DOC_DIR",
    "SYSTEM_DEVELOPER_GRAPHICS_TOOLS_DIR",
    "SYSTEM_DEVELOPER_JAVA_TOOLS_DIR",
    "SYSTEM_DEVELOPER_PERFORMANCE_TOOLS_DIR",
    "SYSTEM_DEVELOPER_RELEASENOTES_DIR",
    "SYSTEM_DEVELOPER_TOOLS",
    "SYSTEM_DEVELOPER_TOOLS_DOC_DIR",
    "SYSTEM_DEVELOPER_TOOLS_RELEASENOTES_DIR",
    "SYSTEM_DEVELOPER_USR_DIR",
    "SYSTEM_DEVELOPER_UTILITIES_DIR",
    "TARGET_BUILD_DIR",
    "TARGET_TEMP_DIR",
    "TEMP_DIR",
    "TEMP_FILES_DIR",
    "TEMP_FILE_DIR",
    "TEMP_ROOT",
    "TEMP_SANDBOX_DIR",
    "TEST_FRAMEWORK_SEARCH_PATHS",
    "TEST_LIBRARY_SEARCH_PATHS",
    "TOOLCHAIN_DIR",
    "UNINSTALLED_PRODUCTS_DIR",
    "USER",
    "USER_APPS_DIR",
    "USER_LIBRARY_DIR",
    "VERSION_INFO_BUILDER",
    "WORKSPACE_DIR",
    "XCODE_APP_SUPPORT_DIR",
];

/// `true` when `key` is one of the intentionally-different hermetic keys
/// (the scope's "allowlist of intentionally different hermetic keys").
#[must_use]
pub fn is_allowlisted(key: &str) -> bool {
    ALLOWLISTED_SETTINGS.binary_search(&key).is_ok()
}

/// One captured tuple: the (project, target, configuration, sdk/destination)
/// scope the capture records. The manifest and the capture files both
/// carry it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tuple {
    /// The unique stable tuple id (the capture file name stem).
    pub id: String,
    /// The workspace-relative project path (`examples/hello-macos`).
    pub project: String,
    /// The target name inside the project.
    pub target: String,
    /// The build configuration (`Debug`/`Release`).
    pub configuration: String,
    /// The SDK the capture ran against (`macosx`).
    pub sdk: String,
    /// The optional `-destination` passed through to xcodebuild.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
}

/// The three stamps every capture records (A3, fail-closed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureStamps {
    /// The `xcodebuild -version` first line (`Xcode 99.0`).
    pub xcode_version: String,
    /// The `xcodebuild -version` build line (`Build version 99F1000`).
    pub xcode_build: String,
    /// The SDK version the capture itself resolved (`SDK_VERSION`).
    pub sdk_version: String,
}

/// One recorded capture: the tuple, its stamps and the captured
/// `buildSettings` dict (the A1 comparison's oracle side).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capture {
    /// The capture schema ([`CAPTURE_SCHEMA`]).
    pub schema: String,
    /// The captured tuple.
    pub tuple: Tuple,
    /// The recorded stamps (A3).
    pub stamps: CaptureStamps,
    /// The captured build settings, keyed by setting name.
    pub build_settings: BTreeMap<String, String>,
}

impl Capture {
    /// The capture as a JSON value (the golden rendering); serialization
    /// cannot fail for this struct, and the ledger-row precedent renders
    /// the impossible as empty.
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

#[derive(Deserialize)]
struct TupleFile {
    schema: String,
    #[serde(default)]
    tuple: Vec<TupleRaw>,
}

#[derive(Deserialize)]
struct TupleRaw {
    id: String,
    project: String,
    target: String,
    configuration: String,
    sdk: String,
    #[serde(default)]
    destination: Option<String>,
}

/// The manifest-validation failure: the registered front-matter code with
/// the file path in the milestone slot (the corpus-manifest precedent for
/// non-milestone files).
fn manifest_error(path: &str, detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: path.to_owned(),
        detail,
    }
}

/// Parses and validates the tuples manifest text: the schema header must
/// match [`TUPLES_SCHEMA`] and every tuple must carry a unique non-empty
/// id and the full (project, target, configuration, sdk) pin set; an
/// unpinned tuple fails with a diagnostic naming it.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable manifest, a foreign
/// schema or an unpinned tuple.
pub fn parse_tuples(text: &str) -> XtaskResult<Vec<Tuple>> {
    parse_tuples_matching(text, TUPLES_SCHEMA, DEFAULT_TUPLES)
}

/// [`parse_tuples`] against a caller-named schema header (the HM-40 argv
/// oracle shares the tuple shape, not the schema string) and a
/// caller-named path for the diagnostics.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable manifest, a foreign
/// schema or an unpinned tuple.
pub fn parse_tuples_matching(text: &str, schema: &str, path: &str) -> XtaskResult<Vec<Tuple>> {
    let file: TupleFile = toml::from_str(text).map_err(|detail| {
        manifest_error(path, format!("the manifest is not valid TOML: {detail}"))
    })?;
    if file.schema != schema {
        return Err(manifest_error(
            path,
            format!("schema {:?} is not {:?}", file.schema, schema),
        ));
    }
    let mut tuples: Vec<Tuple> = Vec::with_capacity(file.tuple.len());
    let mut seen: Vec<&str> = Vec::with_capacity(file.tuple.len());
    for raw in &file.tuple {
        if raw.id.trim().is_empty() {
            return Err(manifest_error(path, String::from("a tuple carries no id")));
        }
        if seen.contains(&raw.id.as_str()) {
            return Err(manifest_error(
                path,
                format!("duplicate tuple id {}", raw.id),
            ));
        }
        seen.push(raw.id.as_str());
        for (field, value) in [
            ("project", &raw.project),
            ("target", &raw.target),
            ("configuration", &raw.configuration),
            ("sdk", &raw.sdk),
        ] {
            if value.trim().is_empty() {
                return Err(manifest_error(
                    path,
                    format!("tuple {} is unpinned: no {field}", raw.id),
                ));
            }
        }
        tuples.push(Tuple {
            id: raw.id.clone(),
            project: raw.project.clone(),
            target: raw.target.clone(),
            configuration: raw.configuration.clone(),
            sdk: raw.sdk.clone(),
            destination: raw.destination.clone(),
        });
    }
    tuples.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(tuples)
}

/// Loads and validates the tuples manifest at `path` (the project paths
/// resolve against `root`).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest cannot be read,
/// [`XtaskError::FrontMatter`] when it does not validate.
pub fn load_tuples(root: &Path, path: &Path) -> XtaskResult<Vec<Tuple>> {
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    let tuples = parse_tuples_matching(&text, TUPLES_SCHEMA, &path.display().to_string())?;
    for tuple in &tuples {
        if !root.join(&tuple.project).is_dir() {
            return Err(manifest_error(
                &path.display().to_string(),
                format!(
                    "tuple {} points at project {} which does not exist",
                    tuple.id, tuple.project
                ),
            ));
        }
    }
    Ok(tuples)
}

/// The capture/ratchet parse failure: the registered front-matter code
/// with the captures directory in the milestone slot (the corpus-manifest
/// precedent for non-milestone files).
fn oracle_file_error(detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: String::from(DEFAULT_CAPTURES_DIR),
        detail,
    }
}

/// Parses one capture file's text: the schema must match
/// [`CAPTURE_SCHEMA`], the tuple fields must be present and all three
/// stamps (A3) must be non-empty — a capture without its stamps fails
/// closed.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable capture, a foreign
/// schema or a missing stamp.
pub fn parse_capture(text: &str) -> XtaskResult<Capture> {
    let capture: Capture = serde_json::from_str(text)
        .map_err(|detail| oracle_file_error(format!("the capture is not valid JSON: {detail}")))?;
    if capture.schema != CAPTURE_SCHEMA {
        return Err(oracle_file_error(format!(
            "schema {:?} is not {:?}",
            capture.schema, CAPTURE_SCHEMA
        )));
    }
    for (stamp, value) in [
        ("xcode_version", &capture.stamps.xcode_version),
        ("xcode_build", &capture.stamps.xcode_build),
        ("sdk_version", &capture.stamps.sdk_version),
    ] {
        if value.trim().is_empty() {
            return Err(oracle_file_error(format!(
                "capture {} is missing its {stamp} stamp (A3: captures record Xcode version, \
                 build number and SDK version)",
                capture.tuple.id
            )));
        }
    }
    if capture.tuple.id.trim().is_empty() || capture.tuple.target.trim().is_empty() {
        return Err(oracle_file_error(String::from(
            "the capture names no tuple id or target",
        )));
    }
    Ok(capture)
}

/// Loads every capture (sorted by tuple id) from `captures_dir`. An
/// empty directory is an honest error — the parity check never passes
/// vacuously over zero captures; the error points at the one-command
/// refresh (A3).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the directory cannot be read,
/// [`XtaskError::FrontMatter`] when a capture does not validate or the
/// directory carries no capture at all.
pub fn load_captures(captures_dir: &Path) -> XtaskResult<Vec<Capture>> {
    let entries =
        std::fs::read_dir(captures_dir).map_err(|source| io_repo(captures_dir, source))?;
    let mut captures = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| io_repo(captures_dir, source))?;
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
        captures.push(parse_capture(&text)?);
    }
    if captures.is_empty() {
        return Err(oracle_file_error(format!(
            "no captures under {}: run `cargo xtask oracle refresh` on a macOS host with Xcode \
             (the nightly macOS job)",
            captures_dir.display()
        )));
    }
    captures.sort_by(|a, b| a.tuple.id.cmp(&b.tuple.id));
    Ok(captures)
}

/// The shrink-only ratchet: the known mismatches, per tuple id, that the
/// A1 branch accepts ("or the key is listed in the ratchet file").
/// Entries only ever enter through [`Self::ratchet`] (a human
/// consciously accepting a mismatch, in a reviewed change) and leave
/// through the refresh's shrink ([`Self::remove_matched`]) — the file
/// can only shrink (A2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ratchet {
    tuples: BTreeMap<String, BTreeSet<String>>,
}

impl Ratchet {
    /// Accepts `keys` as known mismatches of `tuple_id` (the A1 "or the
    /// key is listed in the ratchet file" branch; a human decision, never
    /// taken by the machine).
    pub fn ratchet<'k>(&mut self, tuple_id: &str, keys: impl IntoIterator<Item = &'k str>) {
        let entry = self.tuples.entry(tuple_id.to_owned()).or_default();
        for key in keys {
            entry.insert(key.to_owned());
        }
    }

    /// `true` when the ratchet covers `key` for `tuple_id`.
    #[must_use]
    pub fn covers(&self, tuple_id: &str, key: &str) -> bool {
        self.tuples
            .get(tuple_id)
            .is_some_and(|keys| keys.contains(key))
    }

    /// Removes the keys of `tuple_id` that now match — the shrink;
    /// returns the removed keys, sorted.
    pub fn remove_matched(&mut self, tuple_id: &str, keys: &BTreeSet<String>) -> Vec<String> {
        let Some(entry) = self.tuples.get_mut(tuple_id) else {
            return Vec::new();
        };
        let removed: Vec<String> = entry.intersection(keys).cloned().collect();
        for key in &removed {
            entry.remove(key);
        }
        if entry.is_empty() {
            self.tuples.remove(tuple_id);
        }
        removed
    }

    /// `true` when no tuple carries a ratchet entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tuples.is_empty()
    }

    /// Serializes the ratchet (sorted, the `BTreeMap` order) with its
    /// schema header.
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": RATCHET_SCHEMA,
            "tuples": self.tuples,
        })
    }

    /// Parses a ratchet file's JSON text; a foreign schema fails closed.
    ///
    /// # Errors
    ///
    /// [`XtaskError::FrontMatter`] for a non-parsable file or a foreign
    /// schema.
    pub fn from_json_text(text: &str) -> XtaskResult<Self> {
        #[derive(Deserialize)]
        struct RatchetFile {
            schema: String,
            #[serde(default)]
            tuples: BTreeMap<String, BTreeSet<String>>,
        }
        let file: RatchetFile = serde_json::from_str(text).map_err(|detail| {
            oracle_file_error(format!("the ratchet is not valid JSON: {detail}"))
        })?;
        if file.schema != RATCHET_SCHEMA {
            return Err(oracle_file_error(format!(
                "schema {:?} is not {:?}",
                file.schema, RATCHET_SCHEMA
            )));
        }
        Ok(Ratchet {
            tuples: file.tuples,
        })
    }
}

/// Loads the ratchet at `path`; an absent file is an empty ratchet
/// (nothing accepted yet), a corrupt one is an error.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a present file cannot be read,
/// [`XtaskError::FrontMatter`] when it does not parse.
pub fn load_ratchet(path: &Path) -> XtaskResult<Ratchet> {
    if !path.exists() {
        return Ok(Ratchet::default());
    }
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    Ratchet::from_json_text(&text)
}

/// Saves the ratchet (sorted JSON, schema header).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the file cannot be written.
pub fn save_ratchet(path: &Path, ratchet: &Ratchet) -> XtaskResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| io_repo(parent, source))?;
    }
    let text = serde_json::to_string_pretty(&ratchet.to_json_value())
        .unwrap_or_else(|_| String::from("{}"));
    std::fs::write(path, format!("{text}\n")).map_err(|source| io_repo(path, source))
}

/// One compared key's finding: which tuple, which key, the oracle's
/// value and ours (`None` when the model does not define the key — the
/// parity engine distinguishes "not defined" from an empty value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyFinding {
    /// The tuple id.
    pub tuple: String,
    /// The setting name.
    pub key: String,
    /// The oracle's (captured) value.
    pub theirs: String,
    /// Our resolved value (`null` when undefined).
    pub ours: Option<String>,
}

/// One tuple's row of the parity report: the per-tuple classification
/// counts the table renders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TupleSummary {
    /// The tuple id.
    pub tuple: String,
    /// How many non-allowlisted keys were compared for this tuple.
    pub keys_compared: usize,
    /// How many compared keys match the oracle.
    pub matched: usize,
    /// How many compared mismatches a ratchet entry covers.
    pub ratcheted: usize,
    /// How many captured keys are allowlisted (never compared).
    pub allowlisted: usize,
}

/// The parity report (A1's evidence): the per-tuple rows, the
/// per-classification counts, the regressions (non-allowlisted mismatches
/// no ratchet entry covers — A2's CI failures), the improvements
/// (ratcheted keys that now match — the shrink candidates) and the
/// coverage percentage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleReport {
    /// The report schema ([`REPORT_SCHEMA`]).
    pub schema: String,
    /// The command label (`oracle-diff`).
    pub command: String,
    /// How many captured tuples were checked.
    pub tuples_checked: usize,
    /// The per-tuple rows (sorted by tuple id).
    pub tuples: Vec<TupleSummary>,
    /// How many non-allowlisted keys were compared.
    pub keys_compared: usize,
    /// How many compared keys match the oracle.
    pub matched: usize,
    /// How many compared mismatches a ratchet entry covers.
    pub ratcheted: usize,
    /// How many captured keys are allowlisted (never compared).
    pub allowlisted: usize,
    /// The non-allowlisted mismatches no ratchet entry covers (A1's
    /// violations, A2's regressions — each was a matching key when the
    /// ratchet was last refreshed).
    pub regressions: Vec<KeyFinding>,
    /// The ratcheted keys that now match (the shrink candidates the
    /// refresh removes).
    pub improvements: Vec<KeyFinding>,
    /// Matched / compared, as an integer percentage (100 when nothing
    /// non-allowlisted was compared).
    pub coverage_percent: u64,
    /// The A1 verdict: `true` when no regression exists.
    pub parity: bool,
}

impl OracleReport {
    /// The report as a JSON value (the golden rendering).
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The parity engine (A1): for every captured tuple, resolve the same
/// tuple through `resolved_for` (the real model seam) and classify every
/// captured key — allowlisted keys are never compared, matching keys
/// count, ratcheted mismatches count, and any non-allowlisted mismatch
/// no ratchet entry covers is a regression. Ratcheted keys that now
/// match are improvements (the refresh's shrink candidates).
///
/// # Errors
///
/// Whatever `resolved_for` raises for a tuple (a ghost target, an
/// unparsable manifest) — the diff refuses rather than skipping a tuple
/// (P2: never silently skip).
pub fn diff(
    captures: &[Capture],
    ratchet: &Ratchet,
    resolved_for: &mut dyn FnMut(&Capture) -> XtaskResult<BTreeMap<String, String>>,
) -> XtaskResult<OracleReport> {
    let mut report = OracleReport {
        schema: REPORT_SCHEMA.to_owned(),
        command: String::from("oracle-diff"),
        tuples_checked: captures.len(),
        tuples: Vec::with_capacity(captures.len()),
        keys_compared: 0,
        matched: 0,
        ratcheted: 0,
        allowlisted: 0,
        regressions: Vec::new(),
        improvements: Vec::new(),
        coverage_percent: 100,
        parity: true,
    };
    for capture in captures {
        let tuple_id = capture.tuple.id.as_str();
        let resolved = resolved_for(capture)?;
        let mut now_matching: BTreeSet<String> = BTreeSet::new();
        let mut tuple_row = TupleSummary {
            tuple: tuple_id.to_owned(),
            keys_compared: 0,
            matched: 0,
            ratcheted: 0,
            allowlisted: 0,
        };
        for (key, theirs) in &capture.build_settings {
            if is_allowlisted(key) {
                report.allowlisted += 1;
                tuple_row.allowlisted += 1;
                continue;
            }
            report.keys_compared += 1;
            tuple_row.keys_compared += 1;
            let ours = resolved.get(key);
            match ours {
                Some(value) if value == theirs => {
                    report.matched += 1;
                    tuple_row.matched += 1;
                    now_matching.insert(key.clone());
                }
                _ if ratchet.covers(tuple_id, key) => {
                    report.ratcheted += 1;
                    tuple_row.ratcheted += 1;
                }
                _ => report.regressions.push(KeyFinding {
                    tuple: tuple_id.to_owned(),
                    key: key.clone(),
                    theirs: theirs.clone(),
                    ours: ours.cloned(),
                }),
            }
        }
        report.tuples.push(tuple_row);
        // A ratcheted key that now matches (or no longer appears in the
        // capture at all) can no longer mismatch: an improvement, and the
        // refresh's shrink candidate.
        if let Some(covered) = ratchet_covered_keys(ratchet, tuple_id) {
            for key in covered {
                if !capture.build_settings.contains_key(&key) || now_matching.contains(&key) {
                    report.improvements.push(KeyFinding {
                        tuple: tuple_id.to_owned(),
                        theirs: capture
                            .build_settings
                            .get(&key)
                            .cloned()
                            .unwrap_or_default(),
                        key: key.clone(),
                        ours: resolved.get(&key).cloned(),
                    });
                }
            }
        }
    }
    report
        .regressions
        .sort_by(|a, b| (&a.tuple, &a.key).cmp(&(&b.tuple, &b.key)));
    report
        .improvements
        .sort_by(|a, b| (&a.tuple, &a.key).cmp(&(&b.tuple, &b.key)));
    report.parity = report.regressions.is_empty();
    report.coverage_percent = (report.matched as u64 * 100)
        .checked_div(report.keys_compared as u64)
        .unwrap_or(100);
    Ok(report)
}

/// The ratchet keys of one tuple, sorted (empty when the tuple carries
/// none).
fn ratchet_covered_keys(ratchet: &Ratchet, tuple_id: &str) -> Option<BTreeSet<String>> {
    ratchet.tuples.get(tuple_id).cloned()
}

/// One spawn through the seam (HM-07 A1); a non-zero exit (or a spawn
/// failure) is an [`XtaskError::OracleStep`] carrying the stderr tail.
fn run_step(
    step: &'static str,
    argv: &[String],
    cwd: &Path,
    runner: Runner<'_>,
    tag: String,
) -> XtaskResult<ToolResponse> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let request = ToolRequest {
        argv: argv.to_vec(),
        env,
        cwd: PathBuf::from(cwd),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag,
    };
    let response = runner(&request).map_err(|diagnostic| XtaskError::OracleStep {
        step: step.to_owned(),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    })?;
    if response.exit != 0 {
        let stderr = String::from_utf8_lossy(&response.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(200)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(XtaskError::OracleStep {
            step: step.to_owned(),
            exit: response.exit,
            detail: tail.trim_end().to_owned(),
        });
    }
    Ok(response)
}

/// Maps a foreign diagnostic (the model resolution's typed errors) into
/// the oracle-step error, keeping the original message as the detail.
fn resolution_error(step: &'static str, diagnostic: &hbr_diag::Diagnostic) -> XtaskError {
    XtaskError::OracleStep {
        step: step.to_owned(),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    }
}

/// Resolves the captured tuple's settings through the real seam: the
/// package import (`hbr-swiftpm` declarative parse → lower) and the
/// [`hbr_model::resolved_settings`] expansion of exactly the captured key
/// set over the canonical stack. An undefined key is absent from the
/// returned map — the parity engine distinguishes "not defined" from an
/// empty value. A manifest outside the declarative subset is a typed,
/// documented refusal (the dump-package fallback rides the CLI import
/// path, which needs the `swift` tool; the oracle's resolution stays
/// spawn-free and deterministic).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the import, the lowering, the target
/// lookup or the resolution fails (each diagnostic names the tuple and
/// the target).
pub fn resolve_tuple_settings(
    root: &Path,
    capture: &Capture,
) -> XtaskResult<BTreeMap<String, String>> {
    let package_dir = root.join(&capture.tuple.project);
    let manifest_path = package_dir.join("Package.swift");
    let (project, target) = if manifest_path.is_file() {
        swiftpm_target(capture, &package_dir, &manifest_path)?
    } else {
        pbxproj_target(capture, &package_dir)?
    };
    let context = SettingsContext::new(
        project.name.as_str(),
        target.name.as_str(),
        &capture.tuple.configuration,
        Platform::MacOs,
    )
    .with_sdk(&capture.tuple.sdk);
    let keys: Vec<String> = capture.build_settings.keys().cloned().collect();
    hbr_model::resolved_settings(&project, &target, &context, &BTreeMap::new(), &keys)
        .map_err(|error| resolution_error("resolve", &error.diagnostic()))
}

/// Lowers the capture's tuple through the real `SwiftPM` importer.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the manifest is outside the
/// declarative subset, the lowering fails, or the tuple names a target
/// the package does not carry; [`XtaskError::RepoFile`] when a file
/// cannot be read.
fn swiftpm_target(
    capture: &Capture,
    package_dir: &Path,
    manifest_path: &Path,
) -> XtaskResult<(Project, hbr_model::Target)> {
    let manifest_text =
        std::fs::read_to_string(manifest_path).map_err(|source| io_repo(manifest_path, source))?;
    let package =
        hbr_swiftpm::parse_manifest(&manifest_text).map_err(|reason| XtaskError::OracleStep {
            step: String::from("resolve"),
            exit: -1,
            detail: format!(
                "tuple {}'s manifest is outside the declarative subset ({}) and the oracle \
                 resolution does not spawn the dump-package fallback",
                capture.tuple.id, reason.detail
            ),
        })?;
    let resolved_path = package_dir.join("Package.resolved");
    let resolved = if resolved_path.is_file() {
        let text = std::fs::read_to_string(&resolved_path)
            .map_err(|source| io_repo(&resolved_path, source))?;
        Some(
            hbr_swiftpm::PackageResolved::from_json(&text)
                .map_err(|error| resolution_error("resolve", &error.diagnostic()))?,
        )
    } else {
        None
    };
    let targets = hbr_swiftpm::lower_package(&package, resolved.as_ref())
        .map_err(|error| resolution_error("resolve", &error.diagnostic()))?;
    let target = targets
        .iter()
        .find(|target| target.name == capture.tuple.target)
        .ok_or_else(|| XtaskError::OracleStep {
            step: String::from("resolve"),
            exit: -1,
            detail: format!(
                "tuple {} names target {} which the package does not carry",
                capture.tuple.id, capture.tuple.target
            ),
        })?
        .clone();
    let project = Project::new(package.name.clone());
    Ok((project, target))
}

/// Lowers the capture's tuple through the real pbxproj importer (the
/// sample's one `.xcodeproj`, resolved deterministically).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the project directory carries no
/// `.xcodeproj`, the document fails the import, or the tuple names a
/// target the project does not carry; [`XtaskError::RepoFile`] when a
/// file cannot be read.
fn pbxproj_target(
    capture: &Capture,
    package_dir: &Path,
) -> XtaskResult<(Project, hbr_model::Target)> {
    let xcodeproj = xcodeproj_of(package_dir)?;
    let pbxproj_path = xcodeproj.join("project.pbxproj");
    let text =
        std::fs::read_to_string(&pbxproj_path).map_err(|source| io_repo(&pbxproj_path, source))?;
    let project = hbr_pbxproj::import_project(&text, package_dir)
        .map_err(|error| resolution_error("resolve", &error.diagnostic()))?;
    let target = project
        .targets
        .iter()
        .find(|target| target.name == capture.tuple.target)
        .ok_or_else(|| XtaskError::OracleStep {
            step: String::from("resolve"),
            exit: -1,
            detail: format!(
                "tuple {} names target {} which the project does not carry",
                capture.tuple.id, capture.tuple.target
            ),
        })?
        .clone();
    Ok((project, target))
}

/// The refresh verdict: the refusal state, the recorded stamps (A3), the
/// captures written and the ratchet shrink the run performed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefreshVerdict {
    /// The command label (`oracle-refresh`).
    pub command: String,
    /// `true` when the run refused (no `xcodebuild` on the host): no
    /// capture write, no ratchet write.
    pub refused: bool,
    /// The refusal reason (empty when not refused).
    pub refusal_reason: String,
    /// The recorded Xcode version (`Xcode 99.0`).
    pub xcode_version: String,
    /// The recorded Xcode build number (`99F1000`).
    pub xcode_build: String,
    /// The recorded SDK version (the capture's resolved `SDK_VERSION`).
    pub sdk_version: String,
    /// The tuple ids whose capture files were written, sorted.
    pub captures_written: Vec<String>,
    /// The ratchet entries the refresh removed (the A2 shrink), sorted.
    pub ratchet_removed: Vec<String>,
}

/// The one-command refresh (A3): probe `xcodebuild -version` for the
/// version/build stamps (a failed probe is an honest refusal — no
/// writes), capture `xcodebuild -showBuildSettings -json` per tuple
/// through the runner seam, record the SDK version from the capture's
/// own resolved `SDK_VERSION`, write the stamped capture files, then
/// shrink the ratchet (remove the keys that now match; never add an
/// entry — A2).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a file cannot be read or written,
/// [`XtaskError::FrontMatter`] when the tuples manifest or a written
/// capture does not validate, [`XtaskError::OracleStep`] when a capture
/// or stamp extraction fails.
pub fn refresh(
    root: &Path,
    tuples: Option<&Path>,
    captures_dir: Option<&Path>,
    ratchet_path: Option<&Path>,
    runner: Runner<'_>,
) -> XtaskResult<RefreshVerdict> {
    let tuples_path = tuples.map_or_else(|| root.join(DEFAULT_TUPLES), Path::to_path_buf);
    let captures = captures_dir.map_or_else(|| root.join(DEFAULT_CAPTURES_DIR), Path::to_path_buf);
    let ratchet_file = ratchet_path.map_or_else(|| root.join(DEFAULT_RATCHET), Path::to_path_buf);
    let manifest = load_tuples(root, &tuples_path)?;

    // The A3 stamp probe: `xcodebuild -version` records the version and
    // the build number. A host without the tool refuses honestly before
    // any write (the corpus A1 verdict pattern).
    let version_output = match run_step(
        "xcode-version",
        &[String::from("xcodebuild"), String::from("-version")],
        root,
        runner,
        String::from("oracle-xcode-version"),
    ) {
        Ok(response) => String::from_utf8_lossy(&response.stdout).to_string(),
        Err(_) => {
            return Ok(RefreshVerdict {
                command: String::from("oracle-refresh"),
                refused: true,
                refusal_reason: String::from(NO_XCODEBUILD_REFUSAL),
                xcode_version: String::new(),
                xcode_build: String::new(),
                sdk_version: String::new(),
                captures_written: Vec::new(),
                ratchet_removed: Vec::new(),
            });
        }
    };
    let mut lines = version_output.lines();
    let xcode_version = lines.next().unwrap_or_default().trim().to_owned();
    let xcode_build = lines
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches("Build version ")
        .to_owned();

    let (captures_written, sdk_version) = capture_tuples(
        root,
        &manifest,
        &captures,
        &xcode_version,
        &xcode_build,
        runner,
    )?;
    let ratchet_removed = shrink_ratchet(root, &captures, &ratchet_file)?;

    Ok(RefreshVerdict {
        command: String::from("oracle-refresh"),
        refused: false,
        refusal_reason: String::new(),
        xcode_version,
        xcode_build,
        sdk_version,
        captures_written,
        ratchet_removed,
    })
}

/// The `xcodebuild` project-selection flags for one tuple, driven by the
/// tuple fields and the sample's shape: a `SwiftPM` package directory
/// (`Package.swift`) rides `-scheme <target>` (plus the tuple's
/// `-destination`, when pinned); a pbxproj directory rides
/// `-project <name>.xcodeproj -scheme <target>`. The tuple's
/// configuration and SDK complete the selection.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when a pbxproj-shaped sample carries no
/// `.xcodeproj`.
pub fn xcodebuild_project_flags(root: &Path, tuple: &Tuple) -> XtaskResult<Vec<String>> {
    let project_dir = root.join(&tuple.project);
    let mut flags = Vec::new();
    if project_dir.join("Package.swift").is_file() {
        flags.extend([String::from("-scheme"), tuple.target.clone()]);
    } else {
        let xcodeproj = xcodeproj_of(&project_dir)?;
        let name = xcodeproj.file_name().map_or_else(
            || xcodeproj.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        flags.extend([
            String::from("-project"),
            name,
            String::from("-scheme"),
            tuple.target.clone(),
        ]);
    }
    if let Some(destination) = &tuple.destination {
        flags.extend([String::from("-destination"), destination.clone()]);
    }
    flags.extend([
        String::from("-configuration"),
        tuple.configuration.clone(),
        String::from("-sdk"),
        tuple.sdk.clone(),
    ]);
    Ok(flags)
}

/// Resolves the sample's `.xcodeproj` (exactly one, deterministic sorted
/// order).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the project directory carries none.
pub(crate) fn xcodeproj_of(project_dir: &Path) -> XtaskResult<PathBuf> {
    let mut projects = Vec::new();
    let entries = std::fs::read_dir(project_dir).map_err(|source| io_repo(project_dir, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| io_repo(project_dir, source))?;
        let path = entry.path();
        if path.is_dir()
            && path
                .extension()
                .is_some_and(|extension| extension == "xcodeproj")
        {
            projects.push(path);
        }
    }
    projects.sort();
    projects
        .first()
        .cloned()
        .ok_or_else(|| XtaskError::OracleStep {
            step: String::from("capture"),
            exit: -1,
            detail: format!(
                "the project {} carries no .xcodeproj and no Package.swift (fail closed)",
                project_dir.display()
            ),
        })
}

/// Captures every manifest tuple through the runner seam (the per-tuple
/// loop of [`refresh`]): builds the `xcodebuild -showBuildSettings -json`
/// argv, extracts the target's `buildSettings` dict, records the SDK
/// version from the capture's own resolved `SDK_VERSION` (A3) and writes
/// the stamped capture file. Returns the sorted tuple ids written and the
/// first captured SDK version.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when a capture or stamp extraction fails,
/// [`XtaskError::RepoFile`] when a capture file cannot be written.
fn capture_tuples(
    root: &Path,
    manifest: &[Tuple],
    captures_dir: &Path,
    xcode_version: &str,
    xcode_build: &str,
    runner: Runner<'_>,
) -> XtaskResult<(Vec<String>, String)> {
    let mut captures_written = Vec::with_capacity(manifest.len());
    let mut sdk_version = String::new();
    for tuple in manifest {
        let mut argv = vec![
            String::from("xcodebuild"),
            String::from("-showBuildSettings"),
            String::from("-json"),
        ];
        argv.extend(xcodebuild_project_flags(root, tuple)?);
        let cwd = root.join(&tuple.project);
        let response = run_step(
            "capture",
            &argv,
            &cwd,
            runner,
            format!("capture-{}", tuple.id),
        )?;
        let stdout = String::from_utf8_lossy(&response.stdout);
        let settings = captured_target_settings(&stdout, &tuple.target)?;
        let captured_sdk =
            settings
                .get("SDK_VERSION")
                .cloned()
                .ok_or_else(|| XtaskError::OracleStep {
                    step: String::from("capture"),
                    exit: response.exit,
                    detail: format!(
                        "the captured settings of {} carry no SDK_VERSION (A3: captures record the \
                     SDK version)",
                        tuple.id
                    ),
                })?;
        if sdk_version.is_empty() {
            sdk_version.clone_from(&captured_sdk);
        }
        let capture = Capture {
            schema: CAPTURE_SCHEMA.to_owned(),
            tuple: tuple.clone(),
            stamps: CaptureStamps {
                xcode_version: xcode_version.to_owned(),
                xcode_build: xcode_build.to_owned(),
                sdk_version: captured_sdk,
            },
            build_settings: settings,
        };
        let path = captures_dir.join(format!("{}.json", tuple.id));
        std::fs::create_dir_all(captures_dir).map_err(|source| io_repo(captures_dir, source))?;
        let text = serde_json::to_string_pretty(&capture.to_json_value())
            .unwrap_or_else(|_| String::from("{}"));
        std::fs::write(&path, format!("{text}\n")).map_err(|source| io_repo(&path, source))?;
        captures_written.push(tuple.id.clone());
    }
    Ok((captures_written, sdk_version))
}

/// The A2 shrink (the last stage of [`refresh`]): re-diff the fresh
/// captures and remove the ratchet entries that now match; the refresh
/// never adds an entry. Returns the removed `tuple:key` labels, sorted.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the captures or the ratchet file cannot
/// be read or written, [`XtaskError::OracleStep`] when a fresh capture's
/// resolution fails, [`XtaskError::FrontMatter`] when a capture does not
/// validate.
fn shrink_ratchet(
    root: &Path,
    captures_dir: &Path,
    ratchet_file: &Path,
) -> XtaskResult<Vec<String>> {
    let captures_loaded = load_captures(captures_dir)?;
    let mut ratchet = load_ratchet(ratchet_file)?;
    let mut ratchet_removed = Vec::new();
    for capture in &captures_loaded {
        let resolved = resolve_tuple_settings(root, capture)?;
        let mut now_matching = BTreeSet::new();
        for (key, theirs) in &capture.build_settings {
            if !is_allowlisted(key) && resolved.get(key).is_some_and(|ours| ours == theirs) {
                now_matching.insert(key.clone());
            }
        }
        for removed in ratchet.remove_matched(&capture.tuple.id, &now_matching) {
            ratchet_removed.push(format!("{}:{}", capture.tuple.id, removed));
        }
    }
    if !ratchet_removed.is_empty() {
        save_ratchet(ratchet_file, &ratchet)?;
    }
    ratchet_removed.sort();
    Ok(ratchet_removed)
}

/// Extracts the tuple's target `buildSettings` dict from the
/// `xcodebuild -showBuildSettings -json` output (the array-of-targets
/// shape: one object per target carrying `target` and `buildSettings`).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the output is not the settings JSON or
/// names no object for the target.
fn captured_target_settings(stdout: &str, target: &str) -> XtaskResult<BTreeMap<String, String>> {
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|detail| XtaskError::OracleStep {
            step: String::from("capture"),
            exit: -1,
            detail: format!("the capture output is not the settings JSON: {detail}"),
        })?;
    let objects = parsed.as_array().ok_or_else(|| XtaskError::OracleStep {
        step: String::from("capture"),
        exit: -1,
        detail: String::from("the capture output is not the array of targets"),
    })?;
    for object in objects {
        if object.get("target").and_then(|value| value.as_str()) == Some(target) {
            let settings = object
                .get("buildSettings")
                .and_then(|value| value.as_object())
                .ok_or_else(|| XtaskError::OracleStep {
                    step: String::from("capture"),
                    exit: -1,
                    detail: format!("the target {target} carries no buildSettings object"),
                })?;
            let mut map = BTreeMap::new();
            for (key, value) in settings {
                let rendered = match value {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                map.insert(key.clone(), rendered);
            }
            return Ok(map);
        }
    }
    Err(XtaskError::OracleStep {
        step: String::from("capture"),
        exit: -1,
        detail: format!("the capture output names no settings for target {target} (fail closed)"),
    })
}

/// The human table (the scope's "prints a table and coverage
/// percentage"): one row per tuple, the regressions and improvements
/// named, the coverage percentage last. Deterministic — sorted keys, no
/// wall clock.
#[must_use]
pub fn render_report_table(report: &OracleReport) -> String {
    use std::fmt::Write as _;

    let mut table = String::new();
    let _ = writeln!(table, "settings oracle (HM-39)");
    let _ = writeln!(
        table,
        "tuple                          compared matched ratcheted allowlisted"
    );
    for row in &report.tuples {
        let _ = writeln!(
            table,
            "{:<30} {:>8} {:>7} {:>9} {:>11}",
            row.tuple, row.keys_compared, row.matched, row.ratcheted, row.allowlisted,
        );
    }
    let _ = writeln!(
        table,
        "total                          {:>8} {:>7} {:>9} {:>11}",
        report.keys_compared, report.matched, report.ratcheted, report.allowlisted,
    );
    if report.regressions.is_empty() {
        let _ = writeln!(table, "parity: ok");
    } else {
        let _ = writeln!(table, "parity: REGRESSED");
        for finding in &report.regressions {
            let ours = finding
                .ours
                .clone()
                .unwrap_or_else(|| String::from("(undefined)"));
            let _ = writeln!(
                table,
                "REGRESSION {} {}: theirs {:?} ours {:?}",
                finding.tuple, finding.key, finding.theirs, ours,
            );
        }
    }
    for finding in &report.improvements {
        let _ = writeln!(
            table,
            "improvement {} {}: the ratcheted key now matches",
            finding.tuple, finding.key,
        );
    }
    let _ = write!(table, "coverage: {}%", report.coverage_percent);
    table
}
