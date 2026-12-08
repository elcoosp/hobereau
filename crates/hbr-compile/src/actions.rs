//! The swiftc/clang action factories (Architecture v2 A.6 "Tools"; the
//! clang factory is HM-24): per-translation-unit compile actions whose
//! [`ActionKey`]s are built from the ADR-0002 TLV preimage via the HM-09
//! [`KeyBuilder`]/[`KeyRewriter`] (toolchain fingerprint, tokenized argv,
//! sorted typed input digests), the HM-24 settings-driven clang/PCH argv
//! synthesis ([`clang_compile_argv`]), and the scan action behind the A.6
//! [`ToolDriver`] seam with the explicit-module actions scheduled from the
//! scan graph.
//!
//! All tool invocations ride [`ToolDriver`] with a scrubbed env; the
//! action output is the compile product's bytes, stored into the CAS under
//! the action key. The synthesized clang/PCH argv is repo-relative — the
//! checkout path appears only inside the two prefix-map flags (HM-24 A2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder, KeyRewriter};
use hbr_diag::Diagnostic;
use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::{Digest, PathToken, StatCache, write_atomic};
use hbr_graph::{Action, ActionId, ActionKind, ActionOutput, ExecCtx};

use crate::clang::{ARCH, ClangCompilePlan, clang_compile_argv, source_language};
use crate::diagnostics::parse_tool_diagnostics;
use crate::error::{CompileError, CompileResult};
use crate::filemap::{module_map_file, output_file_map};
use crate::scan::ModuleScanGraph;
use crate::swift::{ModuleProduct, SwiftCompilePlan, swift_compile_argv};

/// The shared compile-plan context: the worktree root, the §5.4 tool
/// driver, the toolchain/SDK fingerprints (§5.2 key preimage), the §6
/// env whitelist inputs, the probed SDK root (`-isysroot`) and the
/// composed settings stack (`hbr-model`, HM-19) for the target wiring.
#[derive(Clone)]
pub struct CompileConfig {
    /// The worktree root; the synthesized argv is repo-relative to it and
    /// the driver runs with `cwd =` it.
    pub root: PathBuf,
    /// Every invocation goes through this driver (§5.4).
    pub driver: Arc<dyn ToolDriver>,
    /// The BLAKE3 toolchain fingerprint (hbr-toolchain, HM-16).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint, when a SDK was probed.
    pub sdk_fingerprint: Option<String>,
    /// The probed SDK root (`-isysroot`); `None` compiles without a
    /// sysroot flag (T2 fakes, Linux hosts without a probed SDK).
    pub sdk_root: Option<PathBuf>,
    /// The composed settings stack for the target wiring: when `Some`,
    /// `target_compile_actions` expands the known C settings through it;
    /// when `None`, the target's own settings layer is the stack (callers
    /// without a project compose via `hbr_model::target_settings_stack`).
    pub settings_stack: Option<hbr_model::SettingsStack>,
    /// The constructed minimal `PATH` passed through the §6 scrubber.
    pub env_path: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
}

/// One clang translation unit: its module, source, discovered header
/// inputs (from `.d` normalization, empty on the first build), the
/// expanded settings its argv synthesizes from, its optional precompiled
/// header input (HM-24 A4), and the deterministic output paths — all
/// repo-relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClangUnit {
    /// The module (target) name the unit belongs to.
    pub module_name: String,
    /// The source file, repo-relative.
    pub source: String,
    /// Header inputs discovered by `.d` normalization, repo-relative.
    pub headers: Vec<String>,
    /// The expanded build settings the argv synthesizes from (HM-24).
    pub settings: BTreeMap<String, String>,
    /// The precompiled header this unit loads (`-include-pch`), when its
    /// target declares a prefix header (HM-24 A4).
    pub pch: Option<PchInput>,
    /// The object output path, repo-relative.
    pub out_object: String,
    /// The `.d` output path, repo-relative.
    pub dep_file: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
}

/// The precompiled-header input one clang unit loads: the `.pch` path plus
/// the PCH action key, embedded in the unit's key so dependents invalidate
/// exactly when the PCH does (HM-24 A4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PchInput {
    /// The `.pch` file path, repo-relative.
    pub path: String,
    /// The key of the PCH action that produced the file.
    pub key: ActionKey,
}

/// One precompiled-header action unit: the prefix header, its discovered
/// include inputs (from the PCH's own `.d`, empty on the first build), and
/// the deterministic output paths — all repo-relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PchUnit {
    /// The module (target) name the PCH belongs to.
    pub module_name: String,
    /// The prefix header source, repo-relative.
    pub prefix_header: String,
    /// Include inputs discovered by the PCH's `.d` normalization.
    pub headers: Vec<String>,
    /// The `.pch` output path, repo-relative.
    pub out_pch: String,
    /// The PCH's own `.d` output path, repo-relative.
    pub dep_file: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The expanded build settings the argv synthesizes from (HM-24).
    pub settings: BTreeMap<String, String>,
}

/// One swift module compile unit (HM-25): the whole module — every source
/// rides one batch/WMO invocation, keyed by the sorted source digests —
/// plus the model-derived swift configuration the synthesis consumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwiftUnit {
    /// The module (target) name the unit compiles.
    pub module_name: String,
    /// Every source of the module, repo-relative (drives the
    /// output-file-map and the action's key inputs).
    pub sources: Vec<String>,
    /// The explicit-module map path (repo-relative), when the scan graph
    /// is available; `None` compiles without explicit modules.
    pub module_map: Option<String>,
    /// Directly imported internal module names, for `-Xcc -fmodule-file=`.
    pub imported_modules: Vec<String>,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The expanded build settings the argv synthesizes from (HM-25 A4:
    /// the language mode and strict concurrency derive from the model).
    pub settings: BTreeMap<String, String>,
    /// Library products parse as library (`-parse-as-library`).
    pub parse_as_library: bool,
    /// Whole-module compile parallelism (`-num-threads`); `None` omits the
    /// flag.
    pub num_threads: Option<usize>,
}

/// A clang compile action (`HBR` domain `clang`, HM-24): invokes the
/// settings-synthesized `clang` argv (repo-relative, `-MD -MF`, both
/// prefix maps, R0 date-time strict mode) and emits the object bytes.
#[derive(Clone)]
pub struct ClangAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    normalized: Vec<ArgToken>,
    env_path: String,
    root: PathBuf,
    source: String,
    out_path: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

/// A precompiled-header action (`HBR` domain `clang`, HM-24 A4): compiles
/// the prefix header with `clang -x c-header` into a `.pch`, keyed on the
/// prefix header and its discovered includes.
#[derive(Clone)]
pub struct PchAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    env_path: String,
    root: PathBuf,
    out_path: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

/// A swift module compile action (`HBR` domain `swiftc`, HM-25): invokes
/// one settings-synthesized `swiftc` batch/WMO argv over the whole module
/// (repo-relative, `-output-file-map`, both prefix maps, the
/// fingerprint-scoped module-cache redirect) and emits the module's
/// products — every object plus the interface — as the canonical
/// [`ModuleProduct`] bundle.
#[derive(Clone)]
pub struct SwiftcAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    normalized: Vec<ArgToken>,
    env_path: String,
    root: PathBuf,
    map_path: PathBuf,
    map_content: String,
    objects: Vec<String>,
    interface: Option<String>,
    driver: Arc<dyn ToolDriver>,
}

/// A scan action (`HBR` domain `scan`): runs
/// `swift-frontend -frontend -scan-dependencies` through the driver and
/// stores the canonical re-serialization of the parsed graph.
#[derive(Clone)]
pub struct ScanAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    env_path: String,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

/// An explicit-module compile action (`HBR` domain `module`): emits one
/// module's `.swiftmodule` after its scan-graph dependencies, carrying the
/// dependency keys in its own key so changes propagate (A2).
#[derive(Clone)]
pub struct SwiftModuleAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    env_path: String,
    root: PathBuf,
    out_path: PathBuf,
    map_path: PathBuf,
    map_content: String,
    deps: Vec<ActionId>,
    driver: Arc<dyn ToolDriver>,
}

impl ClangAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The key's normalized argv: the executed argv with every path
    /// rewritten to `@repo` tokens (HM-24 A2 — the checkout path appears
    /// nowhere in this rendering, prefix-map flags included).
    #[must_use]
    pub fn normalized_argv(&self) -> Vec<String> {
        self.normalized.iter().map(render_token).collect()
    }

    /// The `compile_commands.json` fragment for this action (HM-24, for
    /// HM-106 to aggregate). Consumer artifact — never part of a key.
    #[must_use]
    pub fn compile_command(&self) -> crate::clang::CompileCommandFragment {
        crate::clang::CompileCommandFragment {
            directory: self.root.display().to_string(),
            arguments: self.argv.clone(),
            file: self.root.join(&self.source).display().to_string(),
        }
    }
}

impl PchAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
}

/// Renders one typed argv token for the normalized argv (the rewriter only
/// produces literals and path tokens; the remaining variants are rendered
/// for completeness).
fn render_token(token: &ArgToken) -> String {
    match token {
        ArgToken::Lit(text) => text.clone(),
        ArgToken::Path(path) => path.as_str().to_owned(),
        ArgToken::Cas(digest) => digest.to_string(),
        ArgToken::OutputSlot(slot) => slot.to_string(),
    }
}

impl SwiftcAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The key's normalized argv: the KEY argv (the executed argv without
    /// the `-sdk` pair — SDK identity rides the fingerprint) with every
    /// path rewritten to `@repo` tokens (HM-25 A2 — the checkout path
    /// appears nowhere in this rendering, prefix-map flags included).
    #[must_use]
    pub fn normalized_argv(&self) -> Vec<String> {
        self.normalized.iter().map(render_token).collect()
    }

    /// The module's object outputs, repo-relative (the link stage's
    /// inputs; HM-25's per-module action declares one per source).
    #[must_use]
    pub fn objects(&self) -> &[String] {
        &self.objects
    }

    /// The module interface (`.swiftmodule`) output path, repo-relative.
    #[must_use]
    pub fn interface_path(&self) -> Option<&str> {
        self.interface.as_deref()
    }

    /// The output-file-map path, repo-relative.
    #[must_use]
    pub fn map_path(&self) -> &Path {
        &self.map_path
    }

    /// The synthesized output-file-map content (byte-stable, HM-25 A2).
    #[must_use]
    pub fn map_content(&self) -> &str {
        &self.map_content
    }
}

impl ScanAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
}

impl SwiftModuleAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
}

/// The shared §6-scrubbed env: the constructed `PATH` rides the whitelist
/// scrubber, `TMPDIR` is redirected under the build scratch (§6, §7).
fn scrubbed_env(env_path: &str, ctx: &ExecCtx) -> BTreeMap<String, String> {
    let raw = BTreeMap::from([("PATH".to_owned(), env_path.to_owned())]);
    EnvPolicy::from_env(&raw, &ctx.scratch_dir).scrub()
}

/// Invokes one tool through the §5.4 seam. Driver rejections (e.g. the
/// the `FakeDriver`'s `HBR-0301` argv diff) surface unchanged.
fn invoke(
    argv: &[String],
    env_path: &str,
    root: &Path,
    driver: &dyn ToolDriver,
    ctx: &ExecCtx,
) -> Result<ToolResponse, Diagnostic> {
    let request = ToolRequest {
        argv: argv.to_vec(),
        env: scrubbed_env(env_path, ctx),
        cwd: root.to_path_buf(),
        tag: "compile".to_owned(),
        ..ToolRequest::default()
    };
    driver.run(&request)
}

/// Turns a non-zero tool exit into `HBR-0606`, with the tool's stderr
/// parsed into typed diagnostics (HM-24: "Diagnostics parsed into
/// `Diagnostic` with spans") attached as related diagnostics.
fn expect_ok(response: ToolResponse, tool: &str, root: &Path) -> Result<ToolResponse, Diagnostic> {
    if response.exit == 0 {
        return Ok(response);
    }
    let stderr = String::from_utf8_lossy(&response.stderr);
    let error = CompileError::ToolFailed {
        detail: format!(
            "{tool} exited {} with stderr: {}",
            response.exit,
            stderr.trim()
        ),
    };
    let mut diagnostic = error.diagnostic();
    for parsed in parse_tool_diagnostics(&stderr, root) {
        diagnostic = diagnostic.with_related(parsed);
    }
    Err(diagnostic)
}

/// Reads a run product into the CAS payload, `HBR-0607` when missing.
fn read_output(root: &Path, out_path: &Path) -> Result<Vec<u8>, Diagnostic> {
    std::fs::read(root.join(out_path)).map_err(|e| {
        CompileError::OutputInvalid {
            path: out_path.display().to_string(),
            detail: e.to_string(),
        }
        .diagnostic()
    })
}

/// The key-affecting settings every compile key carries, so module identity
/// and platform stay in the preimage even if an argv flag ever changes.
fn base_settings(module_name: &str, platform: &str, min_os: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("module".to_owned(), module_name.to_owned()),
        ("platform".to_owned(), platform.to_owned()),
        ("min_os".to_owned(), min_os.to_owned()),
    ])
}

/// Digests one input file through a fresh [`StatCache`], mapping `HBR-0004`
/// /`HBR-0005` to `HBR-0601` (the input is unreadable at plan time). The
/// preimage consumes the typed [`Digest`] (HM-04: `Digest` is the public
/// type; the HM-09 TLV preimage encodes the raw 32 bytes).
fn digest_input(root: &Path, token: &PathToken) -> CompileResult<Digest> {
    StatCache::new()
        .digest(root, token)
        .map_err(|e| CompileError::SourceUnreadable {
            path: token.as_str().to_owned(),
            detail: e.to_string(),
        })
}

/// Keys a compile action through the HM-09 binary TLV preimage (ADR-0002):
/// raw argv is tokenized by the [`KeyRewriter`] (absolute paths become
/// `@repo` tokens, prefix-map flags are rewritten), inputs ride as typed
/// `(PathToken, Digest)` pairs; preimage violations map to `HBR-0608`.
fn build_key(
    config: &CompileConfig,
    domain: Domain,
    argv: &[String],
    inputs: BTreeMap<PathToken, Digest>,
    settings: BTreeMap<String, String>,
) -> CompileResult<ActionKey> {
    let rewriter = KeyRewriter::new(&config.root);
    let tokens = rewriter
        .rewrite_argv(argv)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let mut builder = KeyBuilder::new(domain)
        .toolchain_fingerprint(config.toolchain_fingerprint.clone())
        .sdk_fingerprint(config.sdk_fingerprint.clone().unwrap_or_default())
        .args(tokens);
    for (token, digest) in inputs {
        builder = builder.input(token, digest);
    }
    for (key, value) in settings {
        builder = builder.setting(key, value);
    }
    Ok(ActionKey::of(&builder.build()))
}

/// Builds one clang compile action (HM-24): the argv comes from the
/// settings-driven synthesis ([`clang_compile_argv`], repo-relative, both
/// prefix maps, `-MD -MF`, R0 date-time strict mode); the key inputs are
/// the source and its discovered header digests, and the key settings
/// carry the module identity plus the PCH action key when the unit loads a
/// precompiled header (A4).
///
/// # Errors
///
/// [`CompileError::SourceUnsupported`] (`HBR-0609`) when the source
/// extension is outside the clang set; [`CompileError::SourceUnreadable`]
/// (`HBR-0601`) when an input cannot be digested;
/// [`CompileError::KeyInvalid`] (`HBR-0608`) when the preimage cannot be
/// keyed.
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `clang:<source>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn clang_action(config: &CompileConfig, unit: &ClangUnit) -> CompileResult<ClangAction> {
    let root = &config.root;
    let language =
        source_language(&unit.source).ok_or_else(|| CompileError::SourceUnsupported {
            path: unit.source.clone(),
        })?;
    let source_token = PathToken::new(&unit.source).map_err(|_| CompileError::DepPathOutside {
        path: unit.source.clone(),
    })?;
    let mut inputs = BTreeMap::new();
    for header in &unit.headers {
        let token = PathToken::new(header).map_err(|_| CompileError::DepPathOutside {
            path: header.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }
    let source_digest = digest_input(root, &source_token)?;
    inputs.insert(source_token, source_digest);

    let argv = clang_compile_argv(
        root,
        config.sdk_root.as_deref(),
        ClangCompilePlan {
            language,
            source: &unit.source,
            output: &unit.out_object,
            dep_file: &unit.dep_file,
            min_os: &unit.min_os,
            settings: &unit.settings,
            pch: unit.pch.as_ref().map(|pch| pch.path.as_str()),
        },
    );
    let mut settings = base_settings(&unit.module_name, &unit.platform, &unit.min_os);
    if let Some(pch) = &unit.pch {
        settings.insert("pch".to_owned(), pch.key.to_string());
    }
    let key_side = key_argv(&argv, &["-isysroot"]);
    let key = build_key(config, Domain::Clang, &key_side, inputs, settings)?;
    let rewriter = KeyRewriter::new(root);
    let normalized = rewriter
        .rewrite_argv(&key_side)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let id = ActionId::new(format!("clang:{}", unit.source)).expect("source ids are non-empty");
    Ok(ClangAction {
        id,
        key,
        argv,
        normalized,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        source: unit.source.clone(),
        out_path: PathBuf::from(&unit.out_object),
        driver: Arc::clone(&config.driver),
    })
}

/// Builds one precompiled-header action (HM-24 A4): compiles the prefix
/// header with `clang -x c-header` into the `.pch`, carrying the header's
/// discovered include digests as key inputs (the PCH's own `.d` feeds the
/// same re-plan loop a TU's does). Dependents carry this action's key in
/// their own key via [`PchInput`], so a prefix header or include edit
/// invalidates exactly the PCH and its dependents.
///
/// # Errors
///
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) and
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `pch:<module>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn pch_action(config: &CompileConfig, unit: &PchUnit) -> CompileResult<PchAction> {
    let root = &config.root;
    let mut inputs = BTreeMap::new();
    for header in &unit.headers {
        let token = PathToken::new(header).map_err(|_| CompileError::DepPathOutside {
            path: header.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }
    let header_token =
        PathToken::new(&unit.prefix_header).map_err(|_| CompileError::DepPathOutside {
            path: unit.prefix_header.clone(),
        })?;
    let header_digest = digest_input(root, &header_token)?;
    inputs.insert(header_token, header_digest);

    let argv = clang_compile_argv(
        root,
        config.sdk_root.as_deref(),
        ClangCompilePlan {
            // The honest subset: C prefix headers. Objective-C++ PCH
            // dialects are a documented follow-up, not a silent skip.
            language: "c-header",
            source: &unit.prefix_header,
            output: &unit.out_pch,
            dep_file: &unit.dep_file,
            min_os: &unit.min_os,
            settings: &unit.settings,
            pch: None,
        },
    );
    let key_side = key_argv(&argv, &["-isysroot"]);
    let settings = base_settings(&unit.module_name, &unit.platform, &unit.min_os);
    let key = build_key(config, Domain::Clang, &key_side, inputs, settings)?;
    let id = ActionId::new(format!("pch:{}", unit.module_name)).expect("module ids are non-empty");
    Ok(PchAction {
        id,
        key,
        argv,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        out_path: PathBuf::from(&unit.out_pch),
        driver: Arc::clone(&config.driver),
    })
}

/// The key-side view of an executed argv: drops the value pairs of the
/// named flags. The SDK root sits outside the worktree root and cannot
/// enter a preimage (§5.2; the [`KeyRewriter`] rejects out-of-root absolute
/// paths), so `-sdk`/`-isysroot` pairs ride out of the KEY argv and SDK
/// identity is carried by the key's `sdk_fingerprint` — the same contract
/// the link stage applies to `-syslibroot`.
fn key_argv(argv: &[String], value_flags: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut skip = false;
    for element in argv {
        if skip {
            skip = false;
            continue;
        }
        if value_flags.contains(&element.as_str()) {
            skip = true;
            continue;
        }
        out.push(element.clone());
    }
    out
}

/// Builds one swift module compile action (HM-25). The key inputs are the
/// sorted digests of every module source (one batch/WMO invocation compiles
/// the whole module, so any source edit moves exactly the owning module's
/// key — A1); the argv comes from the settings-driven synthesis
/// ([`swift_compile_argv`], repo-relative, both prefix maps, the
/// fingerprint-scoped module-cache redirect) and the key argv drops the
/// `-sdk` pair (SDK identity rides the fingerprint).
///
/// # Errors
///
/// [`CompileError::SwiftSettingInvalid`] (`HBR-0612`) when a swift setting
/// carries a value outside its documented set;
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `swiftc:<module>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn swiftc_action(config: &CompileConfig, unit: &SwiftUnit) -> CompileResult<SwiftcAction> {
    let root = &config.root;
    let mut inputs = BTreeMap::new();
    for source in &unit.sources {
        let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
            path: source.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }

    let output_map_rel = format!("build/{}/output-file-map.json", unit.module_name);
    let interface_rel = format!(
        "build/{}/{}.swiftmodule",
        unit.module_name, unit.module_name
    );
    let map_content = output_file_map(&unit.module_name, &unit.sources, Some(&unit.module_name));

    let mut argv = swift_compile_argv(
        root,
        config.sdk_root.as_deref(),
        SwiftCompilePlan {
            module_name: &unit.module_name,
            sources: &unit.sources,
            min_os: &unit.min_os,
            settings: &unit.settings,
            toolchain_fingerprint: &config.toolchain_fingerprint,
            parse_as_library: unit.parse_as_library,
            num_threads: unit.num_threads,
        },
    )?;
    if let Some(map) = &unit.module_map {
        argv.push("-explicit-swift-module-map-file".to_owned());
        argv.push(map.clone());
    }
    for module in &unit.imported_modules {
        argv.push("-Xcc".to_owned());
        argv.push(format!(
            "-fmodule-file={module}=build/{module}/{module}.swiftmodule"
        ));
    }
    for source in &unit.sources {
        argv.push(source.clone());
    }

    let key_side = key_argv(&argv, &["-sdk"]);
    let key = build_key(
        config,
        Domain::Swiftc,
        &key_side,
        inputs,
        base_settings(&unit.module_name, &unit.platform, &unit.min_os),
    )?;
    let rewriter = KeyRewriter::new(root);
    let normalized = rewriter
        .rewrite_argv(&key_side)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let id =
        ActionId::new(format!("swiftc:{}", unit.module_name)).expect("module ids are non-empty");
    let objects: Vec<String> = unit
        .sources
        .iter()
        .map(|source| swift_object_path(&unit.module_name, source))
        .collect();
    Ok(SwiftcAction {
        id,
        key,
        argv,
        normalized,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        map_path: root.join(&output_map_rel),
        map_content,
        objects,
        interface: Some(interface_rel),
        driver: Arc::clone(&config.driver),
    })
}

/// The deterministic per-file object path, mirroring
/// [`crate::filemap::output_file_map`].
fn swift_object_path(module_name: &str, source: &str) -> String {
    let stem = source.trim_end_matches(".swift");
    format!("build/{module_name}/{stem}.o")
}

/// Builds the scan action for one module (HM-09 A1/A2): the key covers the
/// scanned sources; `run` parses the scanner JSON and stores its canonical
/// re-serialization.
///
/// # Errors
///
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `scan:<module>` id, which cannot
/// happen: the id prefix guarantees it is non-empty (an empty module name
/// still yields the non-empty id `scan:`).
pub fn scan_action(
    config: &CompileConfig,
    module_name: &str,
    sources: &[&str],
) -> CompileResult<ScanAction> {
    let root = &config.root;
    let mut inputs = BTreeMap::new();
    let mut argv = vec![
        "swift-frontend".to_owned(),
        "-frontend".to_owned(),
        "-scan-dependencies".to_owned(),
    ];
    for source in sources {
        let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
            path: source.to_string(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
        argv.push(root.join(source).display().to_string());
    }
    let key = build_key(
        config,
        Domain::Scan,
        &argv,
        inputs,
        BTreeMap::from([("module".to_owned(), module_name.to_owned())]),
    )?;
    let id = ActionId::new(format!("scan:{module_name}")).expect("module names are non-empty");
    Ok(ScanAction {
        id,
        key,
        argv,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        driver: Arc::clone(&config.driver),
    })
}

/// Builds the explicit-module actions for a parsed scan graph (HM-09 A2):
/// actions come back in wave order, each carrying its internal scan-graph
/// dependencies as [`Action::deps`] (external SDK modules are resolved by
/// the toolchain, never scheduled), and each embedding the direct
/// dependency keys in its own key so dependency changes propagate without
/// re-running anything.
///
/// # Errors
///
/// [`CompileError::ScanCycle`] (`HBR-0605`) when the graph has a cycle;
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects a `module:<name>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn swift_module_actions(
    config: &CompileConfig,
    graph: &ModuleScanGraph,
) -> CompileResult<Vec<SwiftModuleAction>> {
    let waves = graph.waves()?;
    let root = &config.root;
    let map_content = module_map_file(graph);
    let map_path_rel = "build/modules/module-map.json";

    let mut built: BTreeMap<String, SwiftModuleAction> = BTreeMap::new();
    let mut ordered = Vec::with_capacity(graph.len());
    for wave in &waves {
        for name in wave {
            let node = graph.get(name).expect("waves only reference graph modules");
            let mut inputs = BTreeMap::new();
            let mut argv = vec![
                "swiftc".to_owned(),
                "-emit-module".to_owned(),
                "-module-name".to_owned(),
                name.clone(),
                "-target".to_owned(),
                format!("{ARCH}-apple-macos{}", config.min_os),
            ];
            let mut deps = Vec::new();
            let mut dep_keys = BTreeMap::new();
            for dep in &node.depends_on {
                let Some(dep_action) = built.get(dep) else {
                    continue; // external (SDK) module: toolchain-resolved
                };
                argv.push("-Xcc".to_owned());
                argv.push(format!(
                    "-fmodule-file={dep}={}",
                    root.join(format!("build/{dep}/{dep}.swiftmodule"))
                        .display()
                ));
                deps.push(ActionId::new(format!("module:{dep}")).expect("module ids are valid"));
                dep_keys.insert(format!("dep:{dep}"), dep_action.key.to_string());
            }
            for source in &node.source_files {
                let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
                    path: source.clone(),
                })?;
                inputs.insert(token.clone(), digest_input(root, &token)?);
                argv.push(root.join(source).display().to_string());
            }
            let out_rel = format!("build/{name}/{name}.swiftmodule");
            argv.push("-explicit-swift-module-map-file".to_owned());
            argv.push(root.join(map_path_rel).display().to_string());
            argv.push("-o".to_owned());
            argv.push(root.join(&out_rel).display().to_string());

            let mut settings = base_settings(name, &config.platform, &config.min_os);
            settings.extend(dep_keys);
            let key = build_key(config, Domain::Module, &argv, inputs, settings)?;
            let id = ActionId::new(format!("module:{name}")).expect("module ids are valid");
            let action = SwiftModuleAction {
                id,
                key,
                argv,
                env_path: config.env_path.clone(),
                root: config.root.clone(),
                out_path: PathBuf::from(&out_rel),
                map_path: root.join(map_path_rel),
                map_content: map_content.clone(),
                deps,
                driver: Arc::clone(&config.driver),
            };
            built.insert(name.clone(), action);
            ordered.push(built.get(name).expect("just inserted").clone());
        }
    }
    Ok(ordered)
}

impl Action for ClangAction {
    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "clang", &self.root)?;
        let payload = read_output(&self.root, &self.out_path)?;
        Ok(ActionOutput { payload })
    }
}

impl Action for PchAction {
    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "clang", &self.root)?;
        let payload = read_output(&self.root, &self.out_path)?;
        Ok(ActionOutput { payload })
    }
}

impl Action for SwiftcAction {
    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        write_map(&self.map_path, &self.map_content)?;
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "swiftc", &self.root)?;
        // The module's products: every object plus the interface, read
        // back and bundled canonically (the CAS payload; the per-object
        // bytes survive cache hits for the link stage's digests).
        let mut product = ModuleProduct::new();
        let mut declared: Vec<&str> = self.objects.iter().map(String::as_str).collect();
        declared.extend(self.interface.iter().map(String::as_str));
        for path in declared {
            let bytes = read_output(&self.root, Path::new(path))?;
            product.push(path, bytes);
        }
        Ok(ActionOutput {
            payload: product.encode(),
        })
    }
}

impl Action for ScanAction {
    fn kind(&self) -> ActionKind {
        ActionKind::custom("scan")
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        let response = expect_ok(response, "swift-frontend", &self.root)?;
        let stdout = String::from_utf8(response.stdout).map_err(|e| {
            CompileError::ScanOutputInvalid {
                detail: format!("scanner stdout is not UTF-8: {e}"),
            }
            .diagnostic()
        })?;
        let graph = crate::parse_scan_dependencies(&stdout).map_err(|e| e.diagnostic())?;
        Ok(ActionOutput {
            payload: graph.to_payload().into_bytes(),
        })
    }
}

impl Action for SwiftModuleAction {
    fn kind(&self) -> ActionKind {
        ActionKind::custom("module")
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        write_map(&self.map_path, &self.map_content)?;
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "swiftc", &self.root)?;
        let payload = read_output(&self.root, &self.out_path)?;
        Ok(ActionOutput { payload })
    }
}

/// Writes a synthesized map file atomically (parents created first),
/// `HBR-0607` on failure.
fn write_map(path: &Path, content: &str) -> Result<(), Diagnostic> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CompileError::OutputInvalid {
                path: path.display().to_string(),
                detail: e.to_string(),
            }
            .diagnostic()
        })?;
    }
    write_atomic(path, content.as_bytes()).map_err(|e| {
        CompileError::OutputInvalid {
            path: path.display().to_string(),
            detail: e.to_string(),
        }
        .diagnostic()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A driver that records invocations and always exits 0 with no files.
    struct RecordingDriver(Mutex<Vec<Vec<String>>>);

    impl ToolDriver for RecordingDriver {
        fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            self.0.lock().expect("lock").push(req.argv.clone());
            Ok(ToolResponse::default())
        }
    }

    #[test]
    fn swiftc_action_carries_explicit_module_flags_when_configured() {
        let root = std::env::temp_dir().join(format!("hbr-compile-unit-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Sources/App")).expect("root");
        std::fs::write(root.join("Sources/App/main.swift"), b"let main = 1\n").expect("source");
        let config = CompileConfig {
            root: root.clone(),
            driver: Arc::new(RecordingDriver(Mutex::new(Vec::new()))),
            toolchain_fingerprint: "t".to_owned(),
            sdk_fingerprint: None,
            sdk_root: None,
            settings_stack: None,
            env_path: "/usr/bin:/bin".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
        };
        let action = swiftc_action(
            &config,
            &SwiftUnit {
                module_name: "App".to_owned(),
                sources: vec!["Sources/App/main.swift".to_owned()],
                module_map: Some("build/modules/module-map.json".to_owned()),
                imported_modules: vec!["Util".to_owned()],
                min_os: "13.0".to_owned(),
                platform: "macos".to_owned(),
                settings: BTreeMap::new(),
                parse_as_library: false,
                num_threads: None,
            },
        )
        .expect("unit builds");
        let windows: Vec<(&String, &String)> =
            action.argv().windows(2).map(|w| (&w[0], &w[1])).collect();
        assert!(
            windows
                .iter()
                .any(|(a, _b)| a.as_str() == "-explicit-swift-module-map-file")
        );
        let expected_file = "-fmodule-file=Util=build/Util/Util.swiftmodule".to_owned();
        assert!(
            windows
                .iter()
                .any(|(a, b)| a.as_str() == "-Xcc" && b.as_str() == expected_file)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
