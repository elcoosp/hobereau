//! The Core Data / App Intents / privacy-aggregation delegation (HM-77):
//! the remaining common Xcode resource compilers.
//!
//! The documented model (the macOS T3 oracle recording validates the
//! shapes against the real tools): a `.xcdatamodeld` compiles through
//! `momc` — the minimal documented positional form
//! `momc <source> <output-dir>` — into the bundle as `<stem>.momd`, and a
//! `.xcmappingmodel` compiles through `mapc` into the compiled mapping
//! model beside it. The momc output tree's generated sources (the
//! class-definition headers the class codegen emits alongside the compiled
//! model) are discovered from the output and declared for the owning
//! target's compile to consume. App Intents metadata extraction runs
//! `appintentsmetadataprocessor` AFTER the owning target's Swift module
//! compile, with the module's const-value outputs (the
//! `-emit-const-values` side files) as its declared inputs — planning
//! refuses while those files are absent, so the graph order is enforced by
//! the inputs, not by convention.
//!
//! Unsupported resource kinds (`.rcproject`, the Reality Composer FENCE)
//! refuse typed with the full file list — never a silent drop. Privacy
//! manifests from embedded frameworks are discovered, validated through
//! the [`crate::privacy`] validator and aggregated — never silently
//! dropped (A4).
//!
//! On a host without the tools the actions fail with the typed
//! `HBR-1331` diagnostic naming macOS and remote execution — never a
//! silent skip.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use hbr_cas::{ActionKey, CasStore, Digest, Domain, KeyBuilder, ManifestEntry};
use hbr_fs::PathToken;
use hbr_toolchain::{EnvPolicy, ToolDriver, ToolRequest};

use crate::action::{entry_mode, walk_all};
use crate::error::{ResourceError, ResourceResult};
use crate::privacy::validate_xcprivacy;

/// The Core Data model compiler (`momc`).
pub const MOMC_TOOL: &str = "momc";

/// The mapping-model compiler (`mapc`).
pub const MAPC_TOOL: &str = "mapc";

/// The App Intents metadata processor
/// (`appintentsmetadataprocessor`, the "Extract app intents metadata"
/// build phase).
pub const APPINTENTS_TOOL: &str = "appintentsmetadataprocessor";

/// The Reality Composer project kind: FENCE ("No Reality Composer
/// assets") — refused typed, never compiled.
const UNSUPPORTED_KINDS: [&str; 1] = ["rcproject"];

/// The models/App Intents compile options: everything that shapes the
/// invocations or the cache identity. There is deliberately no field for a
/// path root, wall-clock or identity — the fingerprint is the caller's
/// probed tool identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsCompileOptions {
    /// The probed tool identity the consult keys on (one fingerprint for
    /// the momc/mapc/appintentsmetadataprocessor family — they ship in
    /// the same toolchain).
    pub toolchain_fingerprint: String,
    /// The owning target's module name (the extraction's `--module-name`).
    pub module_name: String,
    /// The platform family (the extraction's `--platform-family`, e.g.
    /// `macOS`).
    pub platform_family: String,
    /// The deployment target (the extraction's `--deployment-target`).
    pub deployment_target: String,
    /// The target triple (the extraction's `--target-triple`).
    pub target_triple: String,
    /// The toolchain dir (the extraction's `--toolchain-dir`), when probed.
    pub toolchain_dir: Option<String>,
    /// The SDK root the §6 env whitelist carries (`SDKROOT`), when probed.
    pub sdk_root: Option<String>,
    /// The developer dir the §6 env whitelist carries (`DEVELOPER_DIR`),
    /// when probed.
    pub developer_dir: Option<String>,
    /// The App Intents extraction inputs: the Swift module's
    /// `-emit-const-values` output tokens (A2; empty = the module has no
    /// App Intents, no extraction is planned).
    pub app_intents_const_vals: Vec<String>,
    /// The bundle-relative metadata output the extraction writes (e.g.
    /// `<Module>.appintents`).
    pub app_intents_output: String,
    /// The whole-run wall-clock budget per tool invocation.
    pub timeout: Duration,
}

impl ModelsCompileOptions {
    /// Builds the options (`HBR-1330` guards): the fingerprint is checked
    /// here; the extraction fields are builder-set and re-checked by
    /// [`Self::validate`] before every consult.
    ///
    /// # Errors
    ///
    /// [`ResourceError::ModelsPlanInvalid`] when the fingerprint is empty.
    pub fn new(toolchain_fingerprint: impl Into<String>) -> ResourceResult<Self> {
        let options = Self {
            toolchain_fingerprint: toolchain_fingerprint.into(),
            module_name: String::new(),
            platform_family: String::new(),
            deployment_target: String::new(),
            target_triple: String::new(),
            toolchain_dir: None,
            sdk_root: None,
            developer_dir: None,
            app_intents_const_vals: Vec::new(),
            app_intents_output: String::new(),
            timeout: Duration::from_secs(600),
        };
        if options.toolchain_fingerprint.is_empty() {
            return Err(ResourceError::ModelsPlanInvalid {
                input: "toolchain_fingerprint".to_owned(),
                detail: "the toolchain fingerprint is empty; probe the toolchain and feed \
                         the fingerprint the consult keys on"
                    .to_owned(),
            });
        }
        Ok(options)
    }

    /// Sets the owning target's module name.
    #[must_use]
    pub fn with_module_name(mut self, module: impl Into<String>) -> Self {
        self.module_name = module.into();
        self
    }

    /// Sets the platform family.
    #[must_use]
    pub fn with_platform_family(mut self, family: impl Into<String>) -> Self {
        self.platform_family = family.into();
        self
    }

    /// Sets the deployment target.
    #[must_use]
    pub fn with_deployment_target(mut self, target: impl Into<String>) -> Self {
        self.deployment_target = target.into();
        self
    }

    /// Sets the target triple.
    #[must_use]
    pub fn with_target_triple(mut self, triple: impl Into<String>) -> Self {
        self.target_triple = triple.into();
        self
    }

    /// Sets the probed toolchain dir (the extraction's `--toolchain-dir`).
    #[must_use]
    pub fn with_toolchain_dir(mut self, dir: impl Into<String>) -> Self {
        self.toolchain_dir = Some(dir.into());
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

    /// Enables the App Intents extraction over `const_vals` writing
    /// `output` (A2).
    #[must_use]
    pub fn with_app_intents_extraction(
        mut self,
        const_vals: Vec<String>,
        output: impl Into<String>,
    ) -> Self {
        self.app_intents_const_vals = const_vals;
        self.app_intents_output = output.into();
        self
    }

    /// Sets the per-invocation wall-clock budget.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Validates the options (`HBR-1330` guards). Re-checked before every
    /// consult, so builder-set fields fail closed too.
    ///
    /// # Errors
    ///
    /// [`ResourceError::ModelsPlanInvalid`] naming the offending field.
    pub fn validate(&self) -> ResourceResult<()> {
        if self.toolchain_fingerprint.is_empty() {
            return Err(ResourceError::ModelsPlanInvalid {
                input: "toolchain_fingerprint".to_owned(),
                detail: "the toolchain fingerprint is empty; probe the toolchain and feed \
                         the fingerprint the consult keys on"
                    .to_owned(),
            });
        }
        if self.app_intents_const_vals.iter().any(String::is_empty) {
            return Err(ResourceError::ModelsPlanInvalid {
                input: "app_intents_const_vals".to_owned(),
                detail: "a const-value input token is empty".to_owned(),
            });
        }
        if !self.app_intents_const_vals.is_empty() && self.app_intents_output.is_empty() {
            return Err(ResourceError::ModelsPlanInvalid {
                input: "app_intents_output".to_owned(),
                detail: "the extraction output token is empty".to_owned(),
            });
        }
        for (field, value) in [
            ("module_name", &self.module_name),
            ("platform_family", &self.platform_family),
            ("deployment_target", &self.deployment_target),
            ("target_triple", &self.target_triple),
        ] {
            if value.is_empty() {
                return Err(ResourceError::ModelsPlanInvalid {
                    input: field.to_owned(),
                    detail: "the App Intents extraction fields must be set before planning \
                             (module, platform family, deployment target, target triple)"
                        .to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// The kind of one planned models action: a Core Data model compile, a
/// mapping-model compile or the App Intents metadata extraction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelsActionKind {
    /// The momc compile (`.xcdatamodeld` → `.momd`).
    Model,
    /// The mapc compile (`.xcmappingmodel` → the compiled mapping model).
    Mapping,
    /// The appintentsmetadataprocessor extraction.
    AppIntents,
}

impl ModelsActionKind {
    /// The action kind's cache-key stamp.
    #[must_use]
    pub const fn stamp(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Mapping => "mapping",
            Self::AppIntents => "app-intents",
        }
    }
}

/// One planned action: the input it belongs to, its kind, the exact argv
/// the wrapper drives, the output token (relative to the output root),
/// the tool it runs and — for the extraction — the const-value inputs the
/// graph order hangs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsAction {
    /// The input token this action belongs to (the extraction belongs to
    /// the module, its input names the const-values list).
    pub input: String,
    /// The action kind.
    pub kind: ModelsActionKind,
    /// The exact argv the wrapper drives (absolute paths at plan time).
    pub argv: Vec<String>,
    /// The output token, relative to the output root.
    pub output: String,
}

/// The documented momc compile argv (A1, golden-pinned by
/// `tests/goldens/hm77_models_argv_v1.txt`): the tool, the source
/// `.xcdatamodeld` and the output directory — the minimal documented
/// positional form. `source` and `output_dir` are display paths (the
/// golden pins the relative-token form; the planner passes the real
/// paths).
#[must_use]
pub fn momc_compile_argv(source: &str, output_dir: &str) -> Vec<String> {
    vec![
        MOMC_TOOL.to_owned(),
        source.to_owned(),
        output_dir.to_owned(),
    ]
}

/// The documented mapc compile argv (A1, golden-pinned in the same
/// golden): the tool, the source `.xcmappingmodel` and the compiled
/// mapping-model output. The compiled output's extension is the
/// T3-oracle-validated detail (unverified until recorded, ADR-free drift
/// note in the PR).
#[must_use]
pub fn mapc_compile_argv(source: &str, output: &str) -> Vec<String> {
    vec![MAPC_TOOL.to_owned(), source.to_owned(), output.to_owned()]
}

/// The documented appintentsmetadataprocessor argv (A2, golden-pinned in
/// the same golden): the module identity, the const-value inputs (the
/// `-emit-const-values` side files the Swift compile emitted) and the
/// metadata output — the "Extract app intents metadata" build phase. The
/// const-value digests ride the consult key, so a fresh Swift compile
/// re-runs the extraction and nothing else.
#[must_use]
pub fn app_intents_argv(
    const_vals: &[String],
    output: &str,
    options: &ModelsCompileOptions,
) -> Vec<String> {
    let mut argv = vec![
        APPINTENTS_TOOL.to_owned(),
        "--module-name".to_owned(),
        options.module_name.clone(),
        "--platform-family".to_owned(),
        options.platform_family.clone(),
        "--deployment-target".to_owned(),
        options.deployment_target.clone(),
        "--target-triple".to_owned(),
        options.target_triple.clone(),
    ];
    if let Some(dir) = &options.toolchain_dir {
        argv.push("--toolchain-dir".to_owned());
        argv.push(dir.clone());
    }
    argv.push("--swift-const-vals-list".to_owned());
    argv.extend(const_vals.iter().cloned());
    argv.push("--output".to_owned());
    argv.push(output.to_owned());
    argv.push("--force".to_owned());
    argv.push("--deployment-aware-processing".to_owned());
    argv.push("--validate-assistant-intents".to_owned());
    argv.push("--no-app-shortcuts-localization".to_owned());
    argv
}

/// Classifies one input: its planned kind and output token (relative to
/// the output root), or the typed refusal for kinds this row does not
/// compile (A3: the unsupported kinds — `.rcproject` and friends — carry
/// the FENCE; unknown extensions are not plannable here either, they are
/// plain-copy resources).
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] when the input is unplannable.
fn classify(input: &str) -> ResourceResult<(ModelsActionKind, String)> {
    let path = Path::new(input);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| ResourceError::ModelsPlanInvalid {
            input: input.to_owned(),
            detail: "the input carries no file stem".to_owned(),
        })?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| ResourceError::ModelsPlanInvalid {
            input: input.to_owned(),
            detail: "the input carries no extension".to_owned(),
        })?;
    if UNSUPPORTED_KINDS.contains(&extension) {
        return Err(ResourceError::ModelsPlanInvalid {
            input: input.to_owned(),
            detail: format!(
                "Reality Composer assets are out of scope (the FENCE: no Reality \
                 Composer assets) — the .{extension} input is refused, never compiled"
            ),
        });
    }
    match extension {
        "xcdatamodeld" => Ok((ModelsActionKind::Model, format!("{stem}.momd"))),
        "xcmappingmodel" => Ok((ModelsActionKind::Mapping, format!("{stem}.cdmappingmodel"))),
        other => Err(ResourceError::ModelsPlanInvalid {
            input: input.to_owned(),
            detail: format!(
                "only .xcdatamodeld and .xcmappingmodel inputs are plannable here, \
                 not .{other}"
            ),
        }),
    }
}

/// Plans the model compiles and the App Intents extraction (A1, A2):
/// every input must exist under the root; unsupported kinds refuse typed
/// (`HBR-1330`) listing the file. The extraction is planned last, keyed on
/// the const-value files the Swift compile emitted — while any of them is
/// absent the plan refuses, so the extraction cannot be planned before
/// its compile ran (the graph order is the inputs).
///
/// The extraction inputs are the options'
/// [`ModelsCompileOptions::app_intents_const_vals`] (the module's
/// `-emit-const-values` output tokens, repo-relative); the output rides
/// [`ModelsCompileOptions::app_intents_output`]. An empty const-value
/// list skips the extraction — a module without App Intents has nothing
/// to extract.
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] when an input is unplannable, a
/// const-value file is missing or the options are malformed.
///
/// # Panics
///
/// Never in practice: the only panicking path is the planner's own
/// invariant that a non-empty const-value list yields a non-empty first
/// token, which the empty check guarantees.
pub fn model_actions(
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &ModelsCompileOptions,
) -> ResourceResult<Vec<ModelsAction>> {
    options.validate()?;
    let mut actions = Vec::with_capacity(inputs.len() + 1);
    for input in inputs {
        let (kind, output) = classify(input)?;
        let input_path = root.join(input);
        // A `.xcdatamodeld`/`.xcmappingmodel` is a bundle DIRECTORY (the
        // versioned model sources live inside it), never a plain file.
        if !input_path.exists() {
            return Err(ResourceError::ModelsPlanInvalid {
                input: input.clone(),
                detail: "the input does not exist under the root".to_owned(),
            });
        }
        let argv = match kind {
            ModelsActionKind::Model => momc_compile_argv(
                &input_path.display().to_string(),
                &Path::new(out_dir).join(&output).display().to_string(),
            ),
            ModelsActionKind::Mapping => mapc_compile_argv(
                &input_path.display().to_string(),
                &Path::new(out_dir).join(&output).display().to_string(),
            ),
            // The classify map never yields AppIntents for a model input.
            ModelsActionKind::AppIntents => unreachable!("model inputs classify to momc/mapc"),
        };
        actions.push(ModelsAction {
            input: input.clone(),
            kind,
            argv,
            output,
        });
    }
    let const_vals = options.app_intents_const_vals.as_slice();
    if !const_vals.is_empty() {
        for token in const_vals {
            if !root.join(token).is_file() {
                return Err(ResourceError::ModelsPlanInvalid {
                    input: token.clone(),
                    detail: "the const-value output is absent — the App Intents extraction \
                             runs after the Swift module compile, so its inputs must exist \
                             before the plan is built (the graph order is the inputs)"
                        .to_owned(),
                });
            }
        }
        let argv = app_intents_argv(
            &const_vals
                .iter()
                .map(|token| root.join(token).display().to_string())
                .collect::<Vec<_>>(),
            &Path::new(out_dir)
                .join(&options.app_intents_output)
                .display()
                .to_string(),
            options,
        );
        actions.push(ModelsAction {
            input: const_vals.first().expect("non-empty").clone(),
            kind: ModelsActionKind::AppIntents,
            argv,
            output: options.app_intents_output.clone(),
        });
    }
    Ok(actions)
}

/// One models consult's outputs: the compiled outputs (sorted, relative to
/// the output root — the `.momd`/mapping-model trees and the extraction
/// metadata), the tree digest over the whole output tree and the generated
/// sources the model compiles declared for the owning target's compile
/// (A1: the class-definition headers under the compiled outputs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsOutput {
    /// The output root.
    pub out_dir: PathBuf,
    /// The compiled outputs, relative to `out_dir`, sorted.
    pub files: Vec<String>,
    /// The digest over the output tree.
    pub tree_digest: Digest,
    /// The generated sources the owning target's compile consumes
    /// (repo-relative when they land under the output root), sorted.
    pub generated_sources: Vec<String>,
}

/// One cached models consult (all families).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedModels {
    /// The consult's outputs (compiled on misses, replayed on hits).
    pub output: ModelsOutput,
    /// The state keys the consult ran under, in family order.
    pub keys: Vec<ActionKey>,
    /// Whether EVERY family hit the cache.
    pub hit: bool,
}

/// Builds one family's state key (`Domain::Resource`): the input digests
/// as typed inputs, the tool fingerprint and the action kind as settings.
/// The extraction's inputs are the const-value outputs (A2: a fresh Swift
/// compile changes the digest and re-runs the extraction). No root,
/// wall-clock, env or identity enters the preimage (R0).
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] when an input is unreadable;
/// [`ResourceError::KeyInvalid`] when a digest does not parse.
fn family_state_key(
    root: &Path,
    inputs: &[String],
    options: &ModelsCompileOptions,
    kind: ModelsActionKind,
) -> ResourceResult<ActionKey> {
    let digest_of = |token: &str| -> ResourceResult<(PathToken, Digest)> {
        let path = root.join(token);
        // A model input is a bundle DIRECTORY (the versioned sources live
        // inside it); its digest streams the sorted relative contents —
        // deterministic across checkout roots.
        let hex = if path.is_dir() {
            let mut files = crate::action::walk_all(&path).map_err(|error| {
                ResourceError::ModelsPlanInvalid {
                    input: token.to_owned(),
                    detail: format!("the consult input is unreadable: {error}"),
                }
            })?;
            files.sort();
            let mut hasher = blake3::Hasher::new();
            for relative in &files {
                let bytes = std::fs::read(path.join(relative)).map_err(|error| {
                    ResourceError::ModelsPlanInvalid {
                        input: token.to_owned(),
                        detail: format!("the consult input is unreadable: {error}"),
                    }
                })?;
                hasher.update(relative.as_bytes());
                hasher.update(&bytes);
            }
            hasher.finalize().to_hex().to_string()
        } else {
            let bytes = std::fs::read(&path).map_err(|error| ResourceError::ModelsPlanInvalid {
                input: token.to_owned(),
                detail: format!("the consult input is unreadable: {error}"),
            })?;
            blake3::hash(&bytes).to_hex().to_string()
        };
        let token = PathToken::new(token).map_err(|error| ResourceError::KeyInvalid {
            detail: error.to_string(),
        })?;
        let digest = Digest::from_str(&hex).map_err(|error| ResourceError::KeyInvalid {
            detail: error.to_string(),
        })?;
        Ok((token, digest))
    };
    let mut builder = KeyBuilder::new(Domain::Resource);
    let mut seen = BTreeSet::new();
    for input in inputs {
        if !seen.insert(input.clone()) {
            continue;
        }
        let (token, digest) = digest_of(input)?;
        builder = builder.input(token, digest);
    }
    builder = builder.setting("engine:models", options.toolchain_fingerprint.clone());
    builder = builder.setting("kind", kind.stamp().to_owned());
    builder = builder.setting("module", options.module_name.clone());
    Ok(ActionKey::of(&builder.build()))
}

/// One family's manifest: the family's own output paths as manifest
/// entries, blobs stored in `store`. The momc family covers its whole
/// output tree (the `.momd` directory walk), the extraction its metadata
/// file.
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] when a read fails;
/// [`ResourceError::CacheUnusable`] when a blob put fails.
fn family_manifest(
    out_dir: &Path,
    family: &ModelsAction,
    store: &CasStore,
) -> ResourceResult<hbr_cas::OutputManifest> {
    let mut manifest = hbr_cas::OutputManifest::new();
    let mut tokens = if family.kind == ModelsActionKind::Model {
        // The compiled model is a directory tree; everything under the
        // `.momd` output belongs to the family.
        let prefix = format!("{}/", family.output);
        let mut under = walk_all(out_dir)?;
        under.retain(|token| token.starts_with(&prefix));
        under
    } else {
        vec![family.output.clone()]
    };
    tokens.sort();
    for relative in &tokens {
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

/// Drives one planned action through the seam, mapping the refusal into
/// the typed shapes (A3's build side).
///
/// # Errors
///
/// [`ResourceError::ModelsToolUnavailable`] when the host has none of the
/// tools (`HBR-1006` from the seam); [`ResourceError::ModelsToolRunFailed`]
/// on a non-zero exit or the driver refusing the request.
fn run_action(
    driver: &dyn ToolDriver,
    action: &ModelsAction,
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    options: &ModelsCompileOptions,
) -> ResourceResult<()> {
    let tmp_dir = root.join(".hobereau").join("tmp");
    let mut policy = EnvPolicy::from_env(raw_env, &tmp_dir);
    if let Some(dir) = &options.developer_dir {
        policy = policy.with_developer_dir(dir.clone());
    }
    if let Some(sdk) = &options.sdk_root {
        policy = policy.with_sdk_root(sdk.clone());
    }
    let tool = match action.kind {
        ModelsActionKind::Model => MOMC_TOOL,
        ModelsActionKind::Mapping => MAPC_TOOL,
        ModelsActionKind::AppIntents => APPINTENTS_TOOL,
    };
    let request = ToolRequest::new(
        &action.argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        tool,
    )
    .with_env(policy.scrub())
    .with_timeout(options.timeout);
    let response = driver.run(&request).map_err(|diagnostic| {
        if diagnostic.code().raw() == hbr_diag::codes::EXEC_SPAWN {
            ResourceError::ModelsToolUnavailable {
                tool: tool.to_owned(),
                detail: diagnostic.message().to_owned(),
            }
        } else {
            ResourceError::ModelsToolRunFailed {
                detail: format!(
                    "the ToolDriver seam refused the invocation: {}",
                    diagnostic.message()
                ),
            }
        }
    })?;
    if response.exit != 0 {
        return Err(ResourceError::ModelsToolRunFailed {
            detail: format!(
                "{tool} exited {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    Ok(())
}

/// Compiles the inputs through the [`ToolDriver`] seam (A1, A2): the
/// model compiles run as planned and the produced tree is digested. The
/// model compiles' generated sources (the class-definition headers the
/// tool emits under the compiled output) are discovered from the output
/// tree and declared for the owning target's compile to consume.
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] on an unplannable input;
/// [`ResourceError::ModelsToolUnavailable`] on a host without the tools;
/// [`ResourceError::ModelsToolRunFailed`] on the other run refusals;
/// [`ResourceError::OutputWriteFailed`] when the output walk fails.
pub fn compile_models(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &ModelsCompileOptions,
    raw_env: &BTreeMap<String, String>,
) -> ResourceResult<ModelsOutput> {
    options.validate()?;
    let actions = model_actions(root, inputs, out_dir, options)?;
    for action in &actions {
        run_action(driver, action, root, raw_env, options)?;
    }
    models_output_shape(out_dir)
}

/// Walks and digests the produced output tree; the generated sources are
/// the `.h`/`.m` files the model compiles emitted under it (A1's
/// handoff).
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] on the tree walk;
/// [`ResourceError::KeyInvalid`] on the digest build.
fn models_output_shape(out_dir: &Path) -> ResourceResult<ModelsOutput> {
    let mut all = if out_dir.is_dir() {
        walk_all(out_dir)?
    } else {
        Vec::new()
    };
    all.sort();
    let manifest = crate::action::tree_manifest(out_dir, None)?;
    let mut generated_sources = Vec::new();
    for token in &all {
        let is_source = Path::new(token)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext == "h" || ext == "m");
        if is_source {
            generated_sources.push(token.clone());
        }
    }
    Ok(ModelsOutput {
        out_dir: out_dir.to_path_buf(),
        files: all,
        tree_digest: manifest.tree_digest(),
        generated_sources,
    })
}

/// Runs the models compile as the per-family cached action consult (A1,
/// A2): every model compile consults its own state key — the model digest
/// plus the tool fingerprint — and the extraction consults the const-value
/// digests, so a fresh Swift compile re-runs only the extraction. A hit
/// replays the family manifest without invoking the tool; a miss runs the
/// family's action and stores its manifest. The pre-plan validation runs
/// before any consult.
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] on an unplannable input;
/// [`ResourceError::KeyInvalid`] for a bad digest;
/// [`ResourceError::CacheUnusable`] when a store/blob/manifest read or
/// write fails; [`compile_models`]'s run refusals on a miss.
pub fn compile_models_cached(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &ModelsCompileOptions,
    raw_env: &BTreeMap<String, String>,
    handles: &crate::assets::ResourceCache<'_>,
) -> ResourceResult<CachedModels> {
    options.validate()?;
    let actions = model_actions(root, inputs, out_dir, options)?;
    let mut keys = Vec::with_capacity(actions.len());
    let mut all_hit = true;
    for action in &actions {
        let inputs = match action.kind {
            ModelsActionKind::AppIntents => options.app_intents_const_vals.clone(),
            _ => vec![action.input.clone()],
        };
        let key = family_state_key(root, &inputs, options, action.kind)?;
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
            all_hit = false;
            run_action(driver, action, root, raw_env, options)?;
            let manifest = family_manifest(out_dir, action, handles.store)?;
            handles
                .cache
                .put(&key, &manifest)
                .map_err(|error| ResourceError::CacheUnusable {
                    detail: error.to_string(),
                })?;
        }
    }
    let output = models_output_shape(out_dir)?;
    Ok(CachedModels {
        output,
        keys,
        hit: all_hit,
    })
}

/// Discovers the privacy manifests embedded in the frameworks (A4): every
/// `.xcprivacy` under each framework token's directory, sorted. A
/// framework directory that does not exist refuses — a declared embedded
/// framework that vanished is a build error, not a silent drop.
///
/// # Errors
///
/// [`ResourceError::ModelsPlanInvalid`] when a framework directory is
/// missing.
pub fn discover_privacy_manifests(
    root: &Path,
    frameworks: &[String],
) -> ResourceResult<Vec<String>> {
    let mut manifests = Vec::new();
    for framework in frameworks {
        let dir = root.join(framework);
        if !dir.is_dir() {
            return Err(ResourceError::ModelsPlanInvalid {
                input: framework.clone(),
                detail: "the embedded framework directory is missing — its privacy \
                         manifests cannot be discovered"
                    .to_owned(),
            });
        }
        for token in walk_all(&dir)? {
            if Path::new(&token).extension().and_then(|ext| ext.to_str()) == Some("xcprivacy") {
                manifests.push(format!("{framework}/{token}"));
            }
        }
    }
    manifests.sort();
    Ok(manifests)
}

/// The aggregated privacy manifest over the discovered ones (A4): the
/// tracking flag is the OR of the sources, the tracking domains and the
/// collected/accessed entries are the union (deduplicated, sorted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivacyAggregate {
    /// The aggregated `NSPrivacyTracking` flag (any source declares it).
    pub tracking: bool,
    /// The union of the sources' tracking domains, sorted.
    pub tracking_domains: Vec<String>,
    /// The union of the sources' collected data types, deduplicated.
    pub collected_data_types: Vec<crate::privacy::CollectedDataType>,
    /// The union of the sources' accessed API types, deduplicated by the
    /// category constant.
    pub accessed_api_types: Vec<crate::privacy::AccessedApiType>,
    /// The manifests the aggregate was built from, in discovery order.
    pub sources: Vec<String>,
}

/// Aggregates the discovered privacy manifests (A4): each source is
/// validated through the [`crate::privacy`] validator first (an invalid
/// manifest refuses — never silently dropped), then the union is built.
///
/// # Errors
///
/// [`ResourceError::PrivacyInvalid`] when a source manifest is invalid;
/// [`ResourceError::InputMissing`] when a manifest is unreadable;
/// [`ResourceError::PrivacyReasonUnknown`] when a declared reason code is
/// unknown.
pub fn aggregate_privacy_manifests(
    root: &Path,
    manifests: &[String],
) -> ResourceResult<PrivacyAggregate> {
    let mut tracking = false;
    let mut domains = BTreeSet::new();
    let mut collected: Vec<crate::privacy::CollectedDataType> = Vec::new();
    let mut accessed: BTreeMap<String, crate::privacy::AccessedApiType> = BTreeMap::new();
    for token in manifests {
        let bytes =
            std::fs::read(root.join(token)).map_err(|error| ResourceError::InputMissing {
                path: token.clone(),
                detail: error.to_string(),
            })?;
        let source = String::from_utf8(bytes).map_err(|error| ResourceError::PrivacyInvalid {
            path: token.clone(),
            detail: format!("the manifest is not UTF-8: {error}"),
        })?;
        let report = validate_xcprivacy(&source, &root.join(token))?;
        tracking |= report.tracking;
        domains.extend(report.tracking_domains.iter().cloned());
        for entry in report.collected_data_types {
            if !collected.contains(&entry) {
                collected.push(entry);
            }
        }
        for entry in report.accessed_api_types {
            accessed.entry(entry.category.clone()).or_insert(entry);
        }
    }
    Ok(PrivacyAggregate {
        tracking,
        tracking_domains: domains.into_iter().collect(),
        collected_data_types: collected,
        accessed_api_types: accessed.into_values().collect(),
        sources: manifests.to_vec(),
    })
}
