//! The actool delegation (HM-73): hermetic, cached asset-catalog
//! compilation through the [`ToolDriver`] seam with Contents.json
//! pre-validation.
//!
//! The delegation never spawns a process itself: it drives the
//! `actool` invocation through the caller-supplied [`ToolDriver`] (the
//! single §5.4 seam; on Linux the tests and the example supply a scripted
//! fake, on macOS CI the real tool). The argv shape is the documented
//! [`actool_argv`] form — golden-pinned — and the tool's XML1 stdout is
//! parsed into typed diagnostics: warnings and notices ride the output,
//! `error` severities (and unknown severities, fail closed) refuse the
//! compile with `HBR-1319`.
//!
//! The cached consult is keyed by the catalog tree digest (every file
//! under the `.xcassets` directory), the caller-supplied actool
//! fingerprint and the argv-affecting options (A2), over the HM-10
//! action cache. On a host without actool the action fails with the
//! typed `HBR-1318` diagnostic naming the macOS / remote-execution
//! requirement — never a silent skip (A3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use hbr_cas::{ActionCache, ActionKey, CasStore, Digest, Domain, KeyBuilder};
use hbr_fs::PathToken;
use hbr_model::Platform;
use hbr_toolchain::{EnvPolicy, ToolDriver, ToolRequest};

use crate::action::{tree_manifest, walk_all};
use crate::error::ResourceError;
use crate::error::ResourceResult;
use crate::plist::parse_xml_plist;
use crate::value::PlistValue;

/// The delegated tool this row wires (`actool`); a tool-engine rule
/// naming any other tool refuses typed (`HBR-1315`).
pub const ACTOOL_TOOL: &str = "actool";

/// The partial Info.plist file name the documented argv requests from
/// actool (`--output-partial-info-plist`), relative to the output root.
pub const ACTOOL_PARTIAL_INFO_PLIST: &str = "AssetCatalog_generated_info.plist";

/// The XML1 stdout key actool reports its diagnostics under (the
/// document-notification array; the macOS T3 oracle validates the shape
/// against the real tool).
const DOCUMENT_NOTIFICATION: &str = "com.actool.document.notification";

/// The actool `--platform` SDK name for a [`Platform`]: the plain
/// platforms map onto their SDK spellings; Catalyst rides the iOS SDK
/// (`iphoneos`). The mapping is part of the documented argv shape the
/// golden pins; the macOS T3 oracle recording is its validation against
/// the real tool (unverified on the Linux session host).
#[must_use]
pub const fn actool_platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::MacOs => "macosx",
        Platform::Ios | Platform::Catalyst => "iphoneos",
        Platform::TvOs => "appletvos",
        Platform::WatchOs => "watchos",
        Platform::VisionOs => "xros",
    }
}

/// The cache handles one consult rides: the HM-10 action cache and its
/// content store, opened together under the same cache root (one struct
/// keeps the consult signatures within the workspace's arity norms).
#[derive(Clone, Copy, Debug)]
pub struct ResourceCache<'a> {
    /// The action cache (the HM-10 consult seam).
    pub cache: &'a ActionCache,
    /// The content store the output blobs land in.
    pub store: &'a CasStore,
}

/// The asset-catalog compile options: everything that shapes the actool
/// invocation or its cache identity. There is deliberately no field for a
/// path root, wall-clock or identity — the fingerprint is the caller's
/// probed actool identity, not a host fact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetsCompileOptions {
    /// The platform the catalog compiles for (the `--platform` value).
    pub platform: Platform,
    /// The minimum deployment target (`--minimum-deployment-target`,
    /// e.g. `13.0`).
    pub minimum_deployment_target: String,
    /// The app-icon set name (`--app-icon`), when the catalog carries one.
    pub app_icon: Option<String>,
    /// The accent-color set name (`--accent-color`), when the catalog
    /// carries one.
    pub accent_color: Option<String>,
    /// The actool fingerprint (the probed tool identity; A2's second key
    /// half). Never a path, never a wall-clock.
    pub actool_fingerprint: String,
    /// The SDK root the §6 env whitelist carries (`SDKROOT`), when probed.
    pub sdk_root: Option<String>,
    /// The developer dir the §6 env whitelist carries
    /// (`DEVELOPER_DIR`), when probed.
    pub developer_dir: Option<String>,
    /// The whole-run wall-clock budget for the tool.
    pub timeout: Duration,
}

impl AssetsCompileOptions {
    /// Builds and validates the options (`HBR-1320` guards): the
    /// deployment target is dotted-numeric and the fingerprint non-empty.
    ///
    /// # Errors
    ///
    /// [`ResourceError::AssetToolRunFailed`] when the deployment target
    /// or the fingerprint is malformed.
    pub fn new(
        platform: Platform,
        minimum_deployment_target: impl Into<String>,
        actool_fingerprint: impl Into<String>,
    ) -> ResourceResult<Self> {
        let options = Self {
            platform,
            minimum_deployment_target: minimum_deployment_target.into(),
            app_icon: None,
            accent_color: None,
            actool_fingerprint: actool_fingerprint.into(),
            sdk_root: None,
            developer_dir: None,
            timeout: Duration::from_secs(600),
        };
        options.validate()?;
        Ok(options)
    }

    /// Sets the app-icon set name.
    #[must_use]
    pub fn with_app_icon(mut self, name: impl Into<String>) -> Self {
        self.app_icon = Some(name.into());
        self
    }

    /// Sets the accent-color set name.
    #[must_use]
    pub fn with_accent_color(mut self, name: impl Into<String>) -> Self {
        self.accent_color = Some(name.into());
        self
    }

    /// Sets the probed SDK root (rides the §6 env whitelist).
    #[must_use]
    pub fn with_sdk_root(mut self, root: impl Into<String>) -> Self {
        self.sdk_root = Some(root.into());
        self
    }

    /// Sets the probed developer dir (rides the §6 env whitelist).
    #[must_use]
    pub fn with_developer_dir(mut self, dir: impl Into<String>) -> Self {
        self.developer_dir = Some(dir.into());
        self
    }

    /// Sets the whole-run wall-clock budget.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Validates every field (`HBR-1320` guards): a dotted-numeric
    /// deployment target, a non-empty fingerprint and non-empty optional
    /// set names. Called at construction and re-checked before every
    /// consult, so builder-set fields fail closed too.
    ///
    /// # Errors
    ///
    /// [`ResourceError::AssetToolRunFailed`] naming the offending field.
    pub fn validate(&self) -> ResourceResult<()> {
        let target_ok = !self.minimum_deployment_target.is_empty()
            && self
                .minimum_deployment_target
                .split('.')
                .all(|segment| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()));
        if !target_ok {
            return Err(ResourceError::AssetToolRunFailed {
                detail: format!(
                    "the minimum deployment target is not dotted-numeric: {}",
                    self.minimum_deployment_target
                ),
            });
        }
        if self.actool_fingerprint.is_empty() {
            return Err(ResourceError::AssetToolRunFailed {
                detail: "the actool fingerprint is empty; probe the toolchain and feed \
                         the fingerprint the consult keys on"
                    .to_owned(),
            });
        }
        for (label, value) in [
            ("app icon", &self.app_icon),
            ("accent color", &self.accent_color),
        ] {
            if let Some(name) = value
                && name.is_empty()
            {
                return Err(ResourceError::AssetToolRunFailed {
                    detail: format!("the {label} set name is empty"),
                });
            }
        }
        Ok(())
    }
}

/// One non-fatal actool diagnostic parsed from the XML1 stdout (A1: the
/// tool's diagnostics become HBR-side data; fatal entries refuse).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetToolDiagnostic {
    /// The severity (`warning` or `notice`; `error` refuses instead).
    pub severity: AssetDiagnosticSeverity,
    /// The tool's message text.
    pub message: String,
    /// The file the entry names, when the tool carried one.
    pub file: Option<String>,
    /// The 1-based line, when the tool carried one.
    pub line: Option<usize>,
    /// The 1-based column, when the tool carried one.
    pub column: Option<usize>,
}

/// The non-fatal diagnostic severities the XML stdout carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetDiagnosticSeverity {
    /// A tool warning.
    Warning,
    /// A tool notice.
    Notice,
}

impl AssetDiagnosticSeverity {
    /// The severity's canonical text (the actool spelling).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Notice => "notice",
        }
    }
}

/// One parsed stdout diagnostic, split by fatality: tool severities ride
/// the output, everything else (an `error` severity or an unknown one)
/// refuses the compile.
enum ParsedDiagnostic {
    /// A non-fatal entry (warning/notice).
    Tool(AssetToolDiagnostic),
    /// A fatal entry, rendered for the `HBR-1319` detail.
    Fatal(String),
}

/// The documented actool argv shape (A1, golden-pinned by
/// `tests/goldens/hm73_actool_argv_v1.txt`): `xml1` output, the platform
/// and minimum deployment target, the optional app-icon and accent-color
/// sets, the partial Info.plist destination, the `--compile` output root
/// and the catalog path — in that fixed order. `catalog` and `out_dir`
/// are display paths (the golden pins the relative-token form; the
/// runner passes the real paths).
#[must_use]
pub fn actool_argv(options: &AssetsCompileOptions, catalog: &str, out_dir: &str) -> Vec<String> {
    let partial = Path::new(out_dir)
        .join(ACTOOL_PARTIAL_INFO_PLIST)
        .display()
        .to_string();
    let mut argv = vec![
        ACTOOL_TOOL.to_owned(),
        "--output-format".to_owned(),
        "xml1".to_owned(),
        "--platform".to_owned(),
        actool_platform_name(options.platform).to_owned(),
        "--minimum-deployment-target".to_owned(),
        options.minimum_deployment_target.clone(),
    ];
    if let Some(icon) = &options.app_icon {
        argv.push("--app-icon".to_owned());
        argv.push(icon.clone());
    }
    if let Some(color) = &options.accent_color {
        argv.push("--accent-color".to_owned());
        argv.push(color.clone());
    }
    argv.push("--output-partial-info-plist".to_owned());
    argv.push(partial);
    argv.push("--compile".to_owned());
    argv.push(out_dir.to_owned());
    argv.push(catalog.to_owned());
    argv
}

/// One asset-catalog compile's outputs: the written files (sorted,
/// relative to the output root), the tree digest over them, the partial
/// Info.plist token when the tool wrote it, and the tool's non-fatal
/// diagnostics (empty on a cache-hit replay — the cache stores outputs,
/// not logs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetCatalogOutput {
    /// The output root.
    pub out_dir: PathBuf,
    /// The written files, relative to `out_dir`, sorted.
    pub files: Vec<String>,
    /// The digest over the output tree.
    pub tree_digest: Digest,
    /// The partial Info.plist token (relative to `out_dir`) when the tool
    /// wrote it at the documented name.
    pub partial_info_plist: Option<String>,
    /// The tool's non-fatal diagnostics (warnings and notices), in
    /// document order.
    pub diagnostics: Vec<AssetToolDiagnostic>,
}

/// One cached consult over the HM-10 action cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedAssetCatalog {
    /// The compile's outputs (compiled on a miss, replayed on a hit).
    pub output: AssetCatalogOutput,
    /// The state key the consult ran under.
    pub key: ActionKey,
    /// Whether the consult hit the cache.
    pub hit: bool,
}

/// Validates the catalog's Contents.json manifests before any tool
/// invocation (A4): every manifest is a JSON object, every
/// `images[].filename` reference exists inside the catalog directory and
/// no reference escapes it. One [`ResourceError::AssetContentsInvalid`]
/// lists every offending file (sorted, deterministic).
///
/// # Errors
///
/// [`ResourceError::InputMissing`] when the catalog is not a directory;
/// [`ResourceError::AssetContentsInvalid`] on any manifest or reference
/// refusal.
pub fn validate_catalog_contents(root: &Path, catalog_token: &str) -> ResourceResult<()> {
    let catalog_dir = root.join(catalog_token);
    if !catalog_dir.is_dir() {
        return Err(ResourceError::InputMissing {
            path: catalog_token.to_owned(),
            detail: "the asset catalog is not a directory under the root".to_owned(),
        });
    }
    let mut refusals: Vec<String> = Vec::new();
    let mut manifests = 0_usize;
    for relative in walk_all(&catalog_dir)? {
        if relative.rsplit('/').next() != Some("Contents.json") {
            continue;
        }
        manifests += 1;
        let manifest_dir = Path::new(&relative)
            .parent()
            .map_or_else(String::new, |parent| format!("{}/", parent.display()));
        let bytes = std::fs::read(catalog_dir.join(&relative)).map_err(|error| {
            ResourceError::InputMissing {
                path: format!("{catalog_token}/{relative}"),
                detail: error.to_string(),
            }
        })?;
        let text =
            String::from_utf8(bytes).map_err(|error| ResourceError::AssetContentsInvalid {
                path: catalog_token.to_owned(),
                detail: format!("{manifest_dir}Contents.json is not UTF-8: {error}"),
            })?;
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => {
                refusals.push(format!(
                    "{manifest_dir}Contents.json is not valid JSON: {error}"
                ));
                continue;
            }
        };
        let Some(images) = value.get("images").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for image in images {
            let Some(filename) = image.get("filename").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if filename.is_empty() {
                refusals.push(format!(
                    "{manifest_dir}Contents.json carries an empty image filename"
                ));
                continue;
            }
            if filename.starts_with('/') || filename.split('/').any(|part| part == "..") {
                refusals.push(format!(
                    "{manifest_dir}Contents.json references {filename} outside the \
                     catalog directory"
                ));
                continue;
            }
            // A filename is relative to the manifest's own directory
            // (the image set, icon set or data set folder), the shape
            // Xcode's catalogs use.
            let manifest_dir_path = Path::new(&relative)
                .parent()
                .map_or(catalog_dir.clone(), |parent| catalog_dir.join(parent));
            if !manifest_dir_path.join(filename).is_file() {
                refusals.push(format!(
                    "{manifest_dir}Contents.json references the missing file {filename}"
                ));
            }
        }
    }
    if manifests == 0 {
        refusals.push("the catalog contains no Contents.json manifest".to_owned());
    }
    refusals.sort();
    if !refusals.is_empty() {
        return Err(ResourceError::AssetContentsInvalid {
            path: catalog_token.to_owned(),
            detail: refusals.join("\n"),
        });
    }
    Ok(())
}

/// Parses the actool XML1 stdout into typed diagnostics (A1): the
/// `com.actool.document.notification` array entries become
/// [`AssetToolDiagnostic`]s for `warning`/`notice` severities and
/// [`ParsedDiagnostic::Fatal`] renders for `error` severities — and for
/// any unknown severity, fail closed. A stdout that is not the
/// documented plist document refuses with `HBR-1320`.
///
/// # Errors
///
/// [`ResourceError::AssetToolRunFailed`] when the stdout is not UTF-8,
/// not a plist document, or an entry is structurally malformed.
fn parse_tool_diagnostics(stdout: &[u8]) -> ResourceResult<Vec<ParsedDiagnostic>> {
    let text =
        String::from_utf8(stdout.to_vec()).map_err(|error| ResourceError::AssetToolRunFailed {
            detail: format!("actool stdout is not UTF-8: {error}"),
        })?;
    let value = parse_xml_plist(&text, Path::new("actool-stdout")).map_err(|error| {
        ResourceError::AssetToolRunFailed {
            detail: format!("actool stdout is not the documented xml1 plist document: {error}"),
        }
    })?;
    let PlistValue::Dictionary(top) = &value else {
        return Err(ResourceError::AssetToolRunFailed {
            detail: "actool stdout is not a plist dictionary".to_owned(),
        });
    };
    let Some(entries) = top.get(DOCUMENT_NOTIFICATION) else {
        return Ok(Vec::new());
    };
    let PlistValue::Array(entries) = entries else {
        return Err(ResourceError::AssetToolRunFailed {
            detail: "the actool document-notification entry is not an array".to_owned(),
        });
    };
    let mut parsed = Vec::with_capacity(entries.len());
    for entry in entries {
        let PlistValue::Dictionary(entry) = entry else {
            return Err(ResourceError::AssetToolRunFailed {
                detail: "an actool diagnostic entry is not a dictionary".to_owned(),
            });
        };
        let Some(kind) = entry.get("type").and_then(plist_string) else {
            return Err(ResourceError::AssetToolRunFailed {
                detail: "an actool diagnostic entry carries no type string".to_owned(),
            });
        };
        let Some(message) = entry.get("message").and_then(plist_string) else {
            return Err(ResourceError::AssetToolRunFailed {
                detail: "an actool diagnostic entry carries no message string".to_owned(),
            });
        };
        let file = entry.get("filename").and_then(plist_string);
        let line = position(entry.get("line"))?;
        let column = position(entry.get("column"))?;
        let render = |prefix: &str| {
            let mut rendered = format!("{prefix} {message}");
            if let Some(file) = &file {
                let _ = std::fmt::Write::write_fmt(
                    &mut rendered,
                    format_args!(" at {file}:{}:{}", line_str(line), column_str(column)),
                );
            }
            rendered
        };
        match kind.as_str() {
            "warning" => parsed.push(ParsedDiagnostic::Tool(AssetToolDiagnostic {
                severity: AssetDiagnosticSeverity::Warning,
                message,
                file,
                line,
                column,
            })),
            "notice" => parsed.push(ParsedDiagnostic::Tool(AssetToolDiagnostic {
                severity: AssetDiagnosticSeverity::Notice,
                message,
                file,
                line,
                column,
            })),
            "error" => parsed.push(ParsedDiagnostic::Fatal(render("[error]"))),
            other => parsed.push(ParsedDiagnostic::Fatal(render(&format!(
                "[unknown severity {other}]"
            )))),
        }
    }
    Ok(parsed)
}

/// The string value of a plist entry (`<string>` nodes; the tool's
/// integer-typed positions are read by [`plist_number`]).
pub(crate) fn plist_string(value: &PlistValue) -> Option<String> {
    match value {
        PlistValue::String(text) => Some(text.clone()),
        _ => None,
    }
}

/// The numeric value of a plist position node: an integer node directly,
/// a decimal-string node parsed; an absent entry is `None`; anything else
/// fails closed with the `HBR-1320` detail text.
///
/// # Errors
///
/// A position that is neither a non-negative integer nor a decimal
/// string, rendered for the refusal detail.
pub(crate) fn position(value: Option<&PlistValue>) -> ResourceResult<Option<usize>> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        PlistValue::Integer(number) => {
            usize::try_from(*number)
                .map(Some)
                .map_err(|_| ResourceError::AssetToolRunFailed {
                    detail: format!("the actool position {number} is negative"),
                })
        }
        PlistValue::String(text) => {
            text.parse::<usize>()
                .map(Some)
                .map_err(|_| ResourceError::AssetToolRunFailed {
                    detail: format!("the actool position is not numeric: {text}"),
                })
        }
        _ => Err(ResourceError::AssetToolRunFailed {
            detail: "the actool position is neither an integer nor a string".to_owned(),
        }),
    }
}

/// Renders an optional 1-based position (`-` when absent).
fn line_str(line: Option<usize>) -> String {
    line.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

/// Renders an optional 1-based column (`-` when absent).
fn column_str(column: Option<usize>) -> String {
    column.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

/// Compiles one asset catalog through the [`ToolDriver`] seam (A1): the
/// pre-validation runs first (A4), the request carries the documented
/// argv and the §6 scrubbed env, the XML diagnostics are mapped (fatal
/// entries refuse with `HBR-1319`) and the produced tree is digested.
///
/// # Errors
///
/// [`ResourceError::AssetContentsInvalid`] on a pre-validation refusal;
/// [`ResourceError::AssetToolUnavailable`] when the host has no actool
/// (`HBR-1006` from the seam, A3); [`ResourceError::AssetToolDiagnostics`]
/// on fatal XML entries; [`ResourceError::AssetToolRunFailed`] on a
/// non-zero exit, an undocumented stdout or an empty output tree;
/// [`ResourceError::OutputWriteFailed`] when the output walk fails.
pub fn compile_asset_catalog(
    driver: &dyn ToolDriver,
    root: &Path,
    catalog_token: &str,
    out_dir: &Path,
    options: &AssetsCompileOptions,
    raw_env: &BTreeMap<String, String>,
) -> ResourceResult<AssetCatalogOutput> {
    options.validate()?;
    validate_catalog_contents(root, catalog_token)?;
    let catalog_display = root.join(catalog_token).display().to_string();
    let out_display = out_dir.display().to_string();
    let argv = actool_argv(options, &catalog_display, &out_display);
    // §A.6: the child sees exactly the whitelist; TMPDIR is redirected
    // under the per-repo state root (.hobereau/).
    let tmp_dir = root.join(".hobereau").join("tmp");
    let mut policy = EnvPolicy::from_env(raw_env, &tmp_dir);
    if let Some(dir) = &options.developer_dir {
        policy = policy.with_developer_dir(dir.clone());
    }
    if let Some(sdk) = &options.sdk_root {
        policy = policy.with_sdk_root(sdk.clone());
    }
    let segments: Vec<&str> = argv.iter().map(String::as_str).collect();
    let request = ToolRequest::new(&segments, root, "assets-actool")
        .with_env(policy.scrub())
        .with_timeout(options.timeout);
    let response = driver.run(&request).map_err(|diagnostic| {
        if diagnostic.code().raw() == hbr_diag::codes::EXEC_SPAWN {
            ResourceError::AssetToolUnavailable {
                tool: ACTOOL_TOOL.to_owned(),
                detail: diagnostic.message().to_owned(),
            }
        } else {
            ResourceError::AssetToolRunFailed {
                detail: format!(
                    "the ToolDriver seam refused the invocation: {}",
                    diagnostic.message()
                ),
            }
        }
    })?;
    if response.exit != 0 {
        return Err(ResourceError::AssetToolRunFailed {
            detail: format!(
                "actool exited {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    let mut diagnostics = Vec::new();
    let mut fatal = Vec::new();
    for entry in parse_tool_diagnostics(&response.stdout)? {
        match entry {
            ParsedDiagnostic::Tool(diagnostic) => diagnostics.push(diagnostic),
            ParsedDiagnostic::Fatal(rendered) => fatal.push(rendered),
        }
    }
    if !fatal.is_empty() {
        return Err(ResourceError::AssetToolDiagnostics {
            detail: fatal.join("\n"),
        });
    }
    let output = finish_output(out_dir)?;
    Ok(AssetCatalogOutput {
        partial_info_plist: output.partial_info_plist,
        files: output.files,
        tree_digest: output.tree_digest,
        out_dir: out_dir.to_path_buf(),
        diagnostics,
    })
}

/// Walks and digests the produced output tree, refusing an empty one and
/// picking up the partial Info.plist token (fail-closed checks over the
/// tool's side effects).
///
/// # Errors
///
/// [`ResourceError::AssetToolRunFailed`] when the tool produced no
/// output; [`ResourceError::OutputWriteFailed`] on the tree walk;
/// [`ResourceError::KeyInvalid`] on the digest build.
fn finish_output(out_dir: &Path) -> ResourceResult<OutputShape> {
    let mut files = if out_dir.is_dir() {
        walk_all(out_dir)?
    } else {
        Vec::new()
    };
    files.sort();
    if files.is_empty() {
        return Err(ResourceError::AssetToolRunFailed {
            detail: format!("actool produced no output under {}", out_dir.display()),
        });
    }
    let partial = files
        .iter()
        .any(|file| file == ACTOOL_PARTIAL_INFO_PLIST)
        .then(|| ACTOOL_PARTIAL_INFO_PLIST.to_owned());
    let manifest = tree_manifest(out_dir, None)?;
    Ok(OutputShape {
        files,
        tree_digest: manifest.tree_digest(),
        partial_info_plist: partial,
    })
}

/// The output-tree shape the compile and the replay both produce.
struct OutputShape {
    files: Vec<String>,
    tree_digest: Digest,
    partial_info_plist: Option<String>,
}

/// The key inputs of one asset-catalog consult: every file under the
/// catalog directory as a sorted `(repo-relative token, content digest
/// hex)` pair. The argv-affecting options and the fingerprint ride the
/// key as settings ([`assets_state_key`]), so an option change recompiles.
///
/// # Errors
///
/// [`ResourceError::InputMissing`] when the catalog is not a directory or
/// a file is unreadable; [`ResourceError::OutputWriteFailed`] on the walk.
fn catalog_tree_inputs(
    root: &Path,
    catalog_token: &str,
) -> ResourceResult<BTreeMap<PathToken, String>> {
    let catalog_dir = root.join(catalog_token);
    if !catalog_dir.is_dir() {
        return Err(ResourceError::InputMissing {
            path: catalog_token.to_owned(),
            detail: "the asset catalog is not a directory under the root".to_owned(),
        });
    }
    let mut inputs = BTreeMap::new();
    for relative in walk_all(&catalog_dir)? {
        let bytes = std::fs::read(catalog_dir.join(&relative)).map_err(|error| {
            ResourceError::InputMissing {
                path: format!("{catalog_token}/{relative}"),
                detail: error.to_string(),
            }
        })?;
        let token = PathToken::new(format!("{catalog_token}/{relative}")).map_err(|error| {
            ResourceError::InputMissing {
                path: format!("{catalog_token}/{relative}"),
                detail: error.to_string(),
            }
        })?;
        inputs.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    Ok(inputs)
}

/// Builds the asset state key (`Domain::Resource`): the sorted typed
/// catalog-tree digests plus the key-affecting settings — the actool
/// fingerprint (A2's second half) and the argv-affecting options. No
/// root, wall-clock, env or identity enters the preimage, so identical
/// catalogs from two checkout roots produce equal keys (A2/R0).
///
/// # Errors
///
/// [`ResourceError::KeyInvalid`] when a digest hex does not parse into a
/// typed [`Digest`].
pub fn assets_state_key(
    options: &AssetsCompileOptions,
    inputs: &BTreeMap<PathToken, String>,
) -> ResourceResult<ActionKey> {
    let mut builder = KeyBuilder::new(Domain::Resource);
    for (token, hex) in inputs {
        let digest = Digest::from_str(hex).map_err(|error| ResourceError::KeyInvalid {
            detail: error.to_string(),
        })?;
        builder = builder.input(token.clone(), digest);
    }
    builder = builder.setting("engine:actool", options.actool_fingerprint.clone());
    builder = builder.setting(
        "platform",
        actool_platform_name(options.platform).to_owned(),
    );
    builder = builder.setting("min-target", options.minimum_deployment_target.clone());
    builder = builder.setting("app-icon", options.app_icon.clone().unwrap_or_default());
    builder = builder.setting(
        "accent-color",
        options.accent_color.clone().unwrap_or_default(),
    );
    Ok(ActionKey::of(&builder.build()))
}

/// Runs the asset compile as a cached action (A2): consults `cache` under
/// the state key built from the catalog tree digest, the actool
/// fingerprint and the argv-affecting options. A miss compiles
/// ([`compile_asset_catalog`]) and stores the output manifest plus every
/// output blob under the key; a hit replays the stored manifest into
/// `out_dir` and re-digests the tree without invoking the tool. An
/// unreadable stored manifest degrades the consult to a miss (P4: disk is
/// the source of truth). The pre-validation runs on both paths (A4), so a
/// corrupt catalog refuses before any consult.
///
/// # Errors
///
/// The pre-validation refusals ([`ResourceError::AssetContentsInvalid`]),
/// [`ResourceError::KeyInvalid`] for a bad digest hex,
/// [`ResourceError::CacheUnusable`] when a store/blob/manifest read or
/// write fails, [`compile_asset_catalog`]'s errors on the miss path.
pub fn compile_asset_catalog_cached(
    driver: &dyn ToolDriver,
    root: &Path,
    catalog_token: &str,
    out_dir: &Path,
    options: &AssetsCompileOptions,
    raw_env: &BTreeMap<String, String>,
    handles: &ResourceCache<'_>,
) -> ResourceResult<CachedAssetCatalog> {
    options.validate()?;
    validate_catalog_contents(root, catalog_token)?;
    let inputs = catalog_tree_inputs(root, catalog_token)?;
    let key = assets_state_key(options, &inputs)?;
    let stored = match handles.cache.get(&key) {
        Ok(Some(manifest)) => Some(manifest),
        // A missing manifest is a miss (the HM-10 A1 convention); an
        // unreadable one degrades to a miss and is replaced by the
        // re-compile's put.
        Ok(None) | Err(_) => None,
    };
    if let Some(manifest) = stored {
        let _ = std::fs::remove_dir_all(out_dir);
        std::fs::create_dir_all(out_dir).map_err(|error| ResourceError::OutputWriteFailed {
            path: out_dir.display().to_string(),
            detail: error.to_string(),
        })?;
        manifest
            .replay(handles.store, out_dir)
            .map_err(|error| ResourceError::CacheUnusable {
                detail: error.to_string(),
            })?;
        let shape = finish_output(out_dir)?;
        return Ok(CachedAssetCatalog {
            output: AssetCatalogOutput {
                out_dir: out_dir.to_path_buf(),
                files: shape.files,
                tree_digest: shape.tree_digest,
                partial_info_plist: shape.partial_info_plist,
                // The cache stores outputs, not logs: a replay carries no
                // tool diagnostics.
                diagnostics: Vec::new(),
            },
            key,
            hit: true,
        });
    }
    let output = compile_asset_catalog(driver, root, catalog_token, out_dir, options, raw_env)?;
    let manifest = tree_manifest(out_dir, Some(handles.store))?;
    handles
        .cache
        .put(&key, &manifest)
        .map_err(|error| ResourceError::CacheUnusable {
            detail: error.to_string(),
        })?;
    Ok(CachedAssetCatalog {
        output,
        key,
        hit: false,
    })
}

/// The partial-Info.plist merge report: the merged dictionary, the keys
/// the merge added (sorted) and the keys where the base's value won
/// (sorted) — the build settings are authoritative, so a collision keeps
/// the base and is reported, never silently overridden.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeReport {
    /// The merged dictionary (base keys, plus every absent partial key).
    pub merged: PlistValue,
    /// The partial keys the merge added, sorted.
    pub added: Vec<String>,
    /// The partial keys whose value differed from the base's (the base
    /// kept), sorted.
    pub collisions: Vec<String>,
}

/// Merges actool's partial Info.plist into the base document (`HBR-1321`
/// guards): both documents must be top-level dictionaries; absent keys
/// are added, base keys win on collisions and every differing collision
/// is reported. Dictionary iteration is sorted, so the report is
/// deterministic and equal inputs merge to equal bytes.
///
/// # Errors
///
/// [`ResourceError::AssetPlistMergeInvalid`] when either document is not
/// a top-level dictionary.
pub fn merge_partial_info_plist(
    base: &PlistValue,
    partial: &PlistValue,
) -> ResourceResult<MergeReport> {
    let (PlistValue::Dictionary(base_map), PlistValue::Dictionary(partial_map)) = (base, partial)
    else {
        return Err(ResourceError::AssetPlistMergeInvalid {
            detail: "both documents must be dictionaries at the top level".to_owned(),
        });
    };
    let mut merged = base_map.clone();
    let mut added = Vec::new();
    let mut collisions = Vec::new();
    for (key, value) in partial_map {
        if let Some(existing) = merged.get(key) {
            if existing != value {
                collisions.push(key.clone());
            }
        } else {
            merged.insert(key.clone(), value.clone());
            added.push(key.clone());
        }
    }
    Ok(MergeReport {
        merged: PlistValue::Dictionary(merged),
        added,
        collisions,
    })
}
