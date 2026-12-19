//! The metal delegation (HM-76): Metal shader sources — compiled to
//! `.air` with `-MMD` depfiles and linked into `default.metallib` through
//! the [`ToolDriver`] seam, with header-precise invalidation.
//!
//! The documented model (the macOS T3 oracle recording validates the
//! shapes against the real tool): every shader plans a compile —
//! `metal -c -MMD -MF <depfile> … -o <abs .air> <abs input>` — and the
//! target plans one link over the compiled `.air` inputs straight to the
//! library (Xcode drives `metal` as the LLVM frontend for both steps; the
//! `metal-ar`/`metallib` three-step archive route is not what the build
//! runs). The MTL_* settings mapping is the [`MetalCompileOptions`] fields:
//! `MTL_LANGUAGE_VERSION` → `-std=`, `MTL_ENABLE_DEBUG_INFO` →
//! `-gline-tables-only` / `-g`, `MTL_FAST_MATH` → `-ffast-math`,
//! `MTL_PREPROCESSOR_DEFINITIONS` → `-Dk=v`, `MTL_HEADER_SEARCH_PATHS` →
//! `-I`, and the Core Image flag mapping `-fcikernel` (compile) /
//! `-cikernel` (link) — FENCE: no Core Image kernels beyond the flag
//! mapping.
//!
//! Header-precise invalidation rides the depfiles (A1): the compile writes
//! a `.d` next to its `.air` intermediate, the
//! [`hbr_compile::normalize_depfile`] §6.2 normalization turns it into
//! repo-relative header tokens, and the next consult keys each shader on
//! its shader digest plus its discovered header digests — so editing one
//! header re-runs only the shaders that include it (the first consult
//! after a fresh output keys on the shader alone; the discovered inputs
//! enter the key once a depfile exists, the same one-warm-up-miss
//! convention the clang consult uses in hbr-compile).
//!
//! On a host without the Metal toolchain component the action fails with
//! the typed `HBR-1327` diagnostic naming the macOS / remote-execution
//! requirement and the component install (A2's build half, A4) — never a
//! silent skip. The doctor half of A2 is the `hbr-toolchain` `metal` check
//! (ADR-0025).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use hbr_cas::{ActionKey, CasStore, Digest, Domain, KeyBuilder, ManifestEntry};
use hbr_compile::normalize_depfile;
use hbr_fs::PathToken;
use hbr_toolchain::{EnvPolicy, ToolDriver, ToolRequest};

use crate::action::{entry_mode, walk_all};
use crate::error::{ResourceError, ResourceResult};

/// The delegated tool this row wires (`metal`).
pub const METAL_TOOL: &str = "metal";

/// The library name `SwiftPM` metal resources produce in the resource
/// bundle (A3, Apple `TN3133`: `SwiftPM` compiles the Metal source to a
/// `.metallib` and stores it in the target's resource bundle).
pub const METAL_DEFAULT_LIB: &str = "default.metallib";

/// The out_dir-relative intermediate root where shader compiles land
/// before the link materializes the library at the bundle path (the
/// `.air` files and their `.d` depfiles are the intermediates; the library
/// is the observable output).
pub const METAL_INTERMEDIATE_DIR: &str = ".metal";

/// The `MTL_ENABLE_DEBUG_INFO` mapping (A1): `YES` compiles with line
/// tables only, `WITH_SOURCE`/`INCLUDE_SOURCE` with full source debug
/// info, `NO` with none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetalDebugInfo {
    /// No debug info (the default; `MTL_ENABLE_DEBUG_INFO=NO`).
    #[default]
    None,
    /// Line tables only (`-gline-tables-only`).
    LineTablesOnly,
    /// Full source debug info (`-g`).
    Source,
}

impl MetalDebugInfo {
    /// The compile flag the setting maps to, if any.
    #[must_use]
    pub const fn flag(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::LineTablesOnly => Some("-gline-tables-only"),
            Self::Source => Some("-g"),
        }
    }

    /// Maps an `MTL_ENABLE_DEBUG_INFO` build-setting value (A1). An
    /// unknown value refuses — fail closed, never a silent `NO`.
    ///
    /// # Errors
    ///
    /// [`ResourceError::MetalPlanInvalid`] on an unknown value.
    pub fn from_setting(value: &str) -> ResourceResult<Self> {
        match value {
            "NO" => Ok(Self::None),
            "YES" => Ok(Self::LineTablesOnly),
            "WITH_SOURCE" | "INCLUDE_SOURCE" => Ok(Self::Source),
            other => Err(ResourceError::MetalPlanInvalid {
                input: format!("MTL_ENABLE_DEBUG_INFO={other}"),
                detail: "unknown debug-info setting (expected NO, YES, WITH_SOURCE or \
                         INCLUDE_SOURCE)"
                    .to_owned(),
            }),
        }
    }
}

/// The Metal compile options: everything that shapes the invocations or
/// the cache identity — the MTL_* settings mapping (A1). There is
/// deliberately no field for a path root, wall-clock or identity — the
/// fingerprint is the caller's probed metal identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetalCompileOptions {
    /// The metal fingerprint (the probed tool identity; the key's tool
    /// half). Never a path, never a wall-clock.
    pub metal_fingerprint: String,
    /// The Metal language version (`MTL_LANGUAGE_VERSION`, e.g.
    /// `metal3.1`), compiled as `-std=<value>`.
    pub language_version: Option<String>,
    /// Fast math (`MTL_FAST_MATH=YES`), compiled as `-ffast-math`.
    pub fast_math: bool,
    /// The debug-info level (`MTL_ENABLE_DEBUG_INFO`).
    pub debug_info: MetalDebugInfo,
    /// The preprocessor definitions (`MTL_PREPROCESSOR_DEFINITIONS`),
    /// compiled as sorted `-D<key>=<value>` flags.
    pub defines: BTreeMap<String, String>,
    /// The header search paths (`MTL_HEADER_SEARCH_PATHS`), compiled as
    /// `-I<path>` in the given order.
    pub header_search_paths: Vec<String>,
    /// The Core Image flag mapping (`-fcikernel` at compile, `-cikernel`
    /// at link). FENCE: the mapping only — no kernel support beyond it.
    pub core_image: bool,
    /// The SDK root the §6 env whitelist carries (`SDKROOT`), when probed.
    pub sdk_root: Option<String>,
    /// The developer dir the §6 env whitelist carries (`DEVELOPER_DIR`),
    /// when probed.
    pub developer_dir: Option<String>,
    /// The bundle-relative library output token the link writes
    /// (`default.metallib` for the `SwiftPM` resource bundle, A3).
    pub lib_output: String,
    /// The whole-run wall-clock budget per tool invocation.
    pub timeout: Duration,
}

impl MetalCompileOptions {
    /// Builds and validates the options (`HBR-1326` guards): the
    /// fingerprint non-empty, an optional language version non-empty, no
    /// empty define keys or header paths.
    ///
    /// # Errors
    ///
    /// [`ResourceError::MetalPlanInvalid`] when a field is malformed.
    pub fn new(metal_fingerprint: impl Into<String>) -> ResourceResult<Self> {
        let options = Self {
            metal_fingerprint: metal_fingerprint.into(),
            language_version: None,
            fast_math: false,
            debug_info: MetalDebugInfo::None,
            defines: BTreeMap::new(),
            header_search_paths: Vec::new(),
            core_image: false,
            sdk_root: None,
            developer_dir: None,
            lib_output: METAL_DEFAULT_LIB.to_owned(),
            timeout: Duration::from_secs(600),
        };
        options.validate()?;
        Ok(options)
    }

    /// Sets the Metal language version (`-std=`).
    #[must_use]
    pub fn with_language_version(mut self, version: impl Into<String>) -> Self {
        self.language_version = Some(version.into());
        self
    }

    /// Enables fast math (`-ffast-math`).
    #[must_use]
    pub fn with_fast_math(mut self) -> Self {
        self.fast_math = true;
        self
    }

    /// Sets the debug-info level.
    #[must_use]
    pub fn with_debug_info(mut self, debug_info: MetalDebugInfo) -> Self {
        self.debug_info = debug_info;
        self
    }

    /// Adds one preprocessor definition (`-D<key>=<value>`).
    #[must_use]
    pub fn with_define(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.defines.insert(key.into(), value.into());
        self
    }

    /// Appends one header search path (`-I<path>`).
    #[must_use]
    pub fn with_header_search_path(mut self, path: impl Into<String>) -> Self {
        self.header_search_paths.push(path.into());
        self
    }

    /// Enables the Core Image flag mapping (`-fcikernel` / `-cikernel`).
    #[must_use]
    pub fn with_core_image(mut self) -> Self {
        self.core_image = true;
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

    /// Sets the bundle-relative library output token (defaults to
    /// [`METAL_DEFAULT_LIB`]).
    #[must_use]
    pub fn with_lib_output(mut self, token: impl Into<String>) -> Self {
        self.lib_output = token.into();
        self
    }

    /// Sets the per-invocation wall-clock budget.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Validates the options (`HBR-1326` guards). Re-checked before every
    /// consult, so builder-set fields fail closed too.
    ///
    /// # Errors
    ///
    /// [`ResourceError::MetalPlanInvalid`] naming the offending field.
    pub fn validate(&self) -> ResourceResult<()> {
        if self.metal_fingerprint.is_empty() {
            return Err(ResourceError::MetalPlanInvalid {
                input: "metal_fingerprint".to_owned(),
                detail: "the metal fingerprint is empty; probe the toolchain and feed the \
                         fingerprint the consult keys on"
                    .to_owned(),
            });
        }
        if let Some(version) = &self.language_version
            && version.is_empty()
        {
            return Err(ResourceError::MetalPlanInvalid {
                input: "language_version".to_owned(),
                detail: "the Metal language version is empty (expected e.g. metal3.1)".to_owned(),
            });
        }
        for key in self.defines.keys() {
            if key.is_empty() {
                return Err(ResourceError::MetalPlanInvalid {
                    input: "defines".to_owned(),
                    detail: "a preprocessor definition carries an empty key".to_owned(),
                });
            }
        }
        if self.header_search_paths.iter().any(String::is_empty) {
            return Err(ResourceError::MetalPlanInvalid {
                input: "header_search_paths".to_owned(),
                detail: "a header search path is empty".to_owned(),
            });
        }
        if self.lib_output.is_empty() {
            return Err(ResourceError::MetalPlanInvalid {
                input: "lib_output".to_owned(),
                detail: "the library output token is empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// The MTL_* settings flags one consult's invocations carry, in the fixed
/// order the golden pins: `-std=`, the debug-info flag, `-ffast-math`, the
/// sorted `-D` definitions, the `-I` paths. The link carries the same
/// flags minus the definitions and includes (a link consumes `.air`, not
/// source).
///
/// The mapping is part of the documented argv shape the golden pins; the
/// macOS T3 oracle recording is its validation against the real tool
/// (unverified on the Linux session host, ADR-0025).
#[must_use]
pub fn mtl_settings_flags(options: &MetalCompileOptions, link: bool) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(version) = &options.language_version {
        flags.push(format!("-std={version}"));
    }
    if let Some(flag) = options.debug_info.flag() {
        flags.push(flag.to_owned());
    }
    if options.fast_math {
        flags.push("-ffast-math".to_owned());
    }
    if link {
        if options.core_image {
            flags.push("-cikernel".to_owned());
        }
        return flags;
    }
    for (key, value) in &options.defines {
        if value.is_empty() {
            flags.push(format!("-D{key}"));
        } else {
            flags.push(format!("-D{key}={value}"));
        }
    }
    for path in &options.header_search_paths {
        flags.push(format!("-I{path}"));
    }
    if options.core_image {
        flags.push("-fcikernel".to_owned());
    }
    flags
}

/// The documented metal compile argv (A1, golden-pinned by
/// `tests/goldens/hm76_metal_argv_v1.txt`): the tool, `-c` (compile only),
/// `-MMD` (the depfile the header invalidation keys on) with `-MF` pinning
/// its destination, the MTL_* settings flags, the `-o` output and the
/// input — in that fixed order. `input`, `compile_output` and `depfile`
/// are display paths (the golden pins the relative-token form; the planner
/// passes the real paths).
#[must_use]
pub fn metal_compile_argv(
    input: &str,
    compile_output: &str,
    depfile: &str,
    options: &MetalCompileOptions,
) -> Vec<String> {
    let mut argv = vec![
        METAL_TOOL.to_owned(),
        "-c".to_owned(),
        "-MMD".to_owned(),
        "-MF".to_owned(),
        depfile.to_owned(),
    ];
    argv.extend(mtl_settings_flags(options, false));
    argv.push("-o".to_owned());
    argv.push(compile_output.to_owned());
    argv.push(input.to_owned());
    argv
}

/// The documented metal link argv (A1, golden-pinned in the same golden):
/// the tool, the MTL_* settings flags (definitions and includes ride the
/// compile only), the Core Image `-cikernel` mapping when enabled, the
/// `-o` library output and the compiled `.air` inputs — in input order.
#[must_use]
pub fn metal_link_argv(
    compiled: &[String],
    lib_output: &str,
    options: &MetalCompileOptions,
) -> Vec<String> {
    let mut argv = vec![METAL_TOOL.to_owned()];
    argv.extend(mtl_settings_flags(options, true));
    argv.push("-o".to_owned());
    argv.push(lib_output.to_owned());
    argv.extend(compiled.iter().cloned());
    argv
}

/// The compiled-intermediate and depfile tokens of one shader input: the
/// `.air` and `.d` land under the `.metal` intermediate root mirroring the
/// input's own directory.
fn intermediate_relative(input_token: &str) -> ResourceResult<(String, String)> {
    let path = Path::new(input_token);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| ResourceError::MetalPlanInvalid {
            input: input_token.to_owned(),
            detail: "the input carries no file stem".to_owned(),
        })?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| ResourceError::MetalPlanInvalid {
            input: input_token.to_owned(),
            detail: "the input carries no extension".to_owned(),
        })?;
    if extension != "metal" {
        return Err(ResourceError::MetalPlanInvalid {
            input: input_token.to_owned(),
            detail: format!("only .metal inputs are plannable, not .{extension}"),
        });
    }
    let dir = path
        .parent()
        .map_or_else(String::new, |parent| format!("{}/", parent.display()));
    let air = format!("{METAL_INTERMEDIATE_DIR}/{dir}{stem}.air");
    let depfile = format!("{METAL_INTERMEDIATE_DIR}/{dir}{stem}.d");
    Ok((air, depfile))
}

/// The kind of one planned action: a per-shader compile or the target's
/// one link over the compiled `.air` inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetalActionKind {
    /// The per-shader compile (`-c`).
    Compile,
    /// The target link over the compiled inputs.
    Link,
}

/// One planned action: the inputs it belongs to, its kind, the exact argv
/// the wrapper drives, the output token (relative to the output root), the
/// compile's `.air` intermediate (the link's consumed inputs, for a link
/// action) and the depfile destination (a compile writes it; the link
/// carries none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetalAction {
    /// The shader tokens this action belongs to (one for a compile, the
    /// full sorted set for the link).
    pub inputs: Vec<String>,
    /// The action kind.
    pub kind: MetalActionKind,
    /// The exact argv the wrapper drives (absolute paths at plan time).
    pub argv: Vec<String>,
    /// The output token, relative to the output root (the `.air`
    /// intermediate for a compile, the library for the link).
    pub output: String,
    /// The compiled inputs the link consumes, relative to the output root
    /// (empty for a compile action, whose own output IS the intermediate).
    pub compiled: Vec<String>,
    /// The depfile destination, relative to the output root (a compile
    /// writes it; the link carries none).
    pub depfile: String,
}

/// Plans the per-shader compiles and the target's one link (A1): every
/// input must exist under the root and be a `.metal` file; the link
/// writes the options' [`MetalCompileOptions::lib_output`] token at the
/// bundle root (`default.metallib` for the `SwiftPM` resource bundle,
/// A3). Refusals happen before any invocation (`HBR-1326`).
///
/// # Errors
///
/// [`ResourceError::MetalPlanInvalid`] when an input is unplannable
/// (unknown extension, missing file) or the options are malformed.
pub fn metal_actions(
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &MetalCompileOptions,
) -> ResourceResult<Vec<MetalAction>> {
    options.validate()?;
    let mut actions = Vec::with_capacity(inputs.len() + 1);
    let mut compiled = Vec::with_capacity(inputs.len());
    for input in inputs {
        let (air, depfile) = intermediate_relative(input)?;
        let input_path = root.join(input);
        if !input_path.is_file() {
            return Err(ResourceError::MetalPlanInvalid {
                input: input.clone(),
                detail: "the input is not a file under the root".to_owned(),
            });
        }
        let compile_out = Path::new(out_dir).join(&air).display().to_string();
        let depfile_out = Path::new(out_dir).join(&depfile).display().to_string();
        let argv = metal_compile_argv(
            &input_path.display().to_string(),
            &compile_out,
            &depfile_out,
            options,
        );
        actions.push(MetalAction {
            inputs: vec![input.clone()],
            kind: MetalActionKind::Compile,
            argv,
            output: air.clone(),
            compiled: Vec::new(),
            depfile,
        });
        compiled.push(air);
    }
    let link_out = Path::new(out_dir)
        .join(&options.lib_output)
        .display()
        .to_string();
    let link_argv = metal_link_argv(
        &compiled
            .iter()
            .map(|air| Path::new(out_dir).join(air).display().to_string())
            .collect::<Vec<_>>(),
        &link_out,
        options,
    );
    actions.push(MetalAction {
        inputs: inputs.to_vec(),
        kind: MetalActionKind::Link,
        argv: link_argv,
        output: options.lib_output.clone(),
        compiled,
        depfile: String::new(),
    });
    Ok(actions)
}

/// One metal consult's outputs: the final files (the library, relative to
/// the output root — the `.air`/`.d` intermediates stay out of the list),
/// the tree digest over the whole output tree and the per-shader header
/// sets the depfiles carry (A1's invalidation evidence, sorted and
/// deduplicated by the §6.2 normalization).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetalOutput {
    /// The output root.
    pub out_dir: PathBuf,
    /// The final files, relative to `out_dir`, sorted.
    pub files: Vec<String>,
    /// The digest over the output tree.
    pub tree_digest: Digest,
    /// Each shader's discovered header tokens (repo-relative, from its
    /// depfile), in input order. A shader whose depfile is absent carries
    /// an empty set.
    pub headers: BTreeMap<String, Vec<String>>,
}

/// One cached metal consult (all families: per-shader compiles plus the
/// link).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedMetal {
    /// The consult's outputs (compiled on misses, replayed on hits).
    pub output: MetalOutput,
    /// The state keys the consult ran under, in family order (compiles in
    /// input order, then the link).
    pub keys: Vec<ActionKey>,
    /// Whether EVERY family hit the cache.
    pub hit: bool,
}

/// Reads and normalizes one compile's depfile into its discovered header
/// tokens (A1): the `.d` the compile wrote under the output root feeds the
/// next consult's key. Normalization rides the §6.2 rule with the
/// workspace root as the token root (the compile runs with the workspace
/// as its cwd, so the depfile's paths are root-relative or absolute under
/// it). The shader's own source token is filtered out — a `.d` names the
/// source among its dependencies, and the source rides the key as the
/// family's primary input. An absent depfile (a fresh output) carries no
/// discovered inputs; an unparsable one refuses typed (`HBR-1328`) —
/// header-precise invalidation on an unparsed depfile would silently
/// over-invalidate or under-invalidate.
///
/// # Errors
///
/// [`ResourceError::MetalDepfileInvalid`] when the depfile is unreadable
/// or not the documented GCC subset.
fn discovered_headers(
    root: &Path,
    out_dir: &Path,
    depfile: &str,
    input: &str,
) -> ResourceResult<Vec<String>> {
    let path = out_dir.join(depfile);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text =
        std::fs::read_to_string(&path).map_err(|error| ResourceError::MetalDepfileInvalid {
            path: depfile.to_owned(),
            detail: error.to_string(),
        })?;
    let tokens =
        normalize_depfile(&text, root).map_err(|error| ResourceError::MetalDepfileInvalid {
            path: depfile.to_owned(),
            detail: error.to_string(),
        })?;
    Ok(tokens
        .iter()
        .map(|token| token.as_str().to_owned())
        .filter(|token| token != input)
        .collect())
}

/// Builds one family's state key (`Domain::Resource`): the input digests
/// (the shader and its discovered headers, A1) as typed inputs, the metal
/// fingerprint, the action kind and the MTL_* settings stamp as settings.
/// `inputs` are read under `root` (the workspace-relative shaders and
/// headers); `key_inputs` are read under `key_root` (the link's compiled
/// `.air` intermediates live under the output root). No root, wall-clock,
/// env or identity enters the preimage (R0).
///
/// # Errors
///
/// [`ResourceError::MetalToolRunFailed`] when an input is unreadable;
/// [`ResourceError::KeyInvalid`] when a digest does not parse.
fn family_state_key(
    key_root: &Path,
    inputs: &[String],
    options: &MetalCompileOptions,
    kind: &str,
) -> ResourceResult<ActionKey> {
    let digest_of = |token: &str| -> ResourceResult<(PathToken, Digest)> {
        let bytes = std::fs::read(key_root.join(token)).map_err(|error| {
            ResourceError::MetalToolRunFailed {
                detail: format!("the consult input is unreadable: {token}: {error}"),
            }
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
    // The discovered headers ride the key as typed inputs (A1: editing one
    // header changes exactly the families that include it); the BTreeSet
    // dedupes a header a shader includes twice.
    let mut seen = BTreeSet::new();
    for input in inputs {
        if !seen.insert(input.clone()) {
            continue;
        }
        let (token, digest) = digest_of(input)?;
        builder = builder.input(token, digest);
    }
    builder = builder.setting("engine:metal", options.metal_fingerprint.clone());
    builder = builder.setting("kind", kind.to_owned());
    if let Some(version) = &options.language_version {
        builder = builder.setting("std", version.clone());
    }
    builder = builder.setting(
        "debug",
        options.debug_info.flag().unwrap_or("none").to_owned(),
    );
    if options.fast_math {
        builder = builder.setting("fast-math", "true".to_owned());
    }
    if !options.defines.is_empty() {
        let defines = options
            .defines
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(";");
        builder = builder.setting("defines", defines);
    }
    if !options.header_search_paths.is_empty() {
        builder = builder.setting("includes", options.header_search_paths.join(";"));
    }
    if options.core_image {
        builder = builder.setting("core-image", "true".to_owned());
    }
    Ok(ActionKey::of(&builder.build()))
}

/// One family's manifest: the family's own output paths (a compile's
/// `.air` intermediate and its depfile, the link's library) as manifest
/// entries, blobs stored in `store`.
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] when a read fails;
/// [`ResourceError::CacheUnusable`] when a blob put fails.
fn family_manifest(
    out_dir: &Path,
    family: &MetalAction,
    store: &CasStore,
) -> ResourceResult<hbr_cas::OutputManifest> {
    let mut manifest = hbr_cas::OutputManifest::new();
    let mut paths = BTreeSet::new();
    paths.insert(family.output.clone());
    if !family.depfile.is_empty() {
        paths.insert(family.depfile.clone());
    }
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

/// Drives one planned action through the seam, mapping the refusal into
/// the typed shapes (A2's build half, A4).
///
/// # Errors
///
/// [`ResourceError::MetalToolUnavailable`] when the host has no metal tool
/// (`HBR-1006` from the seam, A4 — the missing Metal toolchain component
/// surfaces here exactly as the doctor's `metal` check does);
/// [`ResourceError::MetalToolRunFailed`] on a non-zero exit or the driver
/// refusing the request.
fn run_action(
    driver: &dyn ToolDriver,
    action: &MetalAction,
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    options: &MetalCompileOptions,
) -> ResourceResult<()> {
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
        "metal",
    )
    .with_env(policy.scrub())
    .with_timeout(options.timeout);
    let response = driver.run(&request).map_err(|diagnostic| {
        if diagnostic.code().raw() == hbr_diag::codes::EXEC_SPAWN {
            ResourceError::MetalToolUnavailable {
                tool: METAL_TOOL.to_owned(),
                detail: diagnostic.message().to_owned(),
            }
        } else {
            ResourceError::MetalToolRunFailed {
                detail: format!(
                    "the ToolDriver seam refused the invocation: {}",
                    diagnostic.message()
                ),
            }
        }
    })?;
    if response.exit != 0 {
        return Err(ResourceError::MetalToolRunFailed {
            detail: format!(
                "metal exited {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    Ok(())
}

/// Walks and digests the produced output tree: the finals (everything
/// outside the `.metal` intermediate root) are the observable file list;
/// the digest covers the whole tree. The per-shader header sets come from
/// the depfiles (A1).
///
/// # Errors
///
/// [`ResourceError::OutputWriteFailed`] on the tree walk;
/// [`ResourceError::MetalDepfileInvalid`] on an unparsable depfile.
fn metal_output_shape(
    root: &Path,
    out_dir: &Path,
    actions: &[MetalAction],
) -> ResourceResult<OutputShape> {
    let mut all = if out_dir.is_dir() {
        walk_all(out_dir)?
    } else {
        Vec::new()
    };
    all.sort();
    let files: Vec<String> = all
        .iter()
        .filter(|file| !Path::new(file).starts_with(METAL_INTERMEDIATE_DIR))
        .cloned()
        .collect();
    let manifest = crate::action::tree_manifest(out_dir, None)?;
    let mut headers = BTreeMap::new();
    for action in actions {
        if action.kind != MetalActionKind::Compile {
            continue;
        }
        let input = action
            .inputs
            .first()
            .expect("a compile action carries one input");
        headers.insert(
            input.clone(),
            discovered_headers(root, out_dir, &action.depfile, input)?,
        );
    }
    Ok(OutputShape {
        files,
        tree_digest: manifest.tree_digest(),
        headers,
    })
}

/// The output-tree shape the compile and the replay both produce.
struct OutputShape {
    files: Vec<String>,
    tree_digest: Digest,
    headers: BTreeMap<String, Vec<String>>,
}

/// Compiles and links the inputs through the [`ToolDriver`] seam (A1): the
/// per-shader compiles run as planned, the link materializes the library,
/// and the produced tree is digested (the library listed, the `.air`/`.d`
/// intermediates covered by the digest only). The per-shader header sets
/// ride the output (A1's invalidation evidence).
///
/// # Errors
///
/// [`ResourceError::MetalPlanInvalid`] on an unplannable input;
/// [`ResourceError::MetalToolUnavailable`] on a host without the Metal
/// toolchain component (A2's build half, A4);
/// [`ResourceError::MetalToolRunFailed`] on the other run refusals;
/// [`ResourceError::OutputWriteFailed`] when the output walk fails.
pub fn compile_metal_shaders(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &MetalCompileOptions,
    raw_env: &BTreeMap<String, String>,
) -> ResourceResult<MetalOutput> {
    options.validate()?;
    let actions = metal_actions(root, inputs, out_dir, options)?;
    for action in &actions {
        run_action(driver, action, root, raw_env, options)?;
    }
    let shape = metal_output_shape(root, out_dir, &actions)?;
    Ok(MetalOutput {
        out_dir: out_dir.to_path_buf(),
        files: shape.files,
        tree_digest: shape.tree_digest,
        headers: shape.headers,
    })
}

/// Runs the metal compile as the per-family cached action consult (A1):
/// every shader's compile consults its own state key — the shader digest
/// plus its discovered header digests — and the link consults the compiled
/// `.air` digests. A hit replays the family manifest without invoking the
/// tool; a miss runs the family's actions and stores its manifest.
/// Editing one header re-runs only the shaders that include it (and the
/// link, whose `.air` inputs changed). The first consult after a fresh
/// output keys on the shader alone — the discovered inputs enter the key
/// once a depfile exists, the same one-warm-up-miss convention the clang
/// consult uses in hbr-compile. The pre-plan validation runs before any
/// consult.
///
/// # Errors
///
/// [`ResourceError::MetalPlanInvalid`] on an unplannable input;
/// [`ResourceError::MetalDepfileInvalid`] on an unparsable depfile;
/// [`ResourceError::KeyInvalid`] for a bad digest;
/// [`ResourceError::CacheUnusable`] when a store/blob/manifest read or
/// write fails; [`compile_metal_shaders`]'s run refusals on a miss.
///
/// # Panics
///
/// Never in practice: the panicking paths are the planner's own
/// invariants (every compile action carries exactly one input), which the
/// planner constructs by construction.
pub fn compile_metal_shaders_cached(
    driver: &dyn ToolDriver,
    root: &Path,
    inputs: &[String],
    out_dir: &Path,
    options: &MetalCompileOptions,
    raw_env: &BTreeMap<String, String>,
    handles: &crate::assets::ResourceCache<'_>,
) -> ResourceResult<CachedMetal> {
    options.validate()?;
    let actions = metal_actions(root, inputs, out_dir, options)?;
    let mut keys = Vec::with_capacity(actions.len());
    let mut all_hit = true;
    // The compile families first: one state key per shader, seeded with
    // the headers its existing depfile discovers (the discovered headers
    // ride the key as its inputs, after the shader itself).
    let compile_actions: Vec<&MetalAction> = actions
        .iter()
        .filter(|action| action.kind == MetalActionKind::Compile)
        .collect();
    let mut key_inputs: Vec<Vec<String>> = Vec::with_capacity(compile_actions.len());
    for action in &compile_actions {
        let input = action
            .inputs
            .first()
            .expect("a compile action carries one input");
        let mut inputs = vec![input.clone()];
        inputs.extend(discovered_headers(root, out_dir, &action.depfile, input)?);
        key_inputs.push(inputs);
    }
    for (action, inputs) in compile_actions.iter().zip(&key_inputs) {
        let key = family_state_key(root, inputs, options, "compile")?;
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
    // The link family last: the compiled `.air` intermediates are its
    // inputs, read under the output root.
    let link = actions
        .iter()
        .find(|action| action.kind == MetalActionKind::Link)
        .expect("the plan always carries the link");
    let link_key = family_state_key(out_dir, &link.compiled, options, "link")?;
    keys.push(link_key.clone());
    let stored = match handles.cache.get(&link_key) {
        Ok(Some(manifest)) => Some(manifest),
        Ok(None) | Err(_) => None,
    };
    if let Some(manifest) = stored {
        manifest
            .replay(handles.store, out_dir)
            .map_err(|error| ResourceError::CacheUnusable {
                detail: error.to_string(),
            })?;
    } else {
        all_hit = false;
        run_action(driver, link, root, raw_env, options)?;
        let manifest = family_manifest(out_dir, link, handles.store)?;
        handles
            .cache
            .put(&link_key, &manifest)
            .map_err(|error| ResourceError::CacheUnusable {
                detail: error.to_string(),
            })?;
    }
    let shape = metal_output_shape(root, out_dir, &actions)?;
    Ok(CachedMetal {
        output: MetalOutput {
            out_dir: out_dir.to_path_buf(),
            files: shape.files,
            tree_digest: shape.tree_digest,
            headers: shape.headers,
        },
        keys,
        hit: all_hit,
    })
}
