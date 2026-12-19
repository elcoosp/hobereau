//! The resource action factory (HM-72 scope: "action factory keyed by
//! input digests and engine version"): the resource state key in the CAS
//! `resource` domain and the cached compile consult over the HM-10
//! action cache.
//!
//! The key mirrors the HM-29 bundle key shape: the HM-09 TLV preimage
//! with an empty argv (native engines spawn no tool, A4), every input as
//! a sorted typed digest input, and the key-affecting settings — the
//! engine names and versions that produced the outputs and each rule's
//! output plan. No root, wall-clock, env or identity enters the
//! preimage, so identical inputs from two checkout roots produce equal
//! keys (A2/R0).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::{ActionCache, ActionKey, Digest, Domain, KeyBuilder, ManifestEntry, OutputManifest};
use hbr_fs::PathToken;
use hbr_toolchain::ToolDriver;

use crate::catalog::compile_catalog;
use crate::error::{ResourceError, ResourceResult};
use crate::plist::compile_plist;
use crate::privacy::validate_xcprivacy;
use crate::rule::{Engine, ResourceRuleSet};
use crate::strings::{compile_strings, compile_stringsdict};

/// The engine that produced an output: the native compiler's registry
/// name and version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineStamp {
    /// The engine name (`plist`).
    pub name: String,
    /// The engine version.
    pub version: String,
}

/// The key inputs of one resource compile: sorted input digests plus the
/// engine stamps and output plans the compile consults. There is
/// deliberately no field for a path root, wall-clock, env or identity.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ResourceKeyInput {
    /// The inputs as sorted `(repo-relative token, content digest hex)`
    /// pairs.
    pub inputs: BTreeMap<PathToken, String>,
    /// The engine stamps (name → version), sorted by name.
    pub engines: BTreeMap<String, String>,
    /// Each matched rule's output plan as `suffix → outputs`, sorted.
    pub rule_outputs: BTreeMap<String, Vec<String>>,
}

impl ResourceKeyInput {
    /// Reads every input under `root`, stamps the engines the rule set
    /// would run and records the output plans — the complete key-affecting
    /// state of one consult.
    ///
    /// # Errors
    ///
    /// [`ResourceError::InputMissing`] when an input is missing or
    /// unreadable; [`ResourceError::RuleInvalid`] when the rule set is
    /// invalid.
    pub fn of_inputs(
        rules: &ResourceRuleSet,
        root: &Path,
        inputs: &[String],
    ) -> ResourceResult<Self> {
        let mut key_input = Self::default();
        for token in inputs {
            let path = PathToken::new(token).map_err(|error| ResourceError::InputMissing {
                path: token.clone(),
                detail: error.to_string(),
            })?;
            let bytes = std::fs::read(root.join(path.as_path())).map_err(|error| {
                ResourceError::InputMissing {
                    path: token.clone(),
                    detail: error.to_string(),
                }
            })?;
            key_input
                .inputs
                .insert(path, blake3::hash(&bytes).to_hex().to_string());
            let rule = rules
                .rule_for(token)
                .ok_or_else(|| ResourceError::RuleInvalid {
                    rule: token.clone(),
                    detail: "no rule matches this input".to_owned(),
                })?;
            key_input.engines.insert(
                rule.engine.name(),
                match &rule.engine {
                    Engine::Native(engine) => engine.version().to_owned(),
                    Engine::Tool(_) => "delegated".to_owned(),
                },
            );
            key_input.rule_outputs.insert(
                rule.matches.clone(),
                rule.outputs
                    .iter()
                    .map(|plan| format!("{}:{}", plan.output, plan.binary))
                    .collect(),
            );
        }
        Ok(key_input)
    }
}

/// Builds the resource state key (`hbr:v1:resource:<blake3-hex>` shape,
/// [`Domain::Resource`]): empty argv (no tool runs), the sorted typed
/// input digests and the engine/output settings.
///
/// # Errors
///
/// [`ResourceError::KeyInvalid`] when a digest hex does not parse into a
/// typed [`Digest`].
pub fn resource_state_key(input: &ResourceKeyInput) -> ResourceResult<ActionKey> {
    let mut builder = KeyBuilder::new(Domain::Resource);
    for (token, hex) in &input.inputs {
        let digest = Digest::from_str(hex).map_err(|error| ResourceError::KeyInvalid {
            detail: error.to_string(),
        })?;
        builder = builder.input(token.clone(), digest);
    }
    for (engine, version) in &input.engines {
        builder = builder.setting(format!("engine:{engine}"), version.clone());
    }
    for (suffix, outputs) in &input.rule_outputs {
        builder = builder.setting(format!("outputs:{suffix}"), outputs.join(";"));
    }
    Ok(ActionKey::of(&builder.build()))
}

/// One compile's outputs: the written files (sorted, relative to the
/// output root) and the tree digest over them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceOutput {
    /// The output root.
    pub out_dir: PathBuf,
    /// The written files, relative to `out_dir`, sorted.
    pub files: Vec<String>,
    /// The digest over the output tree (the manifest's tree digest).
    pub tree_digest: Digest,
}

/// One cached consult.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedResources {
    /// The compile's outputs (compiled on a miss, replayed on a hit).
    pub output: ResourceOutput,
    /// The state key the consult ran under.
    pub key: ActionKey,
    /// Whether the consult hit the cache.
    pub hit: bool,
}

/// Compiles the inputs through the rule registry into `out_dir` (A4:
/// native engines only, in-process). The output token of a single-output
/// rule is `<input>.<output-name>`; a catalog rule emits its per-locale
/// layout under the input's directory. A tool-engine rule refuses typed
/// (no driver is supplied, so nothing spawns — A4).
///
/// # Errors
///
/// [`ResourceError::RuleInvalid`] when no rule matches;
/// [`ResourceError::InputMissing`] when an input is unreadable;
/// [`ResourceError::EngineUnsupported`] when a rule delegates to a tool;
/// the engines' own refusals on malformed inputs;
/// [`ResourceError::OutputWriteFailed`] when a write fails.
pub fn compile_resources(
    rules: &ResourceRuleSet,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
) -> ResourceResult<ResourceOutput> {
    compile_resources_inner(&Delegation::None, rules, root, inputs, out_dir)
}

/// Compiles the inputs through the rule registry with the HM-73
/// delegation available (HM-73: the actool wrapper slots into this
/// dispatch): a tool-engine rule naming `actool` compiles through the
/// [`crate::assets::compile_asset_catalog`] wrapper (the catalog tree
/// lands in the same `out_dir` tree), every other tool still refuses
/// typed (`HBR-1315` — this row wires actool only). Native engines run
/// exactly as in [`compile_resources`].
///
/// # Errors
///
/// [`compile_resources`]'s errors, plus the delegation wrapper's own
/// (`HBR-1317`…`HBR-1321`) on the actool arm.
pub fn compile_resources_with_driver(
    rules: &ResourceRuleSet,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    driver: &dyn ToolDriver,
    options: &crate::assets::AssetsCompileOptions,
    raw_env: &BTreeMap<String, String>,
) -> ResourceResult<ResourceOutput> {
    compile_resources_inner(
        &Delegation::Assets {
            driver,
            options,
            raw_env,
        },
        rules,
        root,
        inputs,
        out_dir,
    )
}

/// The delegation availability of one consult: the plain native consult
/// ([`compile_resources`]) has none, the HM-73 consult carries the driver
/// plus the actool options and the raw env the §6 scrub starts from.
enum Delegation<'a> {
    /// No delegation: tool rules refuse typed.
    None,
    /// The actool delegation is wired.
    Assets {
        driver: &'a dyn ToolDriver,
        options: &'a crate::assets::AssetsCompileOptions,
        raw_env: &'a BTreeMap<String, String>,
    },
}

/// The shared compile loop: one input at a time, native engines in
/// process (bytes read only here — a delegated input may be a directory,
/// never read), tool rules per the delegation.
fn compile_resources_inner(
    delegation: &Delegation<'_>,
    rules: &ResourceRuleSet,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
) -> ResourceResult<ResourceOutput> {
    let mut written: Vec<String> = Vec::new();
    for token in inputs {
        let path = PathToken::new(token).map_err(|error| ResourceError::InputMissing {
            path: token.clone(),
            detail: error.to_string(),
        })?;
        let full = root.join(path.as_path());
        let rule = rules
            .rule_for(token)
            .ok_or_else(|| ResourceError::RuleInvalid {
                rule: token.clone(),
                detail: "no rule matches this input".to_owned(),
            })?;
        match &rule.engine {
            Engine::Tool(tool) => match delegation {
                Delegation::None => {
                    return Err(ResourceError::EngineUnsupported {
                        engine: tool.tool.clone(),
                        detail: format!(
                            "the rule for {token} delegates to a tool; native compilation \
                             refuses until the delegation milestone wires it"
                        ),
                    });
                }
                Delegation::Assets {
                    driver,
                    options,
                    raw_env,
                } if tool.tool == crate::assets::ACTOOL_TOOL => {
                    let compiled = crate::assets::compile_asset_catalog(
                        *driver, root, token, out_dir, options, raw_env,
                    )?;
                    written.extend(compiled.files);
                }
                Delegation::Assets { .. } => {
                    return Err(ResourceError::EngineUnsupported {
                        engine: tool.tool.clone(),
                        detail: format!(
                            "the rule for {token} delegates to {tool_name}; this row \
                             wires the actool delegation only",
                            tool_name = tool.tool
                        ),
                    });
                }
            },
            Engine::Native(engine) => {
                let bytes = std::fs::read(&full).map_err(|error| ResourceError::InputMissing {
                    path: token.clone(),
                    detail: error.to_string(),
                })?;
                let source = std::str::from_utf8(&bytes)
                    .map_err(|error| ResourceError::PlistInvalid {
                        path: token.clone(),
                        detail: format!("the input is not UTF-8: {error}"),
                    })?
                    .to_owned();
                compile_native_input(
                    engine,
                    &source,
                    token,
                    &full,
                    out_dir,
                    &plan_suffix(&rule.outputs),
                    &mut written,
                )?;
            }
        }
    }
    written.sort();
    let manifest = tree_manifest(out_dir, None)?;
    Ok(ResourceOutput {
        out_dir: out_dir.to_path_buf(),
        files: written,
        tree_digest: manifest.tree_digest(),
    })
}

/// Compiles one native-engine input in process (A4): the engine's own
/// compiler runs over the input bytes and its output lands in the shared
/// tree (a single-output rule appends the suffix to the token; a catalog
/// rule emits its per-locale layout under the input's directory).
///
/// # Errors
///
/// [`ResourceError::InputMissing`] when the bytes are unreadable (the
/// caller already read them, so only the engine internals remain);
/// the engines' own refusals on malformed inputs;
/// [`ResourceError::OutputWriteFailed`] when a write fails.
fn compile_native_input(
    engine: &crate::rule::NativeEngine,
    source: &str,
    token: &str,
    full: &Path,
    out_dir: &Path,
    output_suffix: &str,
    written: &mut Vec<String>,
) -> ResourceResult<()> {
    match engine {
        crate::rule::NativeEngine::Catalog => {
            let output = compile_catalog(
                source,
                full,
                &crate::catalog::CatalogCompileOptions::default(),
            )?;
            // The catalog's per-locale layout lands under the input's own
            // directory, mirrored inside `out_dir`.
            let parent = Path::new(token).parent().unwrap_or(Path::new(""));
            let parent_prefix = parent.display().to_string();
            for (relative, compiled) in output.files {
                let target = if parent_prefix.is_empty() {
                    out_dir.join(&relative)
                } else {
                    out_dir.join(&parent_prefix).join(&relative)
                };
                write_output(&target, &compiled)?;
                written.push(if parent_prefix.is_empty() {
                    relative
                } else {
                    format!("{parent_prefix}/{relative}")
                });
            }
        }
        crate::rule::NativeEngine::Plist => {
            let compiled = compile_plist(source, full)?;
            let name = format!("{token}.{output_suffix}");
            write_output(&out_dir.join(&name), &compiled)?;
            written.push(name);
        }
        crate::rule::NativeEngine::Strings => {
            let compiled = compile_strings(source, full)?;
            let name = format!("{token}.{output_suffix}");
            write_output(&out_dir.join(&name), &compiled)?;
            written.push(name);
        }
        crate::rule::NativeEngine::Stringsdict => {
            let compiled = compile_stringsdict(source, full)?;
            let name = format!("{token}.{output_suffix}");
            write_output(&out_dir.join(&name), &compiled)?;
            written.push(name);
        }
        crate::rule::NativeEngine::Privacy => {
            let report = validate_xcprivacy(source, full)?;
            let rendered = render_report(&report);
            let name = format!("{token}.{output_suffix}");
            write_output(&out_dir.join(&name), rendered.as_bytes())?;
            written.push(name);
        }
    }
    Ok(())
}

/// The single-output rule's output suffix (the first declared output).
fn plan_suffix(outputs: &[crate::rule::ResourceOutputPlan]) -> String {
    outputs
        .first()
        .map_or("compiled".to_owned(), |plan| plan.output.clone())
}

/// Writes one output file, creating parent directories.
fn write_output(path: &Path, bytes: &[u8]) -> ResourceResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ResourceError::OutputWriteFailed {
            path: path.display().to_string(),
            detail: error.to_string(),
        })?;
    }
    std::fs::write(path, bytes).map_err(|error| ResourceError::OutputWriteFailed {
        path: path.display().to_string(),
        detail: error.to_string(),
    })
}

/// The canonical JSON of a privacy report (the text output the
/// `Privacy` engine writes).
fn render_report(report: &crate::privacy::PrivacyReport) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "tracking: {}", report.tracking);
    let _ = writeln!(text, "tracking_domains:");
    for domain in &report.tracking_domains {
        let _ = writeln!(text, "  {domain}");
    }
    let _ = writeln!(
        text,
        "collected_data_types: {}",
        report.collected_data_types.len()
    );
    for entry in &report.collected_data_types {
        let _ = writeln!(
            text,
            "  {} linked={} tracking={} purposes={}",
            entry.data_type,
            entry.linked,
            entry.tracking,
            entry.purposes.join(",")
        );
    }
    let _ = writeln!(text, "accessed_api_types:");
    for entry in &report.accessed_api_types {
        let _ = writeln!(
            text,
            "  {} reasons={}",
            entry.category,
            entry.reasons.join(",")
        );
    }
    text
}

/// Walks the output tree (sorted) and builds its manifest, optionally
/// storing every file as a content blob (the miss path does; the replay
/// path already materialized the bytes).
pub(crate) fn tree_manifest(
    out_dir: &Path,
    store: Option<&hbr_cas::CasStore>,
) -> ResourceResult<OutputManifest> {
    let mut manifest = OutputManifest::new();
    let mut tokens = walk_all(out_dir)?;
    tokens.sort();
    for token in &tokens {
        let path = out_dir.join(token);
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|error| ResourceError::OutputWriteFailed {
                path: path.display().to_string(),
                detail: error.to_string(),
            })?;
        if metadata.is_dir() || metadata.is_symlink() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| ResourceError::OutputWriteFailed {
            path: path.display().to_string(),
            detail: error.to_string(),
        })?;
        let digest = match store {
            Some(store) => {
                store
                    .put_content(&bytes)
                    .map_err(|error| ResourceError::CacheUnusable {
                        detail: error.to_string(),
                    })?
            }
            None => Digest::from_str(&blake3::hash(&bytes).to_hex()).map_err(|error| {
                ResourceError::KeyInvalid {
                    detail: error.to_string(),
                }
            })?,
        };
        manifest.push(ManifestEntry {
            path: token.clone(),
            digest,
            mode: entry_mode(&metadata),
        });
    }
    Ok(manifest)
}

/// The relative tokens of a recursive walk (unsorted).
pub(crate) fn walk_all(root: &Path) -> ResourceResult<Vec<String>> {
    let mut tokens = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(prefix) = stack.pop() {
        let dir = if prefix.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&prefix)
        };
        let entries =
            std::fs::read_dir(&dir).map_err(|error| ResourceError::OutputWriteFailed {
                path: dir.display().to_string(),
                detail: error.to_string(),
            })?;
        for entry in entries {
            let entry = entry.map_err(|error| ResourceError::OutputWriteFailed {
                path: dir.display().to_string(),
                detail: error.to_string(),
            })?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let token = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let is_dir = entry
                .file_type()
                .map_err(|error| ResourceError::OutputWriteFailed {
                    path: dir.display().to_string(),
                    detail: error.to_string(),
                })?
                .is_dir();
            if is_dir {
                stack.push(token);
            } else {
                tokens.push(token);
            }
        }
    }
    Ok(tokens)
}

/// The unix mode of one entry (0755 directories, source modes for
/// files).
#[cfg(unix)]
pub(crate) fn entry_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

/// On platforms without POSIX permission bits the record carries a
/// constant placeholder (the supported hosts run the unix path).
#[cfg(not(unix))]
fn entry_mode(_metadata: &std::fs::Metadata) -> u32 {
    0o644
}

/// Runs the resource compile as a cached action: consults `cache` under
/// the state key built from `key_input`. A miss compiles
/// ([`compile_resources`]) and stores every output as a content blob
/// plus the [`OutputManifest`] under the key. A hit replays the stored
/// manifest into `out_dir` and re-digests the tree. An unreadable
/// stored manifest degrades the consult to a miss — the re-compile
/// replaces the entry (P4: disk is the source of truth).
///
/// # Errors
///
/// [`ResourceError::KeyInvalid`] for a bad digest hex;
/// [`ResourceError::CacheUnusable`] when a store/blob/manifest read or
/// write fails; [`compile_resources`]'s errors on the miss path.
pub fn compile_resources_cached(
    rules: &ResourceRuleSet,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    key_input: &ResourceKeyInput,
    cache: &ActionCache,
    store: &hbr_cas::CasStore,
) -> ResourceResult<CachedResources> {
    let key = resource_state_key(key_input)?;
    let stored = match cache.get(&key) {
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
            .replay(store, out_dir)
            .map_err(|error| ResourceError::CacheUnusable {
                detail: error.to_string(),
            })?;
        let files = walk_all(out_dir)?;
        let manifest = tree_manifest(out_dir, None)?;
        return Ok(CachedResources {
            output: ResourceOutput {
                out_dir: out_dir.to_path_buf(),
                files,
                tree_digest: manifest.tree_digest(),
            },
            key,
            hit: true,
        });
    }
    let output = compile_resources(rules, root, inputs, out_dir)?;
    let manifest = tree_manifest(out_dir, Some(store))?;
    cache
        .put(&key, &manifest)
        .map_err(|error| ResourceError::CacheUnusable {
            detail: error.to_string(),
        })?;
    Ok(CachedResources {
        output,
        key,
        hit: false,
    })
}
