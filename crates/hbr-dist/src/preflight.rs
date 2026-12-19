//! The preflight validator (HM-84): data-driven rules with ID,
//! severity, evidence and remediation, evaluated over a real bundle —
//! an `.app` directory, an `.xcarchive` or the IPA the HM-83 exporter
//! writes — with the `--as-of` evaluation of the date-dependent rules
//! (A4). The rules live in the parsed data file
//! [`PREFLIGHT_RULES_TOML`], never hard-coded into the engine.
//!
//! Plan pins, quoted verbatim from `milestones/HM-84.md`:
//!
//! > **A1** "Each rule has an ID, severity, evidence and remediation;
//! > a golden report exists for a fixture failing multiple rules."
//! > **A2** "A device framework containing a simulator slice is
//! > reported with the slice and framework named."
//! > **A3** "Required-reason API usage detected in the binary without
//! > a matching privacy manifest declaration is reported."
//! > **A4** "The rules data file carries effective-from dates and
//! > --as-of evaluates date-dependent rules."

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{DistError, DistResult};
use crate::macho::slices;

/// The rules data file, parsed at evaluation time (the annual policy
/// cycle updates this file, not the engine).
pub const PREFLIGHT_RULES_TOML: &str = include_str!("preflight_rules.toml");

/// The required-reason API categories and their documented symbol
/// markers (the Apple-published required-reason API lists; the
/// category is reported when any marker appears in a linked binary).
const REQUIRED_REASON_CATEGORIES: &[(&str, &[&str])] = &[
    (
        "NSPrivacyAccessedAPICategoryFileTimestamp",
        &[
            "stat$INODE64",
            "fstatat",
            "getattrlist",
            "utimensat",
            "utimes",
            "futimes",
            "futimens",
            "lstat",
            "NSFileCreationDate",
            "NSFileModificationDate",
            "NSURLContentModificationDateKey",
            "NSURLCreationDateKey",
            "fileModificationDate",
        ],
    ),
    (
        "NSPrivacyAccessedAPICategorySystemBootTime",
        &["systemUptime", "kern.boottime", "mach_absolute_time"],
    ),
    (
        "NSPrivacyAccessedAPICategoryDiskSpace",
        &[
            "NSFileSystemFreeSize",
            "NSURLVolumeAvailableCapacityKey",
            "statvfs",
            "statfs",
            "fstatfs",
            "f_statfs",
        ],
    ),
    (
        "NSPrivacyAccessedAPICategoryActiveKeyboards",
        &["activeInputModes"],
    ),
    (
        "NSPrivacyAccessedAPICategoryUserDefaults",
        &["NSUserDefaults"],
    ),
];

/// The protected-API markers the usage-description rule infers from the
/// linked binaries (the marker in the code implies the Info.plist key).
const USAGE_DESCRIPTION_MARKERS: &[(&str, &str)] = &[
    ("UIImagePickerController", "NSCameraUsageDescription"),
    ("CLLocationManager", "NSLocationWhenInUseUsageDescription"),
    ("AVAudioRecorder", "NSMicrophoneUsageDescription"),
];

/// The one rule row of the data file (A1: ID, severity, evidence,
/// remediation — plus the effective-from date and the evaluator kind).
#[derive(Clone, Debug, Deserialize)]
pub struct PreflightRule {
    /// The stable rule ID the findings name.
    pub id: String,
    /// The severity (`error` or `warning`).
    pub severity: String,
    /// The rule's title (what passing means).
    pub title: String,
    /// What the rule's evidence names (the A1 contract).
    pub evidence: String,
    /// The concrete remediation step.
    pub remediation: String,
    /// The optional `parameter` (the evaluator's tunable, e.g. the
    /// minimum-OS floor).
    pub parameter: Option<String>,
    /// The optional effective-from date (`YYYY-MM-DD`) the `--as-of`
    /// evaluation honors (A4).
    pub effective_from: Option<String>,
    /// The evaluator kind that implements the rule.
    pub kind: String,
}

/// The parsed rules file.
#[derive(Debug, Deserialize)]
struct PreflightRules {
    rule: Vec<PreflightRule>,
}

/// Parses the rules data file.
fn parse_rules() -> DistResult<PreflightRules> {
    toml::from_str(PREFLIGHT_RULES_TOML).map_err(|error| DistError::PreflightInputInvalid {
        detail: format!("the preflight rules data file does not parse: {error}"),
    })
}

/// The finding severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreflightSeverity {
    /// A rejection cause: the store refuses the artifact.
    Error,
    /// A quality or posture concern: shippable but flagged.
    Warning,
}

impl PreflightSeverity {
    /// The severity text the report carries.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One reported finding: the rule, its severity, the concrete evidence
/// and the remediation step (the A1 contract).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightFinding {
    /// The rule ID (the data file's ID).
    pub rule_id: String,
    /// The severity the rule carries.
    pub severity: PreflightSeverity,
    /// The concrete evidence (what the rule's evidence field names).
    pub evidence: String,
    /// The remediation step (the rule's remediation).
    pub remediation: String,
}

/// The preflight report: the findings (sorted by rule ID then
/// evidence), the rules evaluated and the date-skipped rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightReport {
    /// The findings, sorted by rule ID then evidence.
    pub findings: Vec<PreflightFinding>,
    /// How many rules evaluated.
    pub rules_evaluated: usize,
    /// The date-dependent rules the `--as-of` skipped (A4).
    pub rules_skipped: Vec<String>,
    /// The `--as-of` instant the evaluation ran at.
    pub as_of: String,
}

impl PreflightReport {
    /// Renders the report as the golden-stable JSON (sorted findings,
    /// no wall clock — the `as_of` instant rides the input).
    ///
    /// # Panics
    ///
    /// The `serde_json` serialization of the in-memory report is
    /// infallible for the value shape built here (strings, numbers and
    /// arrays only); the `expect` documents that invariant.
    #[must_use]
    pub fn render_json(&self) -> String {
        let value = serde_json::json!({
            "as_of": self.as_of,
            "rules_evaluated": self.rules_evaluated,
            "rules_skipped": self.rules_skipped,
            "findings": self
                .findings
                .iter()
                .map(|finding| serde_json::json!({
                    "rule_id": finding.rule_id,
                    "severity": finding.severity.name(),
                    "evidence": finding.evidence,
                    "remediation": finding.remediation,
                }))
                .collect::<Vec<_>>(),
        });
        serde_json::to_string_pretty(&value).expect("the report serializes")
    }
}

/// The preflight input: the bundle path (`.app`, `.xcarchive` or
/// `.ipa`) and the `--as-of` instant (`YYYY-MM-DD`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightInput {
    /// The bundle path.
    pub path: PathBuf,
    /// The `--as-of` instant the date-dependent rules evaluate at.
    pub as_of: String,
}

/// The bundle tree the rules walk: a real directory, or the entries of
/// the stored IPA container read into memory.
enum Tree {
    Dir(PathBuf),
    Archive(Vec<(String, Vec<u8>)>),
}

impl Tree {
    /// Every file entry, tree-relative, sorted (directories excluded;
    /// the framework roots derive from the file paths).
    fn files(&self) -> DistResult<Vec<String>> {
        match self {
            Self::Dir(root) => {
                let tokens = hbr_fs::walk_sorted(root).map_err(|error| {
                    DistError::PreflightInputInvalid {
                        detail: format!("the bundle {} is unreadable: {error}", root.display()),
                    }
                })?;
                let mut files = Vec::new();
                for token in &tokens {
                    let from = root.join(token.as_path());
                    let metadata = std::fs::symlink_metadata(&from).map_err(|error| {
                        DistError::PreflightInputInvalid {
                            detail: format!(
                                "the bundle entry {} is unreadable: {error}",
                                from.display()
                            ),
                        }
                    })?;
                    if !metadata.is_dir() {
                        files.push(token.as_path().to_string_lossy().replace('\\', "/"));
                    }
                }
                files.sort();
                Ok(files)
            }
            Self::Archive(entries) => Ok(entries
                .iter()
                .map(|(name, _)| name.clone())
                .filter(|name| !name.ends_with('/'))
                .collect()),
        }
    }

    /// Reads one tree-relative file.
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        match self {
            Self::Dir(root) => std::fs::read(root.join(rel)).ok(),
            Self::Archive(entries) => entries
                .iter()
                .find(|(name, _)| name == rel)
                .map(|(_, bytes)| bytes.clone()),
        }
    }

    /// Whether the tree-relative path exists (as a file or through a
    /// descendant, so archive directories without their own entry still
    /// resolve).
    fn exists(&self, rel: &str) -> bool {
        match self {
            Self::Dir(root) => root.join(rel).symlink_metadata().is_ok(),
            Self::Archive(entries) => entries.iter().any(|(name, _)| {
                name == rel
                    || name.starts_with(&format!("{rel}/"))
                    || (name.ends_with('/') && rel.starts_with(name.as_str()))
            }),
        }
    }
}

/// Resolves the input path into the app bundle tree: `.app` is the
/// directory, `.xcarchive` carries the app under
/// `Products/Applications/`, `.ipa` is the stored container read into
/// memory. Anything else refuses with the typed diagnostic.
fn resolve_tree(path: &Path) -> DistResult<Tree> {
    let extension = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "app" => {
            if !path.is_dir() {
                return Err(DistError::PreflightInputInvalid {
                    detail: format!("the .app {} is not a directory", path.display()),
                });
            }
            Ok(Tree::Dir(path.to_path_buf()))
        }
        "xcarchive" => {
            let products = path.join("Products/Applications");
            let mut apps: Vec<PathBuf> = Vec::new();
            let entries =
                std::fs::read_dir(&products).map_err(|error| DistError::PreflightInputInvalid {
                    detail: format!(
                        "the archive {} carries no Products/Applications: {error}",
                        path.display()
                    ),
                })?;
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    apps.push(entry.path());
                }
            }
            apps.sort();
            let Some(app) = apps.into_iter().next() else {
                return Err(DistError::PreflightInputInvalid {
                    detail: format!(
                        "the archive {} carries no app under Products/Applications",
                        path.display()
                    ),
                });
            };
            Ok(Tree::Dir(app))
        }
        "ipa" => {
            let entries = crate::ipa::read_ipa(path)?;
            // The container is rooted at `Payload/<app>/`: the tree the
            // rules walk is the app root, so the prefix strips off.
            let mut prefix: Option<String> = None;
            for (name, _) in &entries {
                let Some((payload, rest)) = name.split_once('/') else {
                    continue;
                };
                let Some(app) = rest.split('/').next() else {
                    continue;
                };
                if payload == "Payload" && !app.is_empty() {
                    prefix = Some(format!("Payload/{app}/"));
                    break;
                }
            }
            let Some(prefix) = prefix else {
                return Err(DistError::IpaContainerUnreadable {
                    detail: "the ipa carries no Payload/<app>/ root".to_owned(),
                });
            };
            let stripped: Vec<(String, Vec<u8>)> = entries
                .into_iter()
                .filter_map(|(name, bytes)| {
                    name.strip_prefix(&prefix)
                        .map(|rel| (rel.to_owned(), bytes))
                })
                .collect();
            Ok(Tree::Archive(stripped))
        }
        other => Err(DistError::PreflightInputInvalid {
            detail: format!("the input {other:?} is not an .app, .xcarchive or .ipa bundle"),
        }),
    }
}

/// The `Info.plist` tree-relative path (the macOS `Contents/` layout
/// first, then the iOS root layout).
const INFO_PLIST_PATHS: &[&str] = &["Contents/Info.plist", "Info.plist"];
/// The embedded-profile paths (macOS `Contents/`, iOS root).
const PROFILE_PATHS: &[&str] = &[
    "Contents/embedded.mobileprovision",
    "embedded.mobileprovision",
];
/// The privacy-manifest paths (the documented locations).
const PRIVACY_MANIFEST_PATHS: &[&str] = &[
    "Contents/Resources/PrivacyInfo.xcprivacy",
    "Resources/PrivacyInfo.xcprivacy",
    "PrivacyInfo.xcprivacy",
];

/// Runs the preflight: parses the rules data file, resolves the input
/// bundle, evaluates every rule effective at `--as-of`, and sorts the
/// findings by rule ID then evidence.
///
/// # Errors
///
/// [`DistError::PreflightInputInvalid`] when the input is not a
/// supported bundle, the bundle is unreadable, or the rules data file
/// does not parse; [`DistError::IpaContainerUnreadable`] when the IPA
/// container does not read.
pub fn preflight(input: &PreflightInput) -> DistResult<PreflightReport> {
    let rules = parse_rules()?;
    let tree = resolve_tree(&input.path)?;
    let files = tree.files()?;
    let mut findings: Vec<PreflightFinding> = Vec::new();
    let mut evaluated = 0usize;
    let mut skipped: Vec<String> = Vec::new();

    for rule in &rules.rule {
        // The A4 evaluation: a rule not yet effective at --as-of is
        // skipped (recorded, never silently dropped).
        if rule
            .effective_from
            .as_ref()
            .is_some_and(|effective_from| effective_from.as_str() > input.as_of.as_str())
        {
            skipped.push(rule.id.clone());
            continue;
        }
        evaluated += 1;
        let severity = match rule.severity.as_str() {
            "error" => PreflightSeverity::Error,
            _ => PreflightSeverity::Warning,
        };
        let mut push = |evidence: String| {
            findings.push(PreflightFinding {
                rule_id: rule.id.clone(),
                severity,
                evidence,
                remediation: rule.remediation.clone(),
            });
        };
        match rule.kind.as_str() {
            "required-info-plist-keys" => {
                if let Some(plist) = read_info_plist(&tree)? {
                    evaluate_required_keys(&plist, &mut push);
                }
            }
            "minimum-os-version" => {
                if let Some(plist) = read_info_plist(&tree)? {
                    evaluate_minimum_os(&plist, rule.parameter.as_deref(), &mut push);
                }
            }
            "icon-presence-and-alpha" => {
                if let Some(plist) = read_info_plist(&tree)? {
                    evaluate_icons(&tree, &plist, &mut push);
                }
            }
            "usage-description" => {
                if let Some(plist) = read_info_plist(&tree)? {
                    evaluate_usage_descriptions(&tree, &files, &plist, &mut push);
                }
            }
            "required-reason-api" => {
                evaluate_required_reason(&tree, &files, &mut push);
            }
            "simulator-slice" => {
                evaluate_simulator_slices(&tree, &files, &mut push);
            }
            "get-task-allow" => {
                if let Some(profile) = read_profile(&tree)? {
                    evaluate_get_task_allow(&profile, &mut push);
                }
            }
            "aps-environment" => {
                let plist = read_info_plist(&tree)?;
                let profile = read_profile(&tree)?;
                evaluate_aps_environment(plist.as_ref(), profile.as_ref(), &mut push);
            }
            other => {
                return Err(DistError::PreflightInputInvalid {
                    detail: format!(
                        "the rules data file names the unknown evaluator kind {other:?}"
                    ),
                });
            }
        }
    }

    findings.sort_by(|a, b| (&a.rule_id, &a.evidence).cmp(&(&b.rule_id, &b.evidence)));
    skipped.sort();
    Ok(PreflightReport {
        findings,
        rules_evaluated: evaluated,
        rules_skipped: skipped,
        as_of: input.as_of.clone(),
    })
}

/// Reads the app's Info.plist (the first documented location that
/// exists), parsed through the repo's own plist reader.
fn read_info_plist(tree: &Tree) -> DistResult<Option<hbr_resources::PlistValue>> {
    for candidate in INFO_PLIST_PATHS {
        if tree.exists(candidate) {
            let Some(bytes) = tree.read(candidate) else {
                return Ok(None);
            };
            let text =
                std::str::from_utf8(&bytes).map_err(|error| DistError::PreflightInputInvalid {
                    detail: format!("the Info.plist is not UTF-8: {error}"),
                })?;
            return hbr_resources::parse_xml_plist(text, Path::new(*candidate))
                .map(Some)
                .map_err(|error| DistError::PreflightInputInvalid {
                    detail: format!("the Info.plist does not parse: {error}"),
                });
        }
    }
    Ok(None)
}

/// Reads the embedded provisioning profile through the real
/// `hbr-sign` parser (the get-task-allow and aps-environment rules'
/// input).
fn read_profile(tree: &Tree) -> DistResult<Option<hbr_sign::ProfileDocument>> {
    for candidate in PROFILE_PATHS {
        if let Some(bytes) = tree.read(candidate) {
            return hbr_sign::parse_profile_document(&bytes)
                .map(Some)
                .map_err(|error| DistError::PreflightInputInvalid {
                    detail: format!("the embedded profile does not parse: {error}"),
                });
        }
    }
    Ok(None)
}

/// The `<string>` entry of a plist dictionary.
fn plist_string_of(value: &hbr_resources::PlistValue) -> Option<&str> {
    match value {
        hbr_resources::PlistValue::String(text) => Some(text.as_str()),
        _ => None,
    }
}

/// The `<array>` of `<string>` entries of a plist dictionary.
fn plist_strings_of(value: &hbr_resources::PlistValue) -> Vec<String> {
    match value {
        hbr_resources::PlistValue::Array(items) => items
            .iter()
            .filter_map(plist_string_of)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// The `<string>` value of one key of a plist dictionary.
fn dict_string<'a>(plist: &'a hbr_resources::PlistValue, key: &str) -> Option<&'a str> {
    let hbr_resources::PlistValue::Dictionary(dict) = plist else {
        return None;
    };
    dict.get(key).and_then(plist_string_of)
}

/// The `<array>` of strings of one key of a plist dictionary.
fn dict_strings(plist: &hbr_resources::PlistValue, key: &str) -> Vec<String> {
    let hbr_resources::PlistValue::Dictionary(dict) = plist else {
        return Vec::new();
    };
    dict.get(key).map_or_else(Vec::new, plist_strings_of)
}

/// The evaluator closure shape every rule body uses.
type Push<'a> = &'a mut dyn FnMut(String);

/// The required-keys rule: every missing required key lands in one
/// finding naming them.
fn evaluate_required_keys(plist: &hbr_resources::PlistValue, push: Push<'_>) {
    const REQUIRED: &[&str] = &[
        "CFBundleIdentifier",
        "CFBundleExecutable",
        "CFBundleShortVersionString",
        "CFBundleVersion",
        "CFBundleName",
        "CFBundlePackageType",
    ];
    let missing: Vec<&str> = REQUIRED
        .iter()
        .filter(|key| dict_string(plist, key).is_none())
        .copied()
        .collect();
    if !missing.is_empty() {
        push(format!(
            "Info.plist is missing {}",
            missing
                .iter()
                .map(|key| format!("{key:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

/// The minimum-OS rule: the declared `MinimumOSVersion` must meet the
/// data file's floor (the `parameter`).
fn evaluate_minimum_os(plist: &hbr_resources::PlistValue, parameter: Option<&str>, push: Push<'_>) {
    let Some(declared) = dict_string(plist, "MinimumOSVersion") else {
        return;
    };
    let floor = parameter.unwrap_or("12.0");
    if version_less_than(declared, floor) {
        push(format!(
            "the declared MinimumOSVersion {declared:?} is below the store floor {floor:?}"
        ));
    }
}

/// The numeric dotted-version comparison (`11.0` < `12.0`, `12.1` >=
/// `12.0.0`).
fn version_less_than(declared: &str, floor: &str) -> bool {
    let parse = |text: &str| -> Vec<u64> {
        text.split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let mut left = parse(declared);
    let mut right = parse(floor);
    let width = left.len().max(right.len());
    left.resize(width, 0);
    right.resize(width, 0);
    left < right
}

/// The icon rule: every declared icon exists in the tree and every
/// found PNG is alpha-free (the iOS App Store rejects alpha icons).
fn evaluate_icons(tree: &Tree, plist: &hbr_resources::PlistValue, push: Push<'_>) {
    let mut declared: Vec<String> = dict_strings(plist, "CFBundleIconFiles");
    if let Some(single) = dict_string(plist, "CFBundleIconFile") {
        declared.push(single.to_owned());
    }
    let hbr_resources::PlistValue::Dictionary(dict) = plist else {
        return;
    };
    if let Some(hbr_resources::PlistValue::Dictionary(icons)) = dict.get("CFBundleIcons")
        && let Some(files) = icons.get("CFBundleIconFiles")
    {
        declared.extend(plist_strings_of(files));
    }
    for name in declared {
        let found = icon_path(tree, &name);
        let Some(path) = found else {
            push(format!(
                "the icon {name:?} the Info.plist declares is missing from the bundle"
            ));
            continue;
        };
        if let Some(alpha) = png_alpha_channel(tree, &path) {
            push(format!(
                "the icon {path:?} carries an {} channel",
                if alpha { "alpha" } else { "grayscale+alpha" }
            ));
        }
    }
}

/// Resolves an icon name in the tree (the bare name, or with the
/// `.png` suffix, under the bundle root or `Resources/`).
fn icon_path(tree: &Tree, name: &str) -> Option<String> {
    let base = name.trim_end_matches(".png");
    let roots = ["", "Resources/", "Contents/Resources/"];
    for root in roots {
        for candidate in [format!("{root}{base}.png"), format!("{root}{base}")] {
            if tree.exists(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Whether a PNG carries an alpha channel: the IHDR color type (the
/// byte at 25) is 4 (grayscale+alpha) or 6 (RGBA).
fn png_alpha_channel(tree: &Tree, path: &str) -> Option<bool> {
    let bytes = tree.read(path)?;
    if bytes.len() < 26 || &bytes[1..4] != b"PNG" {
        return None;
    }
    match bytes[25] {
        4 | 6 => Some(true),
        _ => Some(false),
    }
}

/// The usage-description rule: the marker in a linked binary implies
/// the Info.plist usage key; a missing key reports naming both.
fn evaluate_usage_descriptions(
    tree: &Tree,
    files: &[String],
    plist: &hbr_resources::PlistValue,
    push: Push<'_>,
) {
    let binaries = macho_files(tree, files);
    for (marker, key) in USAGE_DESCRIPTION_MARKERS {
        let present = binaries.iter().any(|bytes| contains_utf8(bytes, marker));
        if present && dict_string(plist, key).is_none() {
            push(format!(
                "the linked code uses {marker:?} but the Info.plist declares no {key:?}"
            ));
        }
    }
}

/// The required-reason rule: a category's symbol in a linked binary
/// without the matching privacy-manifest declaration reports (A3),
/// naming the category and the matched symbol.
fn evaluate_required_reason(tree: &Tree, files: &[String], push: Push<'_>) {
    let binaries = macho_files(tree, files);
    let declared = declared_privacy_categories(tree);
    for (category, markers) in REQUIRED_REASON_CATEGORIES {
        let matched = binaries
            .iter()
            .find_map(|bytes| markers.iter().find(|marker| contains_utf8(bytes, marker)));
        if let Some(marker) = matched {
            let entry = declared.iter().find(|(declared_category, reasons)| {
                declared_category == category && !reasons.is_empty()
            });
            if entry.is_none() {
                push(format!(
                    "the binary uses {category} (matched {marker:?}) and the privacy \
                     manifest does not declare it with a reason"
                ));
            }
        }
    }
}

/// The declared categories of the privacy manifest: (category, the
/// declared reasons), from the first documented manifest location.
fn declared_privacy_categories(tree: &Tree) -> Vec<(String, Vec<String>)> {
    for candidate in PRIVACY_MANIFEST_PATHS {
        if let Some(bytes) = tree.read(candidate) {
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let Ok(plist) = hbr_resources::parse_xml_plist(text, Path::new(*candidate)) else {
                continue;
            };
            let hbr_resources::PlistValue::Dictionary(dict) = &plist else {
                continue;
            };
            let Some(hbr_resources::PlistValue::Array(entries)) =
                dict.get("NSPrivacyAccessedAPITypes")
            else {
                continue;
            };
            return entries
                .iter()
                .filter_map(|entry| match entry {
                    hbr_resources::PlistValue::Dictionary(item) => {
                        let category = item
                            .get("NSPrivacyAccessedAPIType")
                            .and_then(plist_string_of)?;
                        let reasons = item
                            .get("NSPrivacyAccessedAPITypeReasons")
                            .map(plist_strings_of)
                            .unwrap_or_default();
                        Some((category.to_owned(), reasons))
                    }
                    _ => None,
                })
                .collect();
        }
    }
    Vec::new()
}

/// The simulator-slice rule: every Mach-O image under a framework
/// directory is sliced; a simulator slice reports naming the framework,
/// the slice and the platform (A2).
fn evaluate_simulator_slices(tree: &Tree, files: &[String], push: Push<'_>) {
    for framework in framework_roots(files) {
        let prefix = format!("{framework}/");
        for file in files.iter().filter(|file| file.starts_with(&prefix)) {
            let Some(bytes) = tree.read(file) else {
                continue;
            };
            let hit: Vec<String> = slices(&bytes)
                .iter()
                .filter(|slice| slice.is_simulator)
                .map(|slice| format!("{} {}", slice.arch, slice.platform_name))
                .collect();
            for named in hit {
                push(format!(
                    "the framework {framework:?} carries the {named} slice ({file})"
                ));
            }
        }
    }
}

/// The framework roots of the file list: the full prefix through every
/// `*.framework` path segment, sorted and deduplicated.
fn framework_roots(files: &[String]) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    for file in files {
        let mut at = 0usize;
        while let Some(index) = file[at..].find('/') {
            let segment_end = at + index;
            let segment = &file[..segment_end];
            if segment.ends_with(".framework") || segment.ends_with(".bundle") {
                roots.push(segment.to_owned());
            }
            at = segment_end + 1;
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// The get-task-allow rule: the embedded profile's grant reports (the
/// posture the store export must not carry).
fn evaluate_get_task_allow(profile: &hbr_sign::ProfileDocument, push: Push<'_>) {
    let granted = matches!(
        profile.entitlements.get("get-task-allow"),
        Some(hbr_resources::PlistValue::Bool(true))
    );
    if granted {
        push(format!(
            "the embedded profile {:?} grants get-task-allow (a debuggable build)",
            profile.name
        ));
    }
}

/// The aps-environment rule: a push background mode without the
/// profile's grant reports.
fn evaluate_aps_environment(
    plist: Option<&hbr_resources::PlistValue>,
    profile: Option<&hbr_sign::ProfileDocument>,
    push: Push<'_>,
) {
    let Some(plist) = plist else {
        return;
    };
    let modes = dict_strings(plist, "UIBackgroundModes");
    if !modes.iter().any(|mode| mode == "remote-notification") {
        return;
    }
    let granted =
        profile.is_some_and(|profile| profile.entitlements.contains_key("aps-environment"));
    if !granted {
        push(format!(
            "the Info.plist declares the remote-notification background mode and the \
             embedded profile {} grants no aps-environment",
            profile.map_or_else(
                || "(absent)".to_owned(),
                |profile| format!("{:?}", profile.name),
            ),
        ));
    }
}

/// The Mach-O binary files of the tree (the files whose lead bytes are
/// a Mach-O magic): the bytes the marker scans ride.
fn macho_files(tree: &Tree, files: &[String]) -> Vec<Vec<u8>> {
    files
        .iter()
        .filter_map(|file| {
            let bytes = tree.read(file)?;
            let chunk: [u8; 4] = *bytes.first_chunk::<4>()?;
            let magic = u32::from_le_bytes(chunk);
            matches!(magic, 0xfeed_facf | 0xfeed_face | 0xbeba_feca).then_some(bytes)
        })
        .collect()
}

/// Whether the bytes contain the UTF-8 needle (the marker scan).
fn contains_utf8(bytes: &[u8], needle: &str) -> bool {
    let chunk = needle.as_bytes();
    bytes.windows(chunk.len()).any(|window| window == chunk)
}

#[cfg(test)]
mod tests {
    use super::{
        PreflightInput, PreflightRule, contains_utf8, evaluate_required_keys, preflight,
        version_less_than,
    };
    use crate::error::DistError;
    use std::path::{Path, PathBuf};

    /// The rules data file parses and every rule carries the A1
    /// contract fields.
    #[test]
    fn the_rules_data_file_parses_with_every_contract_field() {
        let rules = super::parse_rules().expect("the rules parse");
        assert!(rules.rule.len() >= 6, "the documented rule set parses");
        for rule in &rules.rule {
            assert_ne!(rule.id, "", "the rule names itself");
            assert!(
                rule.severity == "error" || rule.severity == "warning",
                "the severity is one of the two"
            );
            assert_ne!(rule.evidence, "", "the rule names its evidence");
            assert_ne!(rule.remediation, "", "the rule carries the fix");
        }
        let dated: Vec<&PreflightRule> = rules
            .rule
            .iter()
            .filter(|rule| rule.effective_from.is_some())
            .collect();
        assert!(
            dated.len() >= 2,
            "the date-dependent rules carry effective-from dates"
        );
    }

    #[test]
    fn the_version_comparison_is_numeric() {
        assert!(version_less_than("11.0", "12.0"));
        assert!(version_less_than("9", "12.0"));
        assert!(!version_less_than("12.0", "12.0"));
        assert!(!version_less_than("12.1", "12.0.0"));
        assert!(version_less_than("12.1", "13"));
    }

    #[test]
    fn the_marker_scan_finds_utf8_needles() {
        assert!(contains_utf8(
            b"calls NSUserDefaults here",
            "NSUserDefaults"
        ));
        assert!(!contains_utf8(b"clean bytes", "NSUserDefaults"));
    }

    #[test]
    fn the_required_keys_rule_names_every_missing_key() {
        let plist = hbr_resources::parse_xml_plist(
            "<plist><dict><key>CFBundleName</key><string>x</string></dict></plist>",
            Path::new("Info.plist"),
        )
        .expect("the plist parses");
        let mut evidence: Vec<String> = Vec::new();
        let mut push = |text: String| evidence.push(text);
        evaluate_required_keys(&plist, &mut push);
        assert_eq!(evidence.len(), 1, "one finding lists every missing key");
        assert!(evidence[0].contains("CFBundleIdentifier"));
    }

    #[test]
    fn a_non_bundle_input_refuses_with_the_typed_diagnostic() {
        let error = preflight(&PreflightInput {
            path: PathBuf::from("definitely-not-here.txt"),
            as_of: "2026-01-01".to_owned(),
        })
        .expect_err("a missing non-bundle refuses");
        assert!(matches!(error, DistError::PreflightInputInvalid { .. }));
    }
}
