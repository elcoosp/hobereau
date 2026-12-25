//! The HM-40 argv oracle (`cargo xtask argv-oracle`): the recorded
//! llbuild build-manifest captures (ADR-0018), the argv normalizer, the
//! conformance engine that compares them against the planned tool
//! invocations synthesized through the real seams, the shrink-only
//! ratchet and the one-command refresh.
//!
//! HM-40's goal: "compare hobereau's planned tool invocations with what
//! xcodebuild or Swift Build actually runs, TU by TU."
//!
//! HM-40 A1: "A recorded oracle for the `SwiftPM` sample and one pbxproj
//! sample is checked in with Xcode version stamps." — the capture schema
//! carries the three stamps ([`crate::oracle::CaptureStamps`], fail-closed in
//! [`parse_capture`]) plus the recorded manifest path; the checked-in
//! tuples pin both samples ([`DEFAULT_TUPLES`]); [`refresh`] is the one
//! command that captures on a macOS host (the nightly macOS job), and a
//! host without `xcodebuild` refuses honestly.
//!
//! HM-40 A2: "The conformance report lists oracle-only and hobereau-only
//! flags per TU, with an allowlist for intentional hermeticity flags." —
//! enforced by [`diff`]: every flag of every recorded invocation is
//! classified (matched, allowlisted, ratcheted, oracle-only,
//! hobereau-only) against the planned side, and the TU's inputs compare
//! as the `"(inputs)"` pseudo-flag.
//!
//! HM-40 A3: "Unexplained oracle-only flags can only decrease
//! (ratchet)." — enforced by [`ArgvRatchet`]: entries enter only through
//! [`ArgvRatchet::ratchet`] (a human consciously accepting a divergence,
//! in a reviewed change), [`refresh`] removes the flags that now match
//! and never adds one, and [`diff`] reports every non-covered
//! oracle-only flag as an unexplained regression.
//!
//! The planned side is the real seam, never a mirror: the pinned samples
//! lower through the real importers (`hbr_swiftpm::parse_manifest` →
//! `lower_package` for the `SwiftPM` sample, `hbr_pbxproj::import_project`
//! for the pbxproj sample), the target settings expand through the
//! canonical stack ([`hbr_model::resolved_settings`]), and the argv is
//! synthesized by the real factories ([`hbr_compile::swift_compile_argv`]).
//! The oracle side is the recorded manifest ingested through
//! [`hbr_exec::manifest`] (HM-40's `hbr-exec` seam, ADR-0018 decision 1),
//! with the Xcode 26.4 `SwiftDriver` argv recovered verbatim from the
//! build description bundle's sibling `task-store.msgpack`
//! ([`hbr_exec::manifest::parse_task_store_invocations`]); the driver
//! passes the TU's sources as a `@<target>.SwiftFileList` response file
//! whose recorded lines expand into the TU's inputs
//! ([`normalize_invocation`]).
//!
//! Failure mapping (the HM-32/HM-33/HM-39 infra precedent): parse
//! failures of the tuples manifest, a capture or the ratchet file ride
//! [`XtaskError::FrontMatter`] (the manifest-field analogue), spawn and
//! planning failures ride [`XtaskError::OracleStep`] (shares
//! `HBR-1004`), IO failures ride [`XtaskError::RepoFile`]. A conformance
//! regression is never an error: it is an [`ArgvReport`] the caller
//! turns into an exit code.
//!
//! FENCE (HM-40): reports only; the oracle does not change planning.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hbr_compile::{SwiftCompilePlan, swift_compile_argv};
use hbr_exec::{ToolRequest, ToolResponse};
use hbr_model::{Platform, Product, Project, SettingsContext};
use serde::{Deserialize, Serialize};

use crate::error::{XtaskError, XtaskResult, io_repo};
use crate::oracle::{CaptureStamps, Tuple};
use crate::release::Runner;

/// The tuples-manifest schema this module validates
/// (`argv-oracle-tuples-v1`).
pub const TUPLES_SCHEMA: &str = "argv-oracle-tuples-v1";

/// The checked-in tuples manifest path (the `refresh` default).
pub const DEFAULT_TUPLES: &str = "tools/argv-oracle/tuples.toml";

/// The captures directory the refresh writes and the diff reads (the
/// checked-in fixtures land here when the macOS job's artifacts are
/// committed).
pub const DEFAULT_CAPTURES_DIR: &str = "tools/argv-oracle/captures";

/// The shrink-only ratchet file (the `diff`/`refresh` default).
pub const DEFAULT_RATCHET: &str = "tools/argv-oracle/ratchet.json";

/// The capture-file schema (`argv-oracle-capture-v1`).
pub const CAPTURE_SCHEMA: &str = "argv-oracle-capture-v1";

/// The ratchet-file schema (`argv-oracle-ratchet-v1`).
pub const RATCHET_SCHEMA: &str = "argv-oracle-ratchet-v1";

/// The conformance-report schema (`argv-oracle-report-v1`).
pub const REPORT_SCHEMA: &str = "argv-oracle-report-v1";

/// The derived-data scratch root the refresh builds each tuple into
/// (relative to the repository root; gitignored build output).
pub const DEFAULT_DERIVED: &str = "build/oracle-derived";

/// The honest refusal reason: the capture needs the real `xcodebuild`
/// build (ADR-0018: the build description bundle persists under the
/// derived-data path the run controls).
pub const NO_XCODEBUILD_REFUSAL: &str = "The capture records a real xcodebuild build description \
                                         manifest; run `cargo xtask argv-oracle refresh` on a \
                                         macOS host with Xcode (the nightly macOS job).";

/// The intentionally-different hermeticity flags (sorted —
/// [`is_allowlisted`] binary-searches, so the order is load-bearing):
/// the prefix maps erase the checkout path (A2/A3 of the HM-25 synthesis),
/// the module cache, the index store, the SDK stat cache and the clang
/// scanner/session caches are redirected under the hermetic build tree,
/// the output-file-map is hobereau's synthesized form, and
/// `-num-threads` / `-j<n>` are host-dependent scheduling knobs — their
/// values legitimately differ from the recorded oracle by construction.
pub const HERMETIC_FLAGS: [&str; 10] = [
    "-clang-build-session-file",
    "-clang-scanner-module-cache-path",
    "-debug-prefix-map",
    "-file-prefix-map",
    "-index-store-path",
    "-ivfsstatcache",
    "-module-cache-path",
    "-num-threads",
    "-output-file-map",
    "-sdk-module-cache-path",
];

/// The flags whose values compare under the trailing-zero equivalence
/// rule (the deployment triple's OS version and the language mode spell
/// equivalent forms: `13.0.0` == `13.0`, `5.0` == `5` — one numeric
/// component at minimum remains).
const EQUIVALENT_VALUE_FLAGS: [&str; 2] = ["-swift-version", "-target"];

/// The value-taking flags (sorted — the normalizer membership-checks):
/// a flag in this set consumes the following token as its value when
/// that token does not start with `-`; every other flag is bare and the
/// following token is a positional input. The set is the flags the
/// planned synthesis emits plus the flags the recorded invocations
/// carry; a flag outside the set that takes a value spells it joined
/// (`-flag=value`), which needs no membership.
const VALUE_FLAGS: [&str; 28] = [
    "-F",
    "-I",
    "-Isystem",
    "-L",
    "-Xcc",
    "-Xfrontend",
    "-clang-build-session-file",
    "-clang-scanner-module-cache-path",
    "-const-gather-protocols-file",
    "-debug-prefix-map",
    "-emit-module-path",
    "-emit-objc-header-path",
    "-enable-experimental-feature",
    "-file-prefix-map",
    "-index-store-path",
    "-iquote",
    "-module-cache-path",
    "-module-name",
    "-num-threads",
    "-output-file-map",
    "-package-name",
    "-plugin-path",
    "-primary-file",
    "-sdk",
    "-sdk-module-cache-path",
    "-swift-version",
    "-target",
    "-working-directory",
];

/// The pass-through flags whose value is always the next token, even
/// when it starts with `-`: the recorded Xcode 26.4 argv carries
/// `-Xcc -ivfsstatcache`, `-Xfrontend -const-gather-protocols-file` and
/// their kind.
const PASSTHROUGH_FLAGS: [&str; 2] = ["-Xcc", "-Xfrontend"];

/// The pseudo-flag the TU's inputs compare under (the source files ride
/// the argv positionally on the oracle side and the output-file-map on
/// ours — the TU's inputs are the same set either way).
const INPUTS_FLAG: &str = "(inputs)";

/// `true` when `flag` is one of the intentional-hermeticity flags (the
/// scope's "allowlist for intentional hermeticity flags"): the sorted
/// [`HERMETIC_FLAGS`] roster, plus the host-dependent `-j<n>` compile
/// job count the recorded driver emits in place of `-num-threads`.
#[must_use]
pub fn is_allowlisted(flag: &str) -> bool {
    HERMETIC_FLAGS.binary_search(&flag).is_ok()
        || flag
            .strip_prefix("-j")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// The recorded absolute roots a capture maps its paths through: the
/// checkout root, the derived-data root and the SDK root. No absolute
/// host path enters a comparison (C.3) — the normalizer rewrites every
/// path under one of these roots onto its `@repo`/`@derived`/`@sdk`
/// anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRoots {
    /// The checkout root the capture ran in (the `@repo` anchor).
    pub repo: String,
    /// The derived-data root the build wrote into (the `@derived`
    /// anchor), when the recorded paths carry one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<String>,
    /// The SDK root the recorded `-sdk` argument pointed at (the `@sdk`
    /// anchor), when the recorded argv carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk: Option<String>,
}

/// One recorded tool invocation (the argv-oracle capture's TU row): the
/// argv is verbatim, exactly what the llbuild manifest recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    /// The translation unit (`-module-name`, else the manifest's task
    /// label, else the command id — the [`hbr_exec::manifest`] contract).
    pub tu: String,
    /// The tool the invocation ran (`args[0]`'s basename).
    pub tool: String,
    /// The recorded argv, verbatim (`argv[0]` is the recorded tool path).
    pub argv: Vec<String>,
    /// The recorded spawn directory, when the manifest carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
}

/// One recorded capture: the tuple, its stamps (A1), the roots the paths
/// map through, the recorded manifest's provenance and the recorded
/// invocations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgvCapture {
    /// The capture schema ([`CAPTURE_SCHEMA`]).
    pub schema: String,
    /// The captured tuple.
    pub tuple: Tuple,
    /// The recorded stamps (A1: the Xcode version stamps; the HM-39 A3
    /// three-stamp contract carried over).
    pub stamps: CaptureStamps,
    /// The absolute roots the path mapping anchors on.
    pub roots: CaptureRoots,
    /// The recorded manifest's path, relative to the capture's derived
    /// root (the provenance of the recorded evidence).
    pub manifest_path: String,
    /// The recorded response files (the `@<path>` arguments), keyed by
    /// the recorded path exactly as the argv spells it. Xcode 26.4's
    /// `SwiftDriver` passes the TU's source list as
    /// `@<target>.SwiftFileList`; the diff-time normalizer expands the
    /// recorded lines into the TU's inputs. Empty when the recorded argv
    /// carries no response file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub response_files: BTreeMap<String, Vec<String>>,
    /// The recorded tool invocations, in manifest order.
    pub invocations: Vec<Invocation>,
}

impl ArgvCapture {
    /// The capture as a JSON value (the golden rendering); serialization
    /// cannot fail for this struct, and the ledger-row precedent renders
    /// the impossible as empty.
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The capture/ratchet parse failure: the registered front-matter code
/// with the captures directory in the milestone slot (the HM-39
/// precedent for non-milestone files).
fn oracle_file_error(detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: String::from(DEFAULT_CAPTURES_DIR),
        detail,
    }
}

/// The tuples-manifest failure: the registered front-matter code with
/// the file path in the milestone slot.
fn manifest_error(path: &str, detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: path.to_owned(),
        detail,
    }
}

/// Parses and validates the argv tuples manifest text: the schema header
/// must match [`TUPLES_SCHEMA`] and every tuple must carry a unique
/// non-empty id and the full (project, target, configuration, sdk) pin
/// set; an unpinned tuple fails with a diagnostic naming it.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable manifest, a foreign
/// schema or an unpinned tuple.
pub fn parse_tuples(text: &str) -> XtaskResult<Vec<Tuple>> {
    crate::oracle::parse_tuples_matching(text, TUPLES_SCHEMA, DEFAULT_TUPLES)
}

/// Loads and validates the argv tuples manifest at `path` (the project
/// paths resolve against `root`).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest cannot be read,
/// [`XtaskError::FrontMatter`] when it does not validate.
pub fn load_tuples(root: &Path, path: &Path) -> XtaskResult<Vec<Tuple>> {
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    let tuples =
        crate::oracle::parse_tuples_matching(&text, TUPLES_SCHEMA, &path.display().to_string())?;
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

/// Parses one capture file's text: the schema must match
/// [`CAPTURE_SCHEMA`], all three stamps (A1) must be non-empty, the
/// repo root must be recorded, the manifest provenance must be present
/// and at least one invocation recorded — a capture without its evidence
/// fails closed.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable capture, a foreign
/// schema or a missing stamp, root, provenance or invocation.
pub fn parse_capture(text: &str) -> XtaskResult<ArgvCapture> {
    let capture: ArgvCapture = serde_json::from_str(text)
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
                "capture {} is missing its {stamp} stamp (A1: a recorded oracle carries Xcode \
                 version stamps)",
                capture.tuple.id
            )));
        }
    }
    if capture.roots.repo.trim().is_empty() {
        return Err(oracle_file_error(format!(
            "capture {} records no repo root (the path mapping anchors on it)",
            capture.tuple.id
        )));
    }
    if capture.manifest_path.trim().is_empty() {
        return Err(oracle_file_error(format!(
            "capture {} records no manifest path (the provenance of the recorded evidence)",
            capture.tuple.id
        )));
    }
    if capture.invocations.is_empty() {
        return Err(oracle_file_error(format!(
            "capture {} records no tool invocations (a manifest with no commands is an error, \
             never an empty pass)",
            capture.tuple.id
        )));
    }
    Ok(capture)
}

/// Loads every capture (sorted by tuple id) from `captures_dir`. An
/// empty directory is an honest error — the conformance check never
/// passes vacuously over zero captures; the error points at the
/// one-command refresh (A1).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the directory cannot be read,
/// [`XtaskError::FrontMatter`] when a capture does not validate or the
/// directory carries no capture at all.
pub fn load_captures(captures_dir: &Path) -> XtaskResult<Vec<ArgvCapture>> {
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
            "no captures under {}: run `cargo xtask argv-oracle refresh` on a macOS host with \
             Xcode (the nightly macOS job)",
            captures_dir.display()
        )));
    }
    captures.sort_by(|a, b| a.tuple.id.cmp(&b.tuple.id));
    Ok(captures)
}

/// The normalized form of one invocation's argv: the flags as
/// `(flag → value set)` pairs (bare flags carry the empty set) and the
/// positional inputs as a set. Spelling (`-flag value` vs `-flag=value`),
/// path anchors (`@repo`/`@derived`/`@sdk`), equivalent values and flag
/// families (search paths compare as sets) are normalized here — see
/// [`normalize_argv`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedFlags {
    /// The flags, keyed by flag spelling, values root-mapped.
    pub flags: BTreeMap<String, BTreeSet<String>>,
    /// The positional inputs, root-mapped.
    pub inputs: BTreeSet<String>,
}

/// One planned invocation: the TU, the tool and the normalized flags the
/// real synthesis produced ([`planned_invocations`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedInvocation {
    /// The translation unit (the module the factory compiles).
    pub tu: String,
    /// The tool the factory drives (`swiftc`).
    pub tool: String,
    /// The normalized flags of the planned argv.
    pub flags: BTreeMap<String, BTreeSet<String>>,
    /// The TU's inputs (the target's sources, root-mapped).
    pub inputs: BTreeSet<String>,
}

/// Normalizes one recorded or planned argv against the capture's roots:
/// `argv[0]` is the tool identity and is skipped; `-flag value` and
/// `-flag=value` normalize to the same pair; path values map onto their
/// recorded anchors (`@repo`/`@derived`/`@sdk`) — absolute paths under a
/// recorded root and relative paths (which ride the checkout root) map,
/// unrecorded absolute paths stay verbatim (a real divergence); the
/// equivalent-value flags (`-target`, `-swift-version`) normalize their
/// trailing-zero components; positional tokens are the TU's inputs.
#[must_use]
pub fn normalize_argv(argv: &[String], roots: &CaptureRoots) -> NormalizedFlags {
    normalize_invocation(argv, roots, &BTreeMap::new())
}

/// Normalizes one invocation's argv with the capture's recorded
/// response files: a positional token `@<path>` whose path the capture
/// recorded expands into its recorded lines, each mapped through the
/// roots as an input (the `SwiftDriver`'s `@<target>.SwiftFileList`
/// carries the TU's sources). Everything else is exactly
/// [`normalize_argv`].
#[must_use]
pub fn normalize_invocation(
    argv: &[String],
    roots: &CaptureRoots,
    response_files: &BTreeMap<String, Vec<String>>,
) -> NormalizedFlags {
    let mut normalized = NormalizedFlags::default();
    let mut index = 1;
    while index < argv.len() {
        let token = argv[index].as_str();
        let Some(flag_and_value) = token.strip_prefix('-') else {
            if let Some(path) = token.strip_prefix('@')
                && let Some(lines) = response_files.get(path)
            {
                for line in lines {
                    normalized.inputs.insert(map_path_part(line, roots));
                }
                index += 1;
                continue;
            }
            normalized.inputs.insert(map_path_part(token, roots));
            index += 1;
            continue;
        };
        // The single-letter search-path flags accept every spelling the
        // pair forms use (`-F path`, `-F=path`, `-Fpath`); an explicit
        // value flag (`-Isystem`) is never read as the joined spelling.
        let (flag, joined_value) = match flag_and_value.split_once('=') {
            Some((leading, value)) if matches!(leading, "F" | "I" | "L") && leading.len() == 1 => {
                (format!("-{leading}"), Some(value.to_owned()))
            }
            Some((flag, value)) => (format!("-{flag}"), Some(value.to_owned())),
            None if !VALUE_FLAGS.contains(&token) => match flag_and_value.chars().next() {
                Some(letter @ ('F' | 'I' | 'L')) if flag_and_value.len() > 1 => {
                    // The joined spelling (`-F/path`).
                    (format!("-{letter}"), Some(flag_and_value[1..].to_owned()))
                }
                _ => (token.to_owned(), None),
            },
            None => (token.to_owned(), None),
        };
        // A value-taking flag consumes the next token when it does not
        // start with `-` and the flag carries no joined value; a
        // pass-through flag (`-Xcc`, `-Xfrontend`) always does.
        let (flag, value) = match joined_value {
            Some(value) => (flag, Some(value)),
            None if PASSTHROUGH_FLAGS.contains(&flag.as_str()) && argv.get(index + 1).is_some() => {
                index += 1;
                (flag, Some(argv[index].clone()))
            }
            None if VALUE_FLAGS.contains(&flag.as_str())
                && argv
                    .get(index + 1)
                    .is_some_and(|next| !next.starts_with('-')) =>
            {
                index += 1;
                (flag, Some(argv[index].clone()))
            }
            None => (flag, None),
        };
        let entry = normalized.flags.entry(flag.clone()).or_default();
        match value {
            Some(value) => {
                entry.insert(map_value(&flag, &value, roots));
            }
            None => {
                entry.insert(String::new());
            }
        }
        index += 1;
    }
    normalized
}

/// Maps one argv value for one flag: `=`-separated key=value values map
/// each side; absolute paths under a recorded root map onto the anchor;
/// relative paths ride the checkout root (`@repo`); the
/// equivalent-value flags normalize their trailing-zero components.
fn map_value(flag: &str, value: &str, roots: &CaptureRoots) -> String {
    let mapped = value
        .split('=')
        .map(|part| map_path_part(part, roots))
        .collect::<Vec<_>>()
        .join("=");
    if EQUIVALENT_VALUE_FLAGS.contains(&flag) {
        equivalent_value(&mapped)
    } else {
        mapped
    }
}

/// Maps one path-shaped value part onto its anchor: absolute paths under
/// a recorded root map onto `@repo`/`@derived`/`@sdk`; relative paths
/// (carrying a `/`) ride the checkout root; unrecorded absolute paths
/// and bare values stay verbatim.
fn map_path_part(part: &str, roots: &CaptureRoots) -> String {
    if part.starts_with("@repo/") || part.starts_with("@derived/") || part.starts_with("@sdk/") {
        // The importers' repo-token convention: the pbxproj lowering
        // renders group-relative paths as `@repo/<rel>` already.
        return part.to_owned();
    }
    if part.starts_with('/') {
        for (root, anchor) in [
            (roots.repo.as_str(), "@repo"),
            (roots.derived.as_deref().unwrap_or_default(), "@derived"),
            (roots.sdk.as_deref().unwrap_or_default(), "@sdk"),
        ] {
            if !root.is_empty() && part.starts_with(root) {
                let rest = &part[root.len()..];
                return match rest.strip_prefix('/') {
                    Some(rest) if !rest.is_empty() => format!("{anchor}/{rest}"),
                    _ => anchor.to_owned(),
                };
            }
        }
        return part.to_owned();
    }
    if part.contains('/') {
        return format!("@repo/{part}");
    }
    part.to_owned()
}

/// The trailing-zero equivalence for the [`EQUIVALENT_VALUE_FLAGS`]
/// values: the dotted-numeric version segment at the value's tail
/// normalizes to its minimal form — `13.0.0` == `13.0` == `13` (the OS
/// version of a deployment triple) and `5.0` == `5` (the language mode
/// spelling) — with one numeric component at minimum remaining.
/// Non-numeric values pass through verbatim.
fn equivalent_value(value: &str) -> String {
    // The trailing run of digits and dots: the version segment.
    let segment_start = value
        .char_indices()
        .rev()
        .find(|(_, character)| !(character.is_ascii_digit() || *character == '.'))
        .map_or(0, |(index, character)| index + character.len_utf8());
    let (prefix, segment) = value.split_at(segment_start);
    if segment.is_empty()
        || !segment.chars().any(|character| character.is_ascii_digit())
        || segment
            .chars()
            .any(|character| !character.is_ascii_digit() && character != '.')
    {
        return value.to_owned();
    }
    let mut components: Vec<&str> = segment.split('.').collect();
    while components.len() > 1 && components.last().is_some_and(|last| *last == "0") {
        components.pop();
    }
    format!("{prefix}{}", components.join("."))
}

/// The build settings the planned synthesis resolves through the
/// canonical stack: exactly the keys the [`hbr_compile::swift_compile_argv`]
/// factory reads (the HM-39 "fully expands exactly the requested key
/// set" contract).
const PLANNED_SETTINGS_KEYS: [&str; 9] = [
    "COMPILER_INDEX_STORE_ENABLE",
    "FRAMEWORK_SEARCH_PATHS",
    "HEADER_SEARCH_PATHS",
    "OTHER_SWIFT_FLAGS",
    "SWIFT_COMPILATION_MODE",
    "SWIFT_OBJC_INTERFACE_HEADER_NAME",
    "SWIFT_OPTIMIZATION_LEVEL",
    "SWIFT_STRICT_CONCURRENCY",
    "SWIFT_VERSION",
];

/// Synthesizes the planned tool invocations for one capture's tuple
/// through the real seams: the sample lowers through the real importer
/// (`hbr-swiftpm` for a `Package.swift`, `hbr-pbxproj` for a
/// `.xcodeproj`), the target settings expand through the canonical stack
/// and the argv comes from the real [`hbr_compile::swift_compile_argv`]
/// factory. The `toolchain_fingerprint` names the module-cache directory
/// — its value rides the allowlisted `-module-cache-path` flag, so it
/// never enters a comparison (only the flag's presence does).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the import, the lowering, the target
/// lookup or the synthesis fails (each diagnostic names the tuple, the
/// target or the tool), [`XtaskError::RepoFile`] when a sample file
/// cannot be read.
pub fn planned_invocations(
    root: &Path,
    capture: &ArgvCapture,
    toolchain_fingerprint: &str,
) -> XtaskResult<Vec<PlannedInvocation>> {
    let package_dir = root.join(&capture.tuple.project);
    let manifest_path = package_dir.join("Package.swift");
    // The planned side synthesizes the swift invocations (HM-25's
    // factory); a recorded tool outside it is an honest refusal — clang
    // planning lands with its own row.
    for invocation in &capture.invocations {
        if invocation.tool != "swiftc" {
            return Err(XtaskError::OracleStep {
                step: String::from("plan"),
                exit: -1,
                detail: format!(
                    "the planned side synthesizes no argv for tool {} (clang planning lands \
                     with its own row)",
                    invocation.tool
                ),
            });
        }
    }
    let (project, target) = if manifest_path.is_file() {
        swift_pm_target(capture, &manifest_path)?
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
    let keys: Vec<String> = PLANNED_SETTINGS_KEYS
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    let settings =
        hbr_model::resolved_settings(&project, &target, &context, &BTreeMap::new(), &keys)
            .map_err(|error| resolution_error("plan", &error.diagnostic()))?;
    let sdk_root = capture.roots.sdk.as_deref().map(PathBuf::from);
    let module_dir = format!("build/{}", target.name);
    let plan = SwiftCompilePlan {
        module_name: target.name.as_str(),
        module_dir: &module_dir,
        sources: &target.sources,
        // The oracle replays the recorded macOS captures (HM-40): the
        // legacy stem is the recorded triple shape.
        triple: &format!("arm64-apple-macos{}", target.min_os.as_str()),
        min_os: target.min_os.as_str(),
        settings: &settings,
        toolchain_fingerprint,
        parse_as_library: matches!(
            target.product,
            Product::Framework | Product::StaticLib | Product::DynamicLib
        ),
        num_threads: None,
        jobs: None,
        // The oracle replays the implicit-cache argv (HM-40 captures).
        explicit_modules: false,
        bridging_header: None,
        macro_plugins: &[],
        toolchain_plugins: &[],
    };
    let argv = swift_compile_argv(root, sdk_root.as_deref(), plan).map_err(|error| {
        XtaskError::OracleStep {
            step: String::from("plan"),
            exit: -1,
            detail: error.diagnostic().message().to_owned(),
        }
    })?;
    let roots = capture.roots.clone();
    let normalized = normalize_argv(&argv, &roots);
    let mut inputs = BTreeSet::new();
    for source in &target.sources {
        // The importers lower the target sources relative to the sample
        // directory (the pbxproj importer spells that `@repo/<rel>`);
        // the recorded oracle lists them from the checkout root, so the
        // planned side anchors them under the tuple's project the same
        // way.
        let relative = source
            .strip_prefix("@repo/")
            .unwrap_or(source.as_str())
            .trim_start_matches("./");
        let anchored = if relative.starts_with('/') {
            relative.to_owned()
        } else {
            format!(
                "{}/{}",
                capture.tuple.project.trim_end_matches('/'),
                relative
            )
        };
        inputs.insert(map_path_part(&anchored, &roots));
    }
    Ok(vec![PlannedInvocation {
        tu: target.name.clone(),
        tool: argv
            .first()
            .map(|tool| tool.rsplit('/').next().unwrap_or(tool).to_owned())
            .unwrap_or_default(),
        flags: normalized.flags,
        inputs,
    }])
}

/// Lowers the capture's tuple through the real `SwiftPM` importer.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the manifest is outside the
/// declarative subset, the lowering fails, or the tuple names a target
/// the package does not carry; [`XtaskError::RepoFile`] when a file
/// cannot be read.
fn swift_pm_target(
    capture: &ArgvCapture,
    manifest_path: &Path,
) -> XtaskResult<(Project, hbr_model::Target)> {
    let manifest_text =
        std::fs::read_to_string(manifest_path).map_err(|source| io_repo(manifest_path, source))?;
    let package =
        hbr_swiftpm::parse_manifest(&manifest_text).map_err(|reason| XtaskError::OracleStep {
            step: String::from("plan"),
            exit: -1,
            detail: format!(
                "tuple {}'s manifest is outside the declarative subset ({}) and the planned \
                 synthesis does not spawn the dump-package fallback",
                capture.tuple.id, reason.detail
            ),
        })?;
    let package_dir = manifest_path.parent().unwrap_or(Path::new("."));
    let resolved_path = package_dir.join("Package.resolved");
    let resolved = if resolved_path.is_file() {
        let text = std::fs::read_to_string(&resolved_path)
            .map_err(|source| io_repo(&resolved_path, source))?;
        Some(
            hbr_swiftpm::PackageResolved::from_json(&text)
                .map_err(|error| resolution_error("plan", &error.diagnostic()))?,
        )
    } else {
        None
    };
    // The end-to-end import: the discovery module materializes the
    // target's sources from disk (the CLI import path's real seam), so
    // the planned TU's inputs are the target's real files.
    let lowered = hbr_swiftpm::lower_package_at(package_dir, &package, resolved.as_ref())
        .map_err(|error| resolution_error("plan", &error.diagnostic()))?;
    let target = lowered
        .targets
        .iter()
        .find(|target| target.name == capture.tuple.target)
        .ok_or_else(|| XtaskError::OracleStep {
            step: String::from("plan"),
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
    capture: &ArgvCapture,
    package_dir: &Path,
) -> XtaskResult<(Project, hbr_model::Target)> {
    let mut projects = Vec::new();
    let entries = std::fs::read_dir(package_dir).map_err(|source| io_repo(package_dir, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| io_repo(package_dir, source))?;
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
    let xcodeproj = projects.first().ok_or_else(|| XtaskError::OracleStep {
        step: String::from("plan"),
        exit: -1,
        detail: format!(
            "tuple {} points at project {} which carries no .xcodeproj",
            capture.tuple.id, capture.tuple.project
        ),
    })?;
    let pbxproj_path = xcodeproj.join("project.pbxproj");
    let text =
        std::fs::read_to_string(&pbxproj_path).map_err(|source| io_repo(&pbxproj_path, source))?;
    let project = hbr_pbxproj::import_project(&text, package_dir)
        .map_err(|error| resolution_error("plan", &error.diagnostic()))?;
    let target = project
        .targets
        .iter()
        .find(|target| target.name == capture.tuple.target)
        .ok_or_else(|| XtaskError::OracleStep {
            step: String::from("plan"),
            exit: -1,
            detail: format!(
                "tuple {} names target {} which the project does not carry",
                capture.tuple.id, capture.tuple.target
            ),
        })?
        .clone();
    Ok((project, target))
}

/// Maps a foreign diagnostic (the resolution's typed errors) into the
/// oracle-step error, keeping the original message as the detail.
fn resolution_error(step: &'static str, diagnostic: &hbr_diag::Diagnostic) -> XtaskError {
    XtaskError::OracleStep {
        step: step.to_owned(),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    }
}

/// The shrink-only ratchet: the known unexplained oracle-only flags, per
/// tuple and per TU, that the A2 verdict accepts. Entries only ever
/// enter through [`Self::ratchet`] (a human consciously accepting a
/// divergence, in a reviewed change) and leave through the refresh's
/// shrink ([`Self::remove_matched`]) — the file can only shrink (A3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArgvRatchet {
    tuples: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
}

impl ArgvRatchet {
    /// Accepts `flags` as known unexplained oracle-only flags of `tu` in
    /// `tuple_id` (the A3 ratchet branch; a human decision, never taken
    /// by the machine).
    pub fn ratchet<'f>(
        &mut self,
        tuple_id: &str,
        tu: &str,
        flags: impl IntoIterator<Item = &'f str>,
    ) {
        let entry = self
            .tuples
            .entry(tuple_id.to_owned())
            .or_default()
            .entry(tu.to_owned())
            .or_default();
        for flag in flags {
            entry.insert(flag.to_owned());
        }
    }

    /// `true` when the ratchet covers `flag` for `tu` in `tuple_id`.
    #[must_use]
    pub fn covers(&self, tuple_id: &str, tu: &str, flag: &str) -> bool {
        self.tuples
            .get(tuple_id)
            .and_then(|tus| tus.get(tu))
            .is_some_and(|flags| flags.contains(flag))
    }

    /// The ratchet flags of one TU, sorted (empty when the TU carries
    /// none).
    #[must_use]
    pub fn covered(&self, tuple_id: &str, tu: &str) -> BTreeSet<String> {
        self.tuples
            .get(tuple_id)
            .and_then(|tus| tus.get(tu))
            .cloned()
            .unwrap_or_default()
    }

    /// Removes the flags of `tu` in `tuple_id` that now match or no
    /// longer appear — the shrink; returns the removed flags, sorted.
    pub fn remove_matched(
        &mut self,
        tuple_id: &str,
        tu: &str,
        flags: &BTreeSet<String>,
    ) -> Vec<String> {
        let Some(entry) = self
            .tuples
            .get_mut(tuple_id)
            .and_then(|tus| tus.get_mut(tu))
        else {
            return Vec::new();
        };
        let removed: Vec<String> = entry.intersection(flags).cloned().collect();
        for flag in &removed {
            entry.remove(flag);
        }
        if entry.is_empty() {
            if let Some(tus) = self.tuples.get_mut(tuple_id) {
                tus.remove(tu);
            }
            if self
                .tuples
                .get(tuple_id)
                .is_none_or(std::collections::BTreeMap::is_empty)
            {
                self.tuples.remove(tuple_id);
            }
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
            tuples: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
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
        Ok(ArgvRatchet {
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
pub fn load_ratchet(path: &Path) -> XtaskResult<ArgvRatchet> {
    if !path.exists() {
        return Ok(ArgvRatchet::default());
    }
    let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
    ArgvRatchet::from_json_text(&text)
}

/// Saves the ratchet (sorted JSON, schema header).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the file cannot be written.
pub fn save_ratchet(path: &Path, ratchet: &ArgvRatchet) -> XtaskResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| io_repo(parent, source))?;
    }
    let text = serde_json::to_string_pretty(&ratchet.to_json_value())
        .unwrap_or_else(|_| String::from("{}"));
    std::fs::write(path, format!("{text}\n")).map_err(|source| io_repo(path, source))
}

/// One TU's row of the conformance report: the per-TU classification
/// counts the table renders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TuSummary {
    /// The tuple id.
    pub tuple: String,
    /// The translation unit.
    pub tu: String,
    /// The tool the TU compiles with.
    pub tool: String,
    /// `true` when the planned side synthesizes this TU at all.
    pub planned_present: bool,
    /// How many non-allowlisted oracle flags were compared (the inputs
    /// pseudo-flag counts as one).
    pub flags_compared: usize,
    /// How many compared flags (or the inputs) match the oracle.
    pub matched: usize,
    /// How many oracle flags the allowlist covers (never compared).
    pub allowlisted: usize,
    /// How many compared oracle-only flags a ratchet entry covers.
    pub ratcheted: usize,
    /// How many oracle-only flags are unexplained (A3 regressions).
    pub oracle_only: usize,
    /// How many hobereau-only flags the oracle does not carry (report
    /// only — the FENCE: reports do not change planning).
    pub ours_only: usize,
}

/// One compared flag's finding: which tuple, which TU, which flag (the
/// inputs pseudo-flag rides as the `(inputs)` flag) and whether the planned
/// side carries the flag at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlagFinding {
    /// The tuple id.
    pub tuple: String,
    /// The translation unit.
    pub tu: String,
    /// The flag (or the `(inputs)` pseudo-flag, or `(invocation)` when
    /// the planned side synthesizes no such TU).
    pub flag: String,
    /// Whether the planned side carries the flag (a value difference
    /// when `true`, an absent flag when `false`).
    pub ours_present: bool,
}

/// The conformance report (A2's evidence): the per-TU rows, the
/// oracle-only findings (unexplained oracle-only flags — A3's regressions),
/// the hobereau-only findings (report only) and the improvements (ratcheted
/// flags that now match or vanished — the shrink candidates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgvReport {
    /// The report schema ([`REPORT_SCHEMA`]).
    pub schema: String,
    /// The command label (`argv-oracle-diff`).
    pub command: String,
    /// How many captured tuples were checked.
    pub tuples_checked: usize,
    /// How many recorded TUs were checked.
    pub tus_checked: usize,
    /// The per-TU rows (sorted by tuple, then TU).
    pub tuples: Vec<TuSummary>,
    /// The unexplained oracle-only flags per TU (A2's report lists them;
    /// a non-empty list fails the verdict — A3's regressions).
    pub oracle_only: Vec<FlagFinding>,
    /// The hobereau-only flags per TU (report only).
    pub ours_only: Vec<FlagFinding>,
    /// The ratcheted flags that now match or vanished (the refresh's
    /// shrink candidates).
    pub improvements: Vec<FlagFinding>,
    /// The A2/A3 verdict: `true` when no unexplained oracle-only flag
    /// exists.
    pub conformance: bool,
}

impl ArgvReport {
    /// The report as a JSON value (the golden rendering).
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The conformance engine (A2): for every recorded invocation, resolve
/// the same TU through `planned_for` (the real synthesis seam) and
/// classify every flag — allowlisted flags are never compared, matching
/// flags count, ratcheted oracle-only flags count, any unexplained
/// oracle-only flag is a regression (A3), and hobereau-only flags are
/// report-only (the FENCE). The TU's inputs compare under the
/// `(inputs)` pseudo-flag; a TU the planned side does not
/// synthesize at all is one `(invocation)` regression.
///
/// # Errors
///
/// Whatever `planned_for` raises (a ghost target, an unparsable sample)
/// — the diff refuses rather than skipping a TU (P2: never silently
/// skip).
pub fn diff(
    captures: &[ArgvCapture],
    ratchet: &ArgvRatchet,
    planned_for: &mut dyn FnMut(&ArgvCapture) -> XtaskResult<Vec<PlannedInvocation>>,
) -> XtaskResult<ArgvReport> {
    let mut report = ArgvReport {
        schema: REPORT_SCHEMA.to_owned(),
        command: String::from("argv-oracle-diff"),
        tuples_checked: captures.len(),
        tus_checked: 0,
        tuples: Vec::new(),
        oracle_only: Vec::new(),
        ours_only: Vec::new(),
        improvements: Vec::new(),
        conformance: true,
    };
    for capture in captures {
        let planned = planned_for(capture)?;
        for invocation in &capture.invocations {
            report.tus_checked += 1;
            let row = compare_invocation(capture, invocation, &planned, ratchet, &mut report);
            report.tuples.push(row);
        }
    }
    let finding_key = |finding: &FlagFinding| {
        (
            finding.tuple.clone(),
            finding.tu.clone(),
            finding.flag.clone(),
        )
    };
    report.oracle_only.sort_by_key(finding_key);
    report.ours_only.sort_by_key(finding_key);
    report.improvements.sort_by_key(finding_key);
    report
        .tuples
        .sort_by(|a, b| (&a.tuple, &a.tu).cmp(&(&b.tuple, &b.tu)));
    report.conformance = report.oracle_only.is_empty();
    Ok(report)
}

/// Compares one recorded invocation against the planned side (the A2
/// engine body): classifies every oracle flag — allowlisted, matched,
/// ratcheted, oracle-only — and the TU's inputs as the
/// [`INPUTS_FLAG`] pseudo-flag, lists the hobereau-only flags (report
/// only, the FENCE), lists the ratcheted flags that now match or
/// vanished (the shrink candidates) and returns the TU's row. A TU the
/// planned side does not synthesize is one `(invocation)` regression.
fn compare_invocation(
    capture: &ArgvCapture,
    invocation: &Invocation,
    planned: &[PlannedInvocation],
    ratchet: &ArgvRatchet,
    report: &mut ArgvReport,
) -> TuSummary {
    let tuple_id = capture.tuple.id.as_str();
    let oracle = normalize_invocation(&invocation.argv, &capture.roots, &capture.response_files);
    let mut row = TuSummary {
        tuple: tuple_id.to_owned(),
        tu: invocation.tu.clone(),
        tool: invocation.tool.clone(),
        planned_present: true,
        flags_compared: 0,
        matched: 0,
        allowlisted: 0,
        ratcheted: 0,
        oracle_only: 0,
        ours_only: 0,
    };
    let finding = |flag: String, ours_present: bool| FlagFinding {
        tuple: tuple_id.to_owned(),
        tu: invocation.tu.clone(),
        flag,
        ours_present,
    };
    let Some(planned) = planned
        .iter()
        .find(|planned| planned.tu == invocation.tu && planned.tool == invocation.tool)
    else {
        row.planned_present = false;
        row.oracle_only += 1;
        report
            .oracle_only
            .push(finding(String::from("(invocation)"), false));
        return row;
    };
    let mut now_matching: BTreeSet<String> = BTreeSet::new();
    for (flag, values) in &oracle.flags {
        if is_allowlisted(flag) {
            row.allowlisted += 1;
            continue;
        }
        row.flags_compared += 1;
        match planned.flags.get(flag) {
            Some(ours) if ours == values => {
                row.matched += 1;
                now_matching.insert(flag.clone());
            }
            _ if ratchet.covers(tuple_id, &invocation.tu, flag) => {
                row.ratcheted += 1;
            }
            _ => {
                row.oracle_only += 1;
                report
                    .oracle_only
                    .push(finding(flag.clone(), planned.flags.contains_key(flag)));
            }
        }
    }
    // The TU's inputs compare as one pseudo-flag.
    row.flags_compared += 1;
    if planned.inputs == oracle.inputs {
        row.matched += 1;
        now_matching.insert(INPUTS_FLAG.to_owned());
    } else if ratchet.covers(tuple_id, &invocation.tu, INPUTS_FLAG) {
        row.ratcheted += 1;
    } else {
        row.oracle_only += 1;
        report
            .oracle_only
            .push(finding(INPUTS_FLAG.to_owned(), !planned.inputs.is_empty()));
    }
    // The hobereau-only side: flags ours plans that the oracle does not
    // carry (allowlisted flags are intentional by definition); report
    // only (the FENCE).
    for flag in planned.flags.keys() {
        if !oracle.flags.contains_key(flag) && !is_allowlisted(flag) {
            row.ours_only += 1;
            report.ours_only.push(finding(flag.clone(), true));
        }
    }
    if oracle.inputs.is_empty() && !planned.inputs.is_empty() {
        row.ours_only += 1;
        report.ours_only.push(finding(INPUTS_FLAG.to_owned(), true));
    }
    // A ratcheted flag that now matches or no longer appears in the
    // capture can no longer mismatch: an improvement, and the refresh's
    // shrink candidate.
    for flag in ratchet.covered(tuple_id, &invocation.tu) {
        let vanished = !oracle.flags.contains_key(&flag) && flag != INPUTS_FLAG;
        if vanished || now_matching.contains(&flag) {
            report
                .improvements
                .push(finding(flag.clone(), planned.flags.contains_key(&flag)));
        }
    }
    row
}

/// The human table (the A2 "lists oracle-only and hobereau-only flags
/// per TU"): one row per TU with the per-classification counts, the
/// findings named, the verdict last. Deterministic — sorted keys, no
/// wall clock.
#[must_use]
pub fn render_report_table(report: &ArgvReport) -> String {
    use std::fmt::Write as _;

    let mut table = String::new();
    let _ = writeln!(table, "argv oracle (HM-40)");
    let _ = writeln!(
        table,
        "tuple                tu                     tool    compared matched ratcheted \
         allowlisted oracle-only ours-only"
    );
    for row in &report.tuples {
        let _ = writeln!(
            table,
            "{:<20} {:<22} {:<7} {:>8} {:>7} {:>9} {:>11} {:>11} {:>9}",
            row.tuple,
            row.tu,
            row.tool,
            row.flags_compared,
            row.matched,
            row.ratcheted,
            row.allowlisted,
            row.oracle_only,
            row.ours_only,
        );
    }
    if report.oracle_only.is_empty() {
        let _ = writeln!(table, "conformance: ok");
    } else {
        let _ = writeln!(table, "conformance: REGRESSED");
        for finding in &report.oracle_only {
            let ours = if finding.ours_present {
                "differs on the planned side"
            } else {
                "absent from the planned side"
            };
            let _ = writeln!(
                table,
                "ORACLE-ONLY {} {} {}: {}",
                finding.tuple, finding.tu, finding.flag, ours,
            );
        }
    }
    for finding in &report.ours_only {
        let _ = writeln!(
            table,
            "OURS-ONLY {} {} {}: the planned side carries it, the oracle does not",
            finding.tuple, finding.tu, finding.flag,
        );
    }
    for finding in &report.improvements {
        let _ = writeln!(
            table,
            "improvement {} {} {}: the ratcheted flag now matches or vanished",
            finding.tuple, finding.tu, finding.flag,
        );
    }
    table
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

/// The refresh verdict: the refusal state, the recorded stamps (A1), the
/// captures written and the ratchet shrink the run performed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArgvRefreshVerdict {
    /// The command label (`argv-oracle-refresh`).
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
    /// The recorded SDK version (the `-showBuildSettings` probe's
    /// resolved `SDK_VERSION`).
    pub sdk_version: String,
    /// The tuple ids whose capture files were written, sorted.
    pub captures_written: Vec<String>,
    /// The ratchet entries the refresh removed (the A3 shrink), sorted.
    pub ratchet_removed: Vec<String>,
}

/// The one-command refresh (A1): probe `xcodebuild -version` for the
/// version/build stamps (a failed probe is an honest refusal — no
/// writes), probe `-showBuildSettings -json` for the SDK version stamp,
/// then per tuple run the real `xcodebuild` build into a scratch
/// derived-data path, locate the build description manifest the run
/// persisted (ADR-0018 decision 1), ingest it through
/// [`hbr_exec::manifest::parse_llbuild_manifest`], and write the stamped
/// capture; finally shrink the ratchet (remove the flags that now match
/// or vanished; never add an entry — A3).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a file cannot be read or written,
/// [`XtaskError::FrontMatter`] when the tuples manifest or a written
/// capture does not validate, [`XtaskError::OracleStep`] when a capture
/// or stamp step fails.
pub fn refresh(
    root: &Path,
    tuples: Option<&Path>,
    captures_dir: Option<&Path>,
    ratchet_path: Option<&Path>,
    derived_dir: Option<&Path>,
    runner: Runner<'_>,
) -> XtaskResult<ArgvRefreshVerdict> {
    let tuples_path = tuples.map_or_else(|| root.join(DEFAULT_TUPLES), Path::to_path_buf);
    let captures = captures_dir.map_or_else(|| root.join(DEFAULT_CAPTURES_DIR), Path::to_path_buf);
    let ratchet_file = ratchet_path.map_or_else(|| root.join(DEFAULT_RATCHET), Path::to_path_buf);
    let derived_root = derived_dir.map_or_else(|| root.join(DEFAULT_DERIVED), Path::to_path_buf);
    let manifest = load_tuples(root, &tuples_path)?;

    // The A1 stamp probes: `xcodebuild -version` records the version and
    // the build number; `-showBuildSettings -json` records the SDK
    // version (the HM-39 A3 stamp source). A host without the tool
    // refuses honestly before any write (the corpus A1 verdict pattern).
    let refused = |()| {
        Ok(ArgvRefreshVerdict {
            command: String::from("argv-oracle-refresh"),
            refused: true,
            refusal_reason: String::from(NO_XCODEBUILD_REFUSAL),
            xcode_version: String::new(),
            xcode_build: String::new(),
            sdk_version: String::new(),
            captures_written: Vec::new(),
            ratchet_removed: Vec::new(),
        })
    };
    let version_output = match run_step(
        "xcode-version",
        &[String::from("xcodebuild"), String::from("-version")],
        root,
        runner,
        String::from("argv-oracle-xcode-version"),
    ) {
        Ok(response) => String::from_utf8_lossy(&response.stdout).to_string(),
        Err(_) => return refused(()),
    };
    let mut lines = version_output.lines();
    let xcode_version = lines.next().unwrap_or_default().trim().to_owned();
    let xcode_build = lines
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches("Build version ")
        .to_owned();
    let first = manifest.first().ok_or_else(|| {
        manifest_error(
            &tuples_path.display().to_string(),
            String::from("the manifest carries no tuple"),
        )
    })?;
    let mut stamp_argv = vec![
        String::from("xcodebuild"),
        String::from("-showBuildSettings"),
        String::from("-json"),
    ];
    stamp_argv.extend(crate::oracle::xcodebuild_project_flags(root, first)?);
    let sdk_version = run_step(
        "xcode-sdk-stamp",
        &stamp_argv,
        &root.join(&first.project),
        runner,
        String::from("argv-oracle-sdk-stamp"),
    )
    .ok()
    .and_then(|response| captured_sdk_version(&String::from_utf8_lossy(&response.stdout)).ok())
    .map_or_else(|| probe_sdk_version(root, first, runner), Ok)?;

    let stamps = CaptureStamps {
        xcode_version: xcode_version.clone(),
        xcode_build: xcode_build.clone(),
        sdk_version: sdk_version.clone(),
    };
    let mut captures_written = Vec::new();
    for tuple in &manifest {
        capture_tuple(root, tuple, &captures, &derived_root, &stamps, runner)?;
        captures_written.push(tuple.id.clone());
    }
    let ratchet_removed = shrink_ratchet(root, &captures, &ratchet_file)?;

    Ok(ArgvRefreshVerdict {
        command: String::from("argv-oracle-refresh"),
        refused: false,
        refusal_reason: String::new(),
        xcode_version,
        xcode_build,
        sdk_version,
        captures_written,
        ratchet_removed,
    })
}

/// Captures one tuple through the runner seam: builds the real
/// `xcodebuild` argv for the sample (a `Package.swift` rides `-scheme`,
/// a `.xcodeproj` rides `-project` + `-target`), runs the build into the
/// tuple's scratch derived-data path, locates the persisted build
/// description manifest, ingests it and writes the stamped capture.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when a build step, the manifest location,
/// the ingestion or the SDK-root extraction fails,
/// Builds the real `xcodebuild` capture argv for one tuple: a
/// `Package.swift` rides `-scheme <target>`, an `.xcodeproj` rides
/// `-project <name> -target <target>`; the configuration, the SDK and
/// the scratch derived-data path complete the request (ADR-0018: the
/// run persists the build description bundle under the derived path).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the sample carries neither a
/// `Package.swift` nor an `.xcodeproj`.
fn xcodebuild_capture_argv(root: &Path, tuple: &Tuple, derived: &Path) -> XtaskResult<Vec<String>> {
    let mut argv = vec![String::from("xcodebuild")];
    argv.extend(crate::oracle::xcodebuild_project_flags(root, tuple)?);
    argv.extend([
        String::from("-derivedDataPath"),
        derived.display().to_string(),
    ]);
    Ok(argv)
}

/// [`XtaskError::RepoFile`] when the capture cannot be written.
fn capture_tuple(
    root: &Path,
    tuple: &Tuple,
    captures_dir: &Path,
    derived_root: &Path,
    stamps: &CaptureStamps,
    runner: Runner<'_>,
) -> XtaskResult<()> {
    let derived = derived_root.join(&tuple.id);
    // The capture builds into a clean scratch root: Xcode skips persisting
    // the task store when it reuses a cached build description from an
    // earlier run (the first build from a pristine root persists it).
    if derived.exists() {
        std::fs::remove_dir_all(&derived).map_err(|source| io_repo(&derived, source))?;
    }
    let argv = xcodebuild_capture_argv(root, tuple, &derived)?;
    run_step(
        "capture",
        &argv,
        &root.join(&tuple.project),
        &mut *runner,
        format!("capture-{}", tuple.id),
    )?;
    let mut manifest_path = locate_manifest(&derived)?;
    // On a pristine derived-data root Xcode 26.4 persists the build
    // description with its task store only on the next (incremental)
    // build; run it once more when the first build left no task store.
    if !manifest_path.with_file_name("task-store.msgpack").is_file() {
        run_step(
            "capture",
            &argv,
            &root.join(&tuple.project),
            runner,
            format!("capture-{}", tuple.id),
        )?;
        manifest_path = locate_manifest(&derived)?;
    }
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|source| io_repo(&manifest_path, source))?;
    let manifest_invocations =
        hbr_exec::manifest::parse_llbuild_manifest(&manifest_text).map_err(|error| {
            XtaskError::OracleStep {
                step: String::from("capture"),
                exit: -1,
                detail: error.diagnostic().message().to_owned(),
            }
        })?;
    // Xcode 26.4 serialises Swift compilations as
    // `swift-driver-compilation` nodes with no `args`; the SwiftDriver
    // argv lives in the bundle's sibling task store. When that store
    // carries a SwiftDriver record it is the recorded oracle (the
    // non-swiftc shell support commands the planned side never
    // synthesizes are dropped); an older Xcode without the record keeps
    // the manifest's shell invocations.
    let task_store_path = manifest_path.with_file_name("task-store.msgpack");
    let task_invocations = if task_store_path.is_file() {
        let task_bytes =
            std::fs::read(&task_store_path).map_err(|source| io_repo(&task_store_path, source))?;
        hbr_exec::manifest::parse_task_store_invocations(&task_bytes).map_err(|error| {
            XtaskError::OracleStep {
                step: String::from("capture"),
                exit: -1,
                detail: error.diagnostic().message().to_owned(),
            }
        })?
    } else {
        Vec::new()
    };
    let invocations = if task_invocations.is_empty() {
        manifest_invocations
    } else {
        task_invocations
    };
    if invocations.is_empty() {
        return Err(XtaskError::OracleStep {
            step: String::from("capture"),
            exit: -1,
            detail: format!(
                "the recorded manifest {} and its task store carry no tool invocations (fail \
                 closed)",
                manifest_path.display()
            ),
        });
    }
    let invocations: Vec<Invocation> = invocations
        .into_iter()
        .map(|invocation| Invocation {
            tu: invocation.tu,
            tool: invocation.tool,
            argv: invocation.argv,
            working_directory: invocation.working_directory,
        })
        .collect();
    // The roots the path mapping anchors on: the checkout root, the
    // tuple's derived root and the SDK root the recorded argv carried.
    let repo_root = root
        .canonicalize()
        .map_err(|source| io_repo(root, source))?
        .display()
        .to_string();
    let derived_canonical = derived
        .canonicalize()
        .map_err(|source| io_repo(&derived, source))?
        .display()
        .to_string();
    let sdk_root = invocations
        .iter()
        .flat_map(|invocation| invocation.argv.iter())
        .find(|token| {
            token.starts_with('/')
                && std::path::Path::new(token)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("sdk"))
        })
        .cloned();
    // The response files the recorded argv names (`@<path>`, Xcode
    // 26.4's SwiftDriver `@<target>.SwiftFileList` source list): the
    // capture records the lines verbatim so the diff-time normalizer can
    // expand the TU's source inputs without the recorded argv changing.
    let mut response_files = BTreeMap::new();
    for invocation in &invocations {
        for token in &invocation.argv {
            let Some(path) = token.strip_prefix('@') else {
                continue;
            };
            let path = Path::new(path);
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(path).map_err(|source| io_repo(path, source))?;
            let lines: Vec<String> = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| line.trim_matches('"').to_owned())
                .collect();
            response_files.insert(path.display().to_string(), lines);
        }
    }
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: tuple.clone(),
        stamps: stamps.clone(),
        roots: CaptureRoots {
            repo: repo_root,
            derived: Some(derived_canonical),
            sdk: sdk_root,
        },
        manifest_path: manifest_path
            .strip_prefix(&derived)
            .unwrap_or(&manifest_path)
            .display()
            .to_string(),
        response_files,
        invocations,
    };
    std::fs::create_dir_all(captures_dir).map_err(|source| io_repo(captures_dir, source))?;
    let path = captures_dir.join(format!("{}.json", tuple.id));
    let text = serde_json::to_string_pretty(&capture.to_json_value())
        .unwrap_or_else(|_| String::from("{}"));
    std::fs::write(&path, format!("{text}\n")).map_err(|source| io_repo(&path, source))
}

/// Locates the build description manifest the build persisted under the
/// tuple's derived root: files named `manifest.json`, deterministic
/// sorted order (the newest signature sorts last), fail closed when the
/// run persisted none (ADR-0018 decision 3's fallback question rides the
/// macOS job).
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when no manifest exists under the root.
fn locate_manifest(derived: &Path) -> XtaskResult<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![derived.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|source| io_repo(&dir, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| io_repo(&dir, source))?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().is_some_and(|name| name == "manifest.json") {
                found.push(path);
            }
        }
    }
    found.sort();
    // Prefer the bundle that carries its sibling task store (the Xcode
    // 26.4 SwiftDriver argv source); a stale planning-only bundle left
    // beside a complete one must not shadow it.
    let chosen = found
        .iter()
        .rev()
        .find(|path| path.with_file_name("task-store.msgpack").is_file())
        .or_else(|| found.last())
        .cloned();
    chosen.ok_or_else(|| XtaskError::OracleStep {
        step: String::from("capture"),
        exit: -1,
        detail: format!(
            "the build persisted no build description manifest under {} (fail closed)",
            derived.display()
        ),
    })
}

/// Probes the SDK version stamp from `xcodebuild -showsdks` when the
/// per-tuple `-showBuildSettings -json` probe yields no settings (the
/// SwiftPM-package shape on Xcode 26.4 prints an empty array): the
/// `-showsdks` inventory is real xcodebuild output naming the SDK
/// version, so the stamp stays measured, never invented.
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the inventory cannot be read or names
/// no SDK matching the tuple's `sdk`.
fn probe_sdk_version(root: &Path, tuple: &Tuple, runner: Runner<'_>) -> XtaskResult<String> {
    let output = run_step(
        "xcode-sdk-stamp",
        &[String::from("xcodebuild"), String::from("-showsdks")],
        root,
        runner,
        String::from("argv-oracle-sdk-inventory"),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let sdk_token = format!("-sdk {}", tuple.sdk);
    for line in stdout.lines() {
        let Some((label, _)) = line.split_once(&sdk_token) else {
            continue;
        };
        if let Some(version) = label.split_whitespace().next_back()
            && version
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_digit())
        {
            return Ok(version.to_owned());
        }
    }
    Err(XtaskError::OracleStep {
        step: String::from("xcode-sdk-stamp"),
        exit: -1,
        detail: format!(
            "the `xcodebuild -showsdks` inventory names no SDK matching {} (fail closed)",
            tuple.sdk
        ),
    })
}

/// Extracts the SDK version stamp from the `-showBuildSettings -json`
/// probe output (the first object's `buildSettings.SDK_VERSION`; A1's
/// "with Xcode version stamps").
///
/// # Errors
///
/// [`XtaskError::OracleStep`] when the output is not the settings JSON
/// or carries no `SDK_VERSION`.
fn captured_sdk_version(stdout: &str) -> XtaskResult<String> {
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|detail| XtaskError::OracleStep {
            step: String::from("xcode-sdk-stamp"),
            exit: -1,
            detail: format!("the SDK stamp probe output is not the settings JSON: {detail}"),
        })?;
    let objects = parsed.as_array().ok_or_else(|| XtaskError::OracleStep {
        step: String::from("xcode-sdk-stamp"),
        exit: -1,
        detail: String::from("the SDK stamp probe output is not the array of targets"),
    })?;
    for object in objects {
        if let Some(version) = object
            .get("buildSettings")
            .and_then(|settings| settings.get("SDK_VERSION"))
            .and_then(serde_json::Value::as_str)
        {
            return Ok(version.to_owned());
        }
    }
    Err(XtaskError::OracleStep {
        step: String::from("xcode-sdk-stamp"),
        exit: -1,
        detail: String::from(
            "the SDK stamp probe carries no SDK_VERSION (A1: captures record the SDK version)",
        ),
    })
}

/// The A3 shrink (the last stage of [`refresh`]): re-diff the fresh
/// captures and remove the ratchet entries that now match or vanished;
/// the refresh never adds an entry. Returns the removed
/// `tuple:tu:flag` labels, sorted.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the captures or the ratchet file cannot
/// be read or written, [`XtaskError::OracleStep`] when a fresh capture's
/// planning fails, [`XtaskError::FrontMatter`] when a capture does not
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
        let planned = planned_invocations(root, capture, "oracle-fingerprint")?;
        for invocation in &capture.invocations {
            let oracle =
                normalize_invocation(&invocation.argv, &capture.roots, &capture.response_files);
            let Some(planned) = planned
                .iter()
                .find(|planned| planned.tu == invocation.tu && planned.tool == invocation.tool)
            else {
                continue;
            };
            let mut now_matching: BTreeSet<String> = BTreeSet::new();
            for (flag, values) in &oracle.flags {
                if !is_allowlisted(flag)
                    && planned.flags.get(flag).is_some_and(|ours| ours == values)
                {
                    now_matching.insert(flag.clone());
                }
            }
            if planned.inputs == oracle.inputs {
                now_matching.insert(INPUTS_FLAG.to_owned());
            }
            // A ratcheted flag that no longer appears in the capture can
            // no longer mismatch either — it is dead weight, and the
            // shrink removes it (the improvements list's "vanished"
            // branch).
            let mut shrunk = now_matching;
            for flag in ratchet.covered(&capture.tuple.id, &invocation.tu) {
                if flag != INPUTS_FLAG && !oracle.flags.contains_key(&flag) {
                    shrunk.insert(flag);
                }
            }
            for removed in ratchet.remove_matched(&capture.tuple.id, &invocation.tu, &shrunk) {
                ratchet_removed.push(format!(
                    "{}:{}:{}",
                    capture.tuple.id, invocation.tu, removed
                ));
            }
        }
    }
    if !ratchet_removed.is_empty() {
        save_ratchet(ratchet_file, &ratchet)?;
    }
    ratchet_removed.sort();
    Ok(ratchet_removed)
}
