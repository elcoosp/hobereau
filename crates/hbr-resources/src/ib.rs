//! The ibtool delegation (HM-75): Interface Builder resources —
//! storyboards and xibs — compiled and linked through the [`ToolDriver`]
//! seam with per-file cached actions.
//!
//! The documented model (the macOS T3 oracle recording validates the
//! shapes against the real tool): every input plans its own actions — a
//! compile for a `.xib` (straight to its final `Base.lproj`-aware path)
//! and a compile-then-link pair for a `.storyboard` (the compile lands
//! under the `.ib` intermediate root, the link materializes the final
//! `.storyboardc` at the bundle path). The argv shapes are the
//! [`ib_compile_argv`] / [`ib_link_argv`] forms — golden-pinned. The
//! tool's XML1 diagnostics (the `com.apple.ibtool.document.*` arrays)
//! map to typed entries carrying the file and line spans the XML
//! provides (A3); an errors document refuses (`HBR-1324`).
//!
//! The cached consult is per family (one input's action pair), keyed by
//! the input digest, the import-strings digest, the ibtool fingerprint
//! and the action kind — so editing one storyboard re-runs only that
//! storyboard's actions (A2). On a host without ibtool the action fails
//! with the typed `HBR-1323` diagnostic naming the macOS /
//! remote-execution requirement (A4) — never a silent skip.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use hbr_cas::{ActionKey, CasStore, Digest, Domain, KeyBuilder, ManifestEntry};
use hbr_fs::PathToken;
use hbr_toolchain::{EnvPolicy, ToolDriver, ToolRequest};

use crate::action::{entry_mode, walk_all};
use crate::assets::{AssetDiagnosticSeverity, plist_string, position};
use crate::error::{ResourceError, ResourceResult};
use crate::plist::parse_xml_plist;
use crate::value::PlistValue;

/// The delegated tool this row wires (`ibtool`).
pub const IBTOOL_TOOL: &str = "ibtool";

/// The partial Info.plist file name the documented compile argv requests
/// from ibtool (`--output-partial-info-plist`), at the output root. The
/// phase-level artifact: regenerated on a miss, absent on a fully
/// cached consult.
pub const IBTOOL_PARTIAL_INFO_PLIST: &str = "IBTool_generated_info.plist";

/// The out_dir-relative intermediate root where storyboard compiles land
/// before the link materializes the bundle-side final (the finals are
/// the observable output list; the intermediates ride the per-family
/// manifests only).
pub const IB_INTERMEDIATE_DIR: &str = ".ib";

/// The XML1 stdout keys ibtool reports its document diagnostics under
/// (the macOS T3 oracle validates the shapes against the real tool).
const ERRORS_KEY: &str = "com.apple.ibtool.document.errors";
const WARNINGS_KEY: &str = "com.apple.ibtool.document.warnings";
const NOTICES_KEY: &str = "com.apple.ibtool.document.notices";

/// The ibtool compile options: everything that shapes the invocations or
/// the cache identity. There is deliberately no field for a path root,
/// wall-clock or identity — the fingerprint is the caller's probed
/// ibtool identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IbCompileOptions {
    /// The ibtool fingerprint (the probed tool identity; A2's key half).
    pub ibtool_fingerprint: String,
    /// The per-input localization strings import (`input token → strings
    /// token`): the compile argv carries `--import <abs strings>` and the
    /// strings digest rides the family's cache key.
    pub import_strings: BTreeMap<String, String>,
    /// The SDK root the §6 env whitelist carries (`SDKROOT`), when probed.
    pub sdk_root: Option<String>,
    /// The developer dir the §6 env whitelist carries (`DEVELOPER_DIR`),
    /// when probed.
    pub developer_dir: Option<String>,
    /// The whole-run wall-clock budget per tool invocation.
    pub timeout: Duration,
}

impl IbCompileOptions {
    /// Builds and validates the options (`HBR-1325` guards): the
    /// fingerprint non-empty.
    ///
    /// # Errors
    ///
    /// [`ResourceError::IbToolRunFailed`] when the fingerprint is empty.
    pub fn new(ibtool_fingerprint: impl Into<String>) -> ResourceResult<Self> {
        let options = Self {
            ibtool_fingerprint: ibtool_fingerprint.into(),
            import_strings: BTreeMap::new(),
            sdk_root: None,
            developer_dir: None,
            timeout: Duration::from_secs(600),
        };
        options.validate()?;
        Ok(options)
    }

    /// Associates one input with its localization strings file.
    #[must_use]
    pub fn with_import_strings(mut self, input: String, strings: String) -> Self {
        self.import_strings.insert(input, strings);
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

    /// Sets the per-invocation wall-clock budget.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Validates the options (`HBR-1325` guards): a non-empty fingerprint
    /// and non-empty tokens in the import map. Re-checked before every
    /// consult, so builder-set fields fail closed too.
    ///
    /// # Errors
    ///
    /// [`ResourceError::IbToolRunFailed`] naming the offending field.
    pub fn validate(&self) -> ResourceResult<()> {
        if self.ibtool_fingerprint.is_empty() {
            return Err(ResourceError::IbToolRunFailed {
                detail: "the ibtool fingerprint is empty; probe the toolchain and feed \
                         the fingerprint the consult keys on"
                    .to_owned(),
            });
        }
        for (input, strings) in &self.import_strings {
            if input.is_empty() || strings.is_empty() {
                return Err(ResourceError::IbToolRunFailed {
                    detail: "the strings import map carries an empty token".to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// The kind of one planned action: a compile (every input) or the link
/// that materializes a compiled storyboard into the bundle (storyboards
/// only — a compiled `.nib` needs no link step).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IbActionKind {
    /// The per-input compile (`--compile`).
    Compile,
    /// The per-storyboard link (`--link`).
    Link,
}

/// One planned action: the input it belongs to, its kind, the exact argv
/// the wrapper drives, the final output token (relative to the output
/// root) and the compile's written path (the `.ib` intermediate for a
/// storyboard compile, the final path for an xib compile; the compiled
/// input the link consumes, for a link action).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IbAction {
    /// The input token this action belongs to.
    pub input: String,
    /// The action kind.
    pub kind: IbActionKind,
    /// The exact argv the wrapper drives (absolute paths at plan time).
    pub argv: Vec<String>,
    /// The final output token, relative to the output root.
    pub output: String,
    /// The compile's written path, relative to the output root (`.ib`
    /// intermediates included); for a link action, the compiled input it
    /// consumes, relative to the output root.
    pub intermediate: String,
}

/// The documented ibtool compile argv (A1, golden-pinned by
/// `tests/goldens/hm75_ibtool_argv_v1.txt`): the diagnostics flags, the
/// xml1 output format, the partial Info.plist destination, the optional
/// strings import, the `--compile` output path and the input path — in
/// that fixed order. `input`, `strings`, `compile_output` and
/// `partial_plist` are display paths (the golden pins the
/// relative-token form; the planner passes the real paths).
#[must_use]
pub fn ib_compile_argv(
    input: &str,
    strings: Option<&str>,
    compile_output: &str,
    partial_plist: &str,
) -> Vec<String> {
    let mut argv = vec![
        IBTOOL_TOOL.to_owned(),
        "--errors".to_owned(),
        "--warnings".to_owned(),
        "--notices".to_owned(),
        "--output-format".to_owned(),
        "xml1".to_owned(),
        "--output-partial-info-plist".to_owned(),
        partial_plist.to_owned(),
    ];
    if let Some(strings) = strings {
        argv.push("--import".to_owned());
        argv.push(strings.to_owned());
    }
    argv.push("--compile".to_owned());
    argv.push(compile_output.to_owned());
    argv.push(input.to_owned());
    argv
}

/// The documented ibtool link argv (A1, golden-pinned in the same
/// golden): the diagnostics flags, the xml1 output format, the `--link`
/// bundle root and the compiled inputs — in that fixed order.
#[must_use]
pub fn ib_link_argv(compiled: &str, bundle_root: &str) -> Vec<String> {
    vec![
        IBTOOL_TOOL.to_owned(),
        "--errors".to_owned(),
        "--warnings".to_owned(),
        "--notices".to_owned(),
        "--output-format".to_owned(),
        "xml1".to_owned(),
        "--link".to_owned(),
        bundle_root.to_owned(),
        compiled.to_owned(),
    ]
}

/// The compiled-output name of one input: `<stem>.nib` for an `.xib`,
/// `<stem>.storyboardc` for a `.storyboard` — placed beside the input's
/// own directory (the `Base.lproj` placement, A1).
fn output_relative(input_token: &str) -> ResourceResult<(String, String)> {
    let path = Path::new(input_token);
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| ResourceError::IbPlanInvalid {
            input: input_token.to_owned(),
            detail: "the input carries no extension".to_owned(),
        })?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| ResourceError::IbPlanInvalid {
            input: input_token.to_owned(),
            detail: "the input carries no file stem".to_owned(),
        })?;
    let out_extension = match extension {
        "xib" => "nib",
        "storyboard" => "storyboardc",
        other => {
            return Err(ResourceError::IbPlanInvalid {
                input: input_token.to_owned(),
                detail: format!("only .xib and .storyboard inputs are plannable, not .{other}"),
            });
        }
    };
    let dir = path
        .parent()
        .map_or_else(String::new, |parent| format!("{}/", parent.display()));
    Ok((format!("{dir}{stem}.{out_extension}"), extension.to_owned()))
}

/// Plans the per-file actions (A1): a compile for every input and, for
/// storyboards, the link that materializes the compiled archive at the
/// bundle path. Inputs must exist under the root and be `.xib` or
/// `.storyboard`; an associated strings import must exist too
/// (`HBR-1322` refusals, before any invocation).
///
/// # Errors
///
/// [`ResourceError::IbPlanInvalid`] when an input is unplannable
/// (unknown extension, missing file, missing strings import).
pub fn ib_actions(
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &IbCompileOptions,
) -> ResourceResult<Vec<IbAction>> {
    options.validate()?;
    let out_display = out_dir.display().to_string();
    let mut actions = Vec::with_capacity(inputs.len() * 2);
    for input in inputs {
        let (final_relative, extension) = output_relative(input)?;
        let input_path = root.join(input);
        if !input_path.is_file() {
            return Err(ResourceError::IbPlanInvalid {
                input: input.clone(),
                detail: "the input is not a file under the root".to_owned(),
            });
        }
        let strings = options.import_strings.get(input);
        if let Some(strings) = strings
            && !root.join(strings).is_file()
        {
            return Err(ResourceError::IbPlanInvalid {
                input: input.clone(),
                detail: format!("the strings import is not a file under the root: {strings}"),
            });
        }
        let compile_intermediate = if extension == "storyboard" {
            Path::new(IB_INTERMEDIATE_DIR)
                .join(&final_relative)
                .display()
                .to_string()
        } else {
            final_relative.clone()
        };
        let compile_out = Path::new(out_dir)
            .join(&compile_intermediate)
            .display()
            .to_string();
        let partial_out = Path::new(out_dir)
            .join(IBTOOL_PARTIAL_INFO_PLIST)
            .display()
            .to_string();
        let compile_argv = ib_compile_argv(
            &input_path.display().to_string(),
            strings
                .map(|token| root.join(token).display().to_string())
                .as_deref(),
            &compile_out,
            &partial_out,
        );
        actions.push(IbAction {
            input: input.clone(),
            kind: IbActionKind::Compile,
            argv: compile_argv,
            output: final_relative.clone(),
            intermediate: compile_intermediate.clone(),
        });
        if extension == "storyboard" {
            let link_argv = ib_link_argv(&compile_out, &out_display);
            actions.push(IbAction {
                input: input.clone(),
                kind: IbActionKind::Link,
                argv: link_argv,
                output: final_relative.clone(),
                intermediate: compile_intermediate,
            });
        }
    }
    Ok(actions)
}

/// One ibtool consult's outputs: the final files (sorted, relative to
/// the output root — the `.ib` intermediates stay out of the list), the
/// tree digest over the whole output tree, the partial Info.plist token
/// when a miss regenerated it, and the tool's non-fatal diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IbOutput {
    /// The output root.
    pub out_dir: PathBuf,
    /// The final files, relative to `out_dir`, sorted.
    pub files: Vec<String>,
    /// The digest over the output tree.
    pub tree_digest: Digest,
    /// The partial Info.plist token (relative to `out_dir`) when a miss
    /// regenerated it; a fully cached consult replays the compiled
    /// outputs without the phase-level partial plist.
    pub partial_info_plist: Option<String>,
    /// The tool's non-fatal diagnostics (warnings and notices), in
    /// document order across the consult's invocations.
    pub diagnostics: Vec<IbToolDiagnostic>,
}

/// The typed IB diagnostic entry (A3): the same shape the asset
/// delegation carries — severity, message and the file/line/column
/// spans the XML provides — under the IB-specific name.
pub type IbToolDiagnostic = crate::assets::AssetToolDiagnostic;

/// One cached IB consult (all families).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedIb {
    /// The consult's outputs (compiled on misses, replayed on hits).
    pub output: IbOutput,
    /// The per-family state keys the consult ran under, in input order.
    pub keys: Vec<ActionKey>,
    /// Whether EVERY family hit the cache.
    pub hit: bool,
}

/// One parsed stdout diagnostic, split by fatality: tool severities ride
/// the output, an errors document refuses the compile.
enum ParsedDiagnostic {
    /// A non-fatal entry (warning/notice).
    Tool(crate::assets::AssetToolDiagnostic),
    /// A fatal entry, rendered for the `HBR-1324` detail (with its span).
    Fatal(String),
}

/// Parses the ibtool XML1 stdout into typed diagnostics (A3): the
/// `com.apple.ibtool.document.errors` array entries (and any unknown
/// diagnostics key — fail closed) become [`ParsedDiagnostic::Fatal`]
/// renders carrying the file and line spans; the warnings and notices
/// arrays become typed entries. A stdout that is not the documented
/// plist document refuses with `HBR-1325`.
///
/// # Errors
///
/// [`ResourceError::IbToolRunFailed`] when the stdout is not UTF-8, not
/// a plist document, or an entry is structurally malformed.
fn parse_tool_diagnostics(stdout: &[u8]) -> ResourceResult<Vec<ParsedDiagnostic>> {
    let text =
        String::from_utf8(stdout.to_vec()).map_err(|error| ResourceError::IbToolRunFailed {
            detail: format!("ibtool stdout is not UTF-8: {error}"),
        })?;
    let value = parse_xml_plist(&text, Path::new("ibtool-stdout")).map_err(|error| {
        ResourceError::IbToolRunFailed {
            detail: format!("ibtool stdout is not the documented xml1 plist document: {error}"),
        }
    })?;
    let PlistValue::Dictionary(top) = &value else {
        return Err(ResourceError::IbToolRunFailed {
            detail: "ibtool stdout is not a plist dictionary".to_owned(),
        });
    };
    let mut parsed = Vec::new();
    // Document order, deterministic: errors, then warnings, then notices.
    let families = [
        (ERRORS_KEY, None),
        (WARNINGS_KEY, Some(AssetDiagnosticSeverity::Warning)),
        (NOTICES_KEY, Some(AssetDiagnosticSeverity::Notice)),
    ];
    for (key, severity) in families {
        let Some(entries) = top.get(key) else {
            continue;
        };
        let PlistValue::Array(entries) = entries else {
            return Err(ResourceError::IbToolRunFailed {
                detail: format!("the ibtool {key} entry is not an array"),
            });
        };
        for entry in entries {
            let PlistValue::Dictionary(entry) = entry else {
                return Err(ResourceError::IbToolRunFailed {
                    detail: format!("an ibtool {key} entry is not a dictionary"),
                });
            };
            let Some(message) = entry.get("message").and_then(plist_string) else {
                return Err(ResourceError::IbToolRunFailed {
                    detail: format!("an ibtool {key} entry carries no message string"),
                });
            };
            let file = entry.get("filename").and_then(plist_string);
            let line = position(entry.get("line"))?;
            let column = position(entry.get("column"))?;
            let span = |rendered: &mut String| {
                if let Some(file) = &file {
                    let line = line.map_or_else(|| "-".to_owned(), |value| value.to_string());
                    let column = column.map_or_else(|| "-".to_owned(), |value| value.to_string());
                    let _ = std::fmt::Write::write_fmt(
                        rendered,
                        format_args!(" at {file}:{line}:{column}"),
                    );
                }
            };
            if let Some(severity) = severity {
                parsed.push(ParsedDiagnostic::Tool(crate::assets::AssetToolDiagnostic {
                    severity,
                    message,
                    file,
                    line,
                    column,
                }));
            } else {
                let mut rendered = format!("[error] {message}");
                span(&mut rendered);
                parsed.push(ParsedDiagnostic::Fatal(rendered));
            }
        }
    }
    Ok(parsed)
}

/// Drives one planned action through the seam, mapping the refusal and
/// the stdout into the typed shapes (A3/A4).
///
/// # Errors
///
/// [`ResourceError::IbToolUnavailable`] when the host has no ibtool
/// (`HBR-1006` from the seam, A4); [`ResourceError::IbToolDiagnostics`]
/// when the stdout carries an errors document (A3);
/// [`ResourceError::IbToolRunFailed`] on a non-zero exit, an
/// undocumented stdout or the driver refusing the request.
fn run_action(
    driver: &dyn ToolDriver,
    action: &IbAction,
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    options: &IbCompileOptions,
) -> ResourceResult<Vec<ParsedDiagnostic>> {
    let tmp_dir = root.join(".hobereau").join("tmp");
    let mut policy = EnvPolicy::from_env(raw_env, &tmp_dir);
    if let Some(dir) = &options.developer_dir {
        policy = policy.with_developer_dir(dir.clone());
    }
    if let Some(sdk) = &options.sdk_root {
        policy = policy.with_sdk_root(sdk.clone());
    }
    let request = ToolRequest::new(
        &action.argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "ibtool",
    )
    .with_env(policy.scrub())
    .with_timeout(options.timeout);
    let response = driver.run(&request).map_err(|diagnostic| {
        if diagnostic.code().raw() == hbr_diag::codes::EXEC_SPAWN {
            ResourceError::IbToolUnavailable {
                tool: IBTOOL_TOOL.to_owned(),
                detail: diagnostic.message().to_owned(),
            }
        } else {
            ResourceError::IbToolRunFailed {
                detail: format!(
                    "the ToolDriver seam refused the invocation: {}",
                    diagnostic.message()
                ),
            }
        }
    })?;
    if response.exit != 0 {
        return Err(ResourceError::IbToolRunFailed {
            detail: format!(
                "ibtool exited {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    parse_tool_diagnostics(&response.stdout)
}

/// Compiles and links the inputs through the [`ToolDriver`] seam (A1):
/// the per-file actions run as planned, fatal diagnostics refuse with
/// their spans (A3) and the produced tree is digested (finals listed,
/// `.ib` intermediates covered by the digest only).
///
/// # Errors
///
/// [`ResourceError::IbPlanInvalid`] on an unplannable input;
/// [`ResourceError::IbToolUnavailable`] on a host without ibtool (A4);
/// [`ResourceError::IbToolDiagnostics`] on an errors document (A3);
/// [`ResourceError::IbToolRunFailed`] on the other run refusals;
/// [`ResourceError::OutputWriteFailed`] when the output walk fails.
pub fn compile_ib_catalogs(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &IbCompileOptions,
    raw_env: &BTreeMap<String, String>,
) -> ResourceResult<IbOutput> {
    options.validate()?;
    let actions = ib_actions(root, inputs, out_dir, options)?;
    let mut diagnostics = Vec::new();
    for action in &actions {
        for entry in run_action(driver, action, root, raw_env, options)? {
            match entry {
                ParsedDiagnostic::Tool(diagnostic) => diagnostics.push(diagnostic),
                ParsedDiagnostic::Fatal(rendered) => {
                    return Err(ResourceError::IbToolDiagnostics { detail: rendered });
                }
            }
        }
    }
    let output = ib_output_shape(out_dir)?;
    Ok(IbOutput {
        out_dir: out_dir.to_path_buf(),
        files: output.files,
        tree_digest: output.tree_digest,
        partial_info_plist: output.partial_info_plist,
        diagnostics,
    })
}

/// Walks and digests the produced output tree: the finals (everything
/// outside the `.ib` intermediate root) are the observable file list;
/// the digest covers the whole tree. The partial Info.plist token is
/// picked up when a miss regenerated it.
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] on the tree walk;
/// [`ResourceError::KeyInvalid`] on the digest build.
fn ib_output_shape(out_dir: &Path) -> ResourceResult<OutputShape> {
    let mut all = if out_dir.is_dir() {
        walk_all(out_dir)?
    } else {
        Vec::new()
    };
    all.sort();
    let files: Vec<String> = all
        .iter()
        .filter(|file| !Path::new(file).starts_with(IB_INTERMEDIATE_DIR))
        .cloned()
        .collect();
    let partial = files
        .iter()
        .any(|file| file == IBTOOL_PARTIAL_INFO_PLIST)
        .then(|| IBTOOL_PARTIAL_INFO_PLIST.to_owned());
    let manifest = crate::action::tree_manifest(out_dir, None)?;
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

/// Builds the per-family state key (`Domain::Resource`): the input
/// digest (and the import-strings digest when associated) as typed
/// inputs, the ibtool fingerprint and the action kind as settings. No
/// root, wall-clock, env or identity enters the preimage (A2/R0).
///
/// # Errors
///
/// [`ResourceError::IbToolRunFailed`] when an input is unreadable;
/// [`ResourceError::KeyInvalid`] when a digest does not parse.
fn family_state_key(
    root: &Path,
    input: &str,
    options: &IbCompileOptions,
    kind: &str,
) -> ResourceResult<ActionKey> {
    let digest_of = |token: &str| -> ResourceResult<(PathToken, Digest)> {
        let bytes =
            std::fs::read(root.join(token)).map_err(|error| ResourceError::IbToolRunFailed {
                detail: format!("the consult input is unreadable: {token}: {error}"),
            })?;
        let token = PathToken::new(token).map_err(|error| ResourceError::KeyInvalid {
            detail: error.to_string(),
        })?;
        let digest = Digest::from_str(&blake3::hash(&bytes).to_hex()).map_err(|error| {
            ResourceError::KeyInvalid {
                detail: error.to_string(),
            }
        })?;
        Ok((token, digest))
    };
    let mut builder = KeyBuilder::new(Domain::Resource);
    let (token, digest) = digest_of(input)?;
    builder = builder.input(token, digest);
    if let Some(strings) = options.import_strings.get(input) {
        let (token, digest) = digest_of(strings)?;
        builder = builder.input(token, digest);
    }
    builder = builder.setting("engine:ibtool", options.ibtool_fingerprint.clone());
    builder = builder.setting("kind", kind.to_owned());
    Ok(ActionKey::of(&builder.build()))
}

/// The per-family manifest: the family's own output paths (the compile
/// intermediate and the final) as manifest entries, blobs stored in
/// `store`.
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] when a read fails;
/// [`ResourceError::CacheUnusable`] when a blob put fails.
fn family_manifest(
    out_dir: &Path,
    family: &IbAction,
    store: &CasStore,
) -> ResourceResult<hbr_cas::OutputManifest> {
    let mut manifest = hbr_cas::OutputManifest::new();
    let mut paths = BTreeSet::new();
    paths.insert(family.intermediate.clone());
    paths.insert(family.output.clone());
    for relative in &paths {
        let path = out_dir.join(relative);
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| ResourceError::OutputWriteFailed {
            path: path.display().to_string(),
            detail: error.to_string(),
        })?;
        let digest = store
            .put_content(&bytes)
            .map_err(|error| ResourceError::CacheUnusable {
                detail: error.to_string(),
            })?;
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|error| ResourceError::OutputWriteFailed {
                path: path.display().to_string(),
                detail: error.to_string(),
            })?;
        manifest.push(ManifestEntry {
            path: relative.clone(),
            digest,
            mode: entry_mode(&metadata),
        });
    }
    Ok(manifest)
}

/// Runs the IB compile as the per-family cached action consult (A2):
/// every input's action pair consults its own state key — a hit replays
/// the family manifest without invoking the tool, a miss runs the
/// family's actions and stores its manifest. Editing one input re-runs
/// only that input's actions. The pre-plan validation runs before any
/// consult.
///
/// # Errors
///
/// [`ResourceError::IbPlanInvalid`] on an unplannable input;
/// [`ResourceError::KeyInvalid`] for a bad digest;
/// [`ResourceError::CacheUnusable`] when a store/blob/manifest read or
/// write fails; [`compile_ib_catalogs`]'s run refusals on a miss.
pub fn compile_ib_catalogs_cached(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &IbCompileOptions,
    raw_env: &BTreeMap<String, String>,
    handles: &crate::assets::ResourceCache<'_>,
) -> ResourceResult<CachedIb> {
    options.validate()?;
    let actions = ib_actions(root, inputs, out_dir, options)?;
    // Group the actions per family (input), in input order.
    let mut families: Vec<(String, Vec<&IbAction>)> = Vec::new();
    for action in &actions {
        match families.last_mut() {
            Some((input, group)) if *input == action.input => group.push(action),
            _ => families.push((action.input.clone(), vec![action])),
        }
    }
    let mut keys = Vec::with_capacity(families.len());
    let mut diagnostics: Vec<IbToolDiagnostic> = Vec::new();
    let mut all_hit = true;
    for (input, group) in &families {
        let kind = if group.len() > 1 { "storyboard" } else { "xib" };
        let key = family_state_key(root, input, options, kind)?;
        keys.push(key.clone());
        let stored = match handles.cache.get(&key) {
            Ok(Some(manifest)) => Some(manifest),
            Ok(None) | Err(_) => None,
        };
        if let Some(manifest) = stored {
            manifest.replay(handles.store, out_dir).map_err(|error| {
                ResourceError::CacheUnusable {
                    detail: error.to_string(),
                }
            })?;
        } else {
            {
                all_hit = false;
                for action in group {
                    for entry in run_action(driver, action, root, raw_env, options)? {
                        match entry {
                            ParsedDiagnostic::Tool(diagnostic) => diagnostics.push(diagnostic),
                            ParsedDiagnostic::Fatal(rendered) => {
                                return Err(ResourceError::IbToolDiagnostics { detail: rendered });
                            }
                        }
                    }
                }
                let manifest = family_manifest(out_dir, group[0], handles.store)?;
                handles.cache.put(&key, &manifest).map_err(|error| {
                    ResourceError::CacheUnusable {
                        detail: error.to_string(),
                    }
                })?;
            }
        }
    }
    let output = ib_output_shape(out_dir)?;
    Ok(CachedIb {
        output: IbOutput {
            out_dir: out_dir.to_path_buf(),
            files: output.files,
            tree_digest: output.tree_digest,
            partial_info_plist: output.partial_info_plist,
            diagnostics,
        },
        keys,
        hit: all_hit,
    })
}
