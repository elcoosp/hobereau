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

use crate::clang::{
    ARCH, ClangCompilePlan, clang_compile_argv, preincludes_resource_accessor, source_language,
};
use crate::diagnostics::parse_tool_diagnostics;
use crate::error::{CompileError, CompileResult};
use crate::filemap::module_map_file;
use crate::scan::{ModuleScanGraph, ModuleScanNode, ScanModuleKind};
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
    /// The probed SDK (HM-17 `Sdk::open`): when present, SDK-external
    /// modules of the scan graph resolve through it (HM-42 slice 2, the
    /// `@sdk` seam) — a recorded interface inside the SDK root rides the
    /// importers' argv, keyed by the SDK fingerprint.
    pub sdk: Option<Arc<hbr_toolchain::Sdk>>,
    /// The composed settings stack for the target wiring: when `Some`,
    /// `target_compile_actions` expands the known C settings through it;
    /// when `None`, the target's own settings layer is the stack (callers
    /// without a project compose via `hbr_model::target_settings_stack`).
    pub settings_stack: Option<hbr_model::SettingsStack>,
    /// The toolchain-provided plugin executables discovered through the
    /// toolchain model (HM-44 A4): every swift compile loads them through
    /// `-external-plugin-path`; their absolute toolchain paths ride out of
    /// the key side and their identity rides the toolchain fingerprint.
    pub toolchain_plugins: Vec<crate::macros::ToolchainPlugin>,
    /// The link backend the plan selected (`[link].backend`, HM-45 A3):
    /// the flags catalog's LTO decision consumes it — a requested
    /// `LLVM_LTO` level under peregrine (or the ambiguous `auto` policy)
    /// refuses `HBR-0622` at plan time.
    pub link_backend: crate::flags::LinkBackend,
    /// The probed toolchain dir (`ToolchainLayout.toolchain_dir`, HM-45
    /// A4): the sanitizer runtime libraries resolve through its clang
    /// resource directory; `None` refuses sanitizer builds honestly
    /// (`HBR-0623`) instead of planning an unembeddable runtime.
    pub toolchain_dir: Option<std::path::PathBuf>,
    /// The `compile.swift.incremental` policy (`driver | primary-files`,
    /// HM-46; `Off` = the key absent): delegate mode plans `-incremental`
    /// with a hermetic state dir and captures the per-source `.swiftdeps`
    /// state into the CAS payload; `primary-files` refuses `HBR-0624`
    /// (ADR-0020).
    pub swift_incremental: crate::incremental::SwiftIncremental,
    /// The constructed minimal `PATH` passed through the §6 scrubber.
    pub env_path: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The destination the compile plans for (HM-67): when present, the
    /// clang/swift argv `-target` derives from the destination (platform
    /// os + environment suffix + min OS) instead of the legacy macOS
    /// stem. `None` keeps the phase-1 macOS argv byte-for-byte.
    pub destination: Option<hbr_model::Destination>,
    /// The arch the compile plans for (HM-67, the simulator arm64 and
    /// `x86_64` slices): `None` lowers the phase-1 `arm64` constant.
    pub arch: Option<hbr_model::Arch>,
    /// The platform build-dir prefix (HM-71 A2): when `Some`, the
    /// module output dir becomes `build/<prefix>/<target>` instead of
    /// `build/<target>` — the multi-platform planner sets it to the
    /// canonical platform name so no two platforms' outputs collide.
    /// `None` keeps the phase-1 `build/<target>` layout byte-for-byte.
    pub build_dir_prefix: Option<String>,
    /// The whole-package swift-module closure of the unit's target
    /// (HM-25 A1's search-path half): the dependency-closed module names
    /// whose `build/<module>` dirs join the `-I` search path after the
    /// direct deps, so a dependent module's `.swiftmodule` resolves
    /// through swiftc's module search (the corpus's dependent-module
    /// hole: a two-level import never compiled because only the direct
    /// dep was searchable). Sorted, self-free; empty for phase-1
    /// single-module plans.
    pub swift_module_closure: Vec<String>,
    /// The swiftc driver's parallel job count (`-j`), from the scheduler's
    /// `build.jobs`; `0` leaves the driver default.
    pub jobs: usize,
}

impl CompileConfig {
    /// Sets the destination (HM-67) — the builder the destination-aware
    /// callers compose.
    #[must_use]
    pub fn destination(mut self, destination: Option<hbr_model::Destination>) -> Self {
        self.destination = destination;
        self
    }

    /// Sets the arch (HM-67) — the builder the per-slice callers compose.
    #[must_use]
    pub fn arch(mut self, arch: Option<hbr_model::Arch>) -> Self {
        self.arch = arch;
        self
    }

    /// Sets the platform build-dir prefix (HM-71 A2) — the builder the
    /// multi-platform planner composes.
    #[must_use]
    pub fn build_dir_prefix(mut self, prefix: Option<String>) -> Self {
        self.build_dir_prefix = prefix;
        self
    }

    /// Sets the canonical platform name (the builder the
    /// destination-aware callers compose).
    #[must_use]
    pub fn platform(mut self, platform: impl Into<String>) -> Self {
        self.platform = platform.into();
        self
    }

    /// Sets the minimum deployment OS (the builder the destination-aware
    /// callers compose).
    #[must_use]
    pub fn min_os(mut self, min_os: impl Into<String>) -> Self {
        self.min_os = min_os.into();
        self
    }

    /// The deployment triple the argv synthesizes for `min_os` (HM-67
    /// A1): the destination-driven derivation
    /// (`hbr_model::Destination::triple`) when a destination rides the
    /// config, the legacy `{arch}-apple-macos{min_os}` stem otherwise —
    /// which is exactly the macOS-device derivation, so both paths agree
    /// on macOS.
    #[must_use]
    pub fn triple_for(&self, min_os: &str) -> String {
        let arch = self.arch.unwrap_or(hbr_model::Arch::Arm64);
        match self.destination {
            Some(destination) => destination.triple(arch, min_os),
            None => format!("{arch}-apple-macos{min_os}"),
        }
    }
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
    /// The built scan-graph modules the TU consumes (HM-42 slice 3): the
    /// argv loads their PCM/interface files and the key carries their
    /// action keys (A1's TU half). Empty compiles without them.
    pub modules: Vec<TuModuleInput>,
    /// The swift module's generated `ObjC` interface header the TU includes
    /// (HM-43 A3): the swift action's key rides the TU key, the header's
    /// directory rides the argv, and the `swiftc:<module>` action id is a
    /// graph dep. `None` when the TU does not include the header.
    pub swift_header: Option<SwiftHeaderInput>,
    /// The VFS overlay the TU loads (HM-43 A2): the action writes the
    /// overlay file before the invocation and the argv carries
    /// `-ivfsoverlay` plus the framework search dir. `None` compiles
    /// without one.
    pub overlay: Option<OverlayFile>,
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
    /// The VFS overlay the PCH compile loads (HM-43 A2), written before
    /// the invocation. `None` compiles without one.
    pub overlay: Option<OverlayFile>,
}

/// One built scan-graph module a translation unit consumes (HM-42 slice 3,
/// A1's TU half): the module name, the deterministic output file the TU
/// loads (`-fmodule-file=`) and the owning module action's key, which
/// rides the TU's key so a dependency PCM/interface change propagates to
/// exactly the dependent TUs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TuModuleInput {
    /// The module name (`"shared_core"`).
    pub name: String,
    /// The module build's deterministic output file, repo-relative (the
    /// clang PCM `build/modules/<name>.pcm` or the swift interface
    /// `build/<name>/<name>.swiftmodule`).
    pub file: String,
    /// The key of the module build action that produces [`file`].
    pub key: ActionKey,
}

/// The swift module's generated `ObjC` interface header one `ObjC` TU includes
/// (HM-43 A3): the deterministic header path (which rides the TU argv as
/// its `-I` directory), the swift module action's key — which rides the
/// TU's key, so a `-Swift.h` change invalidates exactly the TUs that
/// include it — and the swift module name, whose `swiftc:<module>` action
/// id becomes a graph dep of the TU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwiftHeaderInput {
    /// The generated header path, repo-relative
    /// (`build/MyKit/MyKit-Swift.h`).
    pub path: String,
    /// The key of the swift module action that emits the header.
    pub key: ActionKey,
    /// The swift module name (its `swiftc:<module>` id is the TU's dep).
    pub module: String,
}

/// One generated VFS overlay file an action writes before its tool
/// invocation (HM-43 A2): framework-style headers resolve through the
/// overlay at their repo locations — no copy actions. The bytes are a pure
/// function of the target's declared headers (deterministic and
/// root-independent; relative `external-contents` resolve against the
/// overlay file's own repo-relative directory).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayFile {
    /// The overlay file path, repo-relative
    /// (`build/MyKit/vfs.overlay.yaml`).
    pub path: String,
    /// The deterministic overlay bytes (the JSON the `-ivfsoverlay` /
    /// `-vfsoverlay` flag loads).
    pub content: String,
}

impl OverlayFile {
    /// The directory containing the overlay file, repo-relative — the
    /// framework search dir the consuming compiles add (`-F`).
    #[must_use]
    pub fn dir(&self) -> String {
        Path::new(&self.path)
            .parent()
            .and_then(|parent| parent.to_str())
            .unwrap_or_default()
            .to_owned()
    }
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
    /// The built scan-graph modules the TU consumes (HM-42 slice 3): the
    /// argv loads their PCM/interface files through `-Xcc -fmodule-file=`
    /// and the key carries their action keys. Empty compiles without them.
    pub module_inputs: Vec<TuModuleInput>,
    /// The `ObjC` bridging header the module loads (HM-43:
    /// `-import-objc-header`; its digest rides the action's key inputs).
    /// `None` compiles without one.
    pub bridging_header: Option<String>,
    /// The VFS overlay the module compile loads (HM-43 A2), written before
    /// the invocation. `None` compiles without one.
    pub overlay: Option<OverlayFile>,
    /// The built macro plugins the module loads (`-load-plugin-executable`,
    /// HM-44 A1): their action keys ride the module key (constructive
    /// trace) and their ids are graph deps. Empty compiles without them.
    pub macro_plugins: Vec<crate::macros::MacroPluginInput>,
    /// The target's direct swift-module dependencies (HM-25 A1): their
    /// `build/<module>` dirs lead the `-I` search path so the module's
    /// own imports resolve; the transitive closure rides
    /// [`CompileConfig::swift_module_closure`]. Empty compiles without
    /// module search.
    pub swift_module_deps: Vec<String>,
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
    deps: Vec<ActionId>,
    overlay: Option<OverlayFile>,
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
    overlay: Option<OverlayFile>,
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
    objc_header: Option<String>,
    overlay: Option<OverlayFile>,
    /// The per-source `.swiftdeps` state files (HM-46, delegate mode):
    /// declared outputs — captured into the CAS payload so the state dir
    /// is durable content and the per-file digest delta between builds is
    /// measurable. Empty without the policy (or on a fallback rebuild).
    swiftdeps: Vec<String>,
    /// The journaled fallback (`HM-46 A3` / ADR-0020's whole-module
    /// incompatibility): the registry code and the rendered reason the
    /// action emits as `Event::Fallback` when it executes. `None` when
    /// the plan is incremental-delegate or the policy is off.
    fallback: Option<(&'static str, String)>,
    deps: Vec<ActionId>,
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
    normalized: Vec<ArgToken>,
    env_path: String,
    root: PathBuf,
    out_path: PathBuf,
    map_path: PathBuf,
    map_content: String,
    deps: Vec<ActionId>,
    driver: Arc<dyn ToolDriver>,
}

/// A clang PCM action (`HBR` domain `module`, HM-42): replays the
/// scanner-recorded clang command line for one clang module (swift-driver's
/// `ExplicitDependencyBuildPlanner` `generatePCM` job shape — the recording
/// is the tool's own plan, never synthesized) and emits the module's
/// `.pcm` after its scan-graph dependencies.
#[derive(Clone)]
pub struct ClangPcmAction {
    id: ActionId,
    key: ActionKey,
    argv: Vec<String>,
    env_path: String,
    root: PathBuf,
    out_path: PathBuf,
    deps: Vec<ActionId>,
    driver: Arc<dyn ToolDriver>,
}

/// The kind-dispatched explicit-module action (HM-42): the module table
/// builds exactly one of these per module name across every target's scan,
/// so two targets importing the same module share one action and key (A3).
#[derive(Clone)]
pub enum ModuleBuildAction {
    /// A swift module's interface build (`swiftc -emit-module`).
    Swift(SwiftModuleAction),
    /// A clang module's PCM build (the recorded clang command line).
    Pcm(ClangPcmAction),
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

    /// The generated `ObjC` interface header (`-Swift.h`) output path,
    /// repo-relative, when the module emits one (HM-43 A1: the header is a
    /// declared action output — its bytes ride the module product payload
    /// and its action key is the A3 invalidation identity).
    #[must_use]
    pub fn objc_header_path(&self) -> Option<&str> {
        self.objc_header.as_deref()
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

    /// The per-source `.swiftdeps` state outputs (HM-46, delegate mode):
    /// repo-relative, captured into the CAS payload. Empty without the
    /// policy or on a fallback rebuild.
    #[must_use]
    pub fn swiftdeps_outputs(&self) -> &[String] {
        &self.swiftdeps
    }

    /// The journaled fallback (`HM-46 A3` / ADR-0020's whole-module
    /// incompatibility): the registry code and the rendered reason. `None`
    /// when the plan is incremental-delegate or the policy is off.
    #[must_use]
    pub fn incremental_fallback(&self) -> Option<(&'static str, &str)> {
        self.fallback
            .as_ref()
            .map(|(code, reason)| (*code, reason.as_str()))
    }

    /// The worktree root the action runs against (the state-dir precheck
    /// and the CAS capture are rooted here).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl std::fmt::Debug for SwiftModuleAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwiftModuleAction")
            .field("id", &self.id)
            .field("key", &self.key.to_string())
            .field("deps", &self.deps)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ClangPcmAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClangPcmAction")
            .field("id", &self.id)
            .field("key", &self.key.to_string())
            .field("deps", &self.deps)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ModuleBuildAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModuleBuildAction::Swift(action) => std::fmt::Debug::fmt(action, f),
            ModuleBuildAction::Pcm(action) => std::fmt::Debug::fmt(action, f),
        }
    }
}

impl ClangPcmAction {
    /// The replayed invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
}

impl ModuleBuildAction {
    /// The action id (`module:<name>` for both kinds).
    #[must_use]
    pub fn id(&self) -> ActionId {
        match self {
            ModuleBuildAction::Swift(action) => action.id.clone(),
            ModuleBuildAction::Pcm(action) => action.id.clone(),
        }
    }

    /// The action key (constructive-trace: dependency keys ride it as
    /// settings, so dependency changes propagate, A1/A3).
    #[must_use]
    pub fn key(&self) -> ActionKey {
        match self {
            ModuleBuildAction::Swift(action) => action.key.clone(),
            ModuleBuildAction::Pcm(action) => action.key.clone(),
        }
    }

    /// The scan-graph dependencies (`module:<dep>` ids), in sorted order.
    #[must_use]
    pub fn deps(&self) -> &[ActionId] {
        match self {
            ModuleBuildAction::Swift(action) => &action.deps,
            ModuleBuildAction::Pcm(action) => &action.deps,
        }
    }

    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        match self {
            ModuleBuildAction::Swift(action) => &action.argv,
            ModuleBuildAction::Pcm(action) => &action.argv,
        }
    }

    /// The swift action inside, if this is a swift module build.
    #[must_use]
    pub fn as_swift(&self) -> Option<&SwiftModuleAction> {
        match self {
            ModuleBuildAction::Swift(action) => Some(action),
            ModuleBuildAction::Pcm(_) => None,
        }
    }

    /// The clang PCM action inside, if this is a PCM build.
    #[must_use]
    pub fn as_pcm(&self) -> Option<&ClangPcmAction> {
        match self {
            ModuleBuildAction::Pcm(action) => Some(action),
            ModuleBuildAction::Swift(_) => None,
        }
    }
}

impl ScanAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The scan-cache-policy key: source digests, scan flags and SDK
    /// identity (HM-42 Scope: "scan cached by sources, flags and SDK").
    #[must_use]
    pub fn key(&self) -> ActionKey {
        self.key.clone()
    }

    /// Runs the scanner through the driver seam and parses the settled
    /// stdout into the graph (the shared core of [`Action for
    /// ScanAction::run`] and the HM-41 workspace-scan expansion point).
    pub(crate) fn scan(&self, ctx: &ExecCtx) -> Result<ModuleScanGraph, Diagnostic> {
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        let response = expect_ok(response, "swift-frontend", &self.root)?;
        let stdout = String::from_utf8(response.stdout).map_err(|e| {
            CompileError::ScanOutputInvalid {
                detail: format!("scanner stdout is not UTF-8: {e}"),
            }
            .diagnostic()
        })?;
        crate::parse_scan_dependencies(&stdout).map_err(|e| e.diagnostic())
    }
}

impl SwiftModuleAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The key's normalized argv: the KEY argv (SDK-external
    /// `-fmodule-file=` tokens dropped — their identity rides the
    /// `sdk_fingerprint`) with every remaining path rewritten to `@repo`
    /// tokens (the checkout path appears nowhere in this rendering).
    #[must_use]
    pub fn normalized_argv(&self) -> Vec<String> {
        self.normalized.iter().map(render_token).collect()
    }
}

/// The shared §6-scrubbed env: the constructed `PATH` rides the whitelist
/// scrubber, `TMPDIR` is redirected under the build scratch (§6, §7).
pub(crate) fn scrubbed_env(env_path: &str, ctx: &ExecCtx) -> BTreeMap<String, String> {
    let raw = BTreeMap::from([("PATH".to_owned(), env_path.to_owned())]);
    EnvPolicy::from_env(&raw, &ctx.scratch_dir).scrub()
}

/// Invokes one tool through the §5.4 seam. Driver rejections (e.g. the
/// the `FakeDriver`'s `HBR-0301` argv diff) surface unchanged.
pub(crate) fn invoke(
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
pub(crate) fn expect_ok(
    response: ToolResponse,
    tool: &str,
    root: &Path,
) -> Result<ToolResponse, Diagnostic> {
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

/// Creates the parent directory of one declared output path before the
/// tool runs: a source nested under a subdirectory (`Sources/App/Foo.swift`)
/// lowers to an object below that subdirectory, and the compiler will not
/// create it itself (clang: "unable to open output file ... No such file
/// or directory"). The HM-55 corpus exposed this on the first real
/// external package once the sample's pre-existing `build/` no longer
/// masked it. `HBR-0607` when the directory cannot be created.
fn ensure_output_parent(root: &Path, out_path: &Path) -> Result<(), Diagnostic> {
    if let Some(parent) = root.join(out_path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CompileError::OutputInvalid {
                path: out_path.display().to_string(),
                detail: e.to_string(),
            }
            .diagnostic()
        })?;
    }
    Ok(())
}

/// Reads a run product into the CAS payload, `HBR-0607` when missing.
pub(crate) fn read_output(root: &Path, out_path: &Path) -> Result<Vec<u8>, Diagnostic> {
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
pub(crate) fn base_settings(
    module_name: &str,
    platform: &str,
    min_os: &str,
) -> BTreeMap<String, String> {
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
pub(crate) fn digest_input(root: &Path, token: &PathToken) -> CompileResult<Digest> {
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
pub(crate) fn build_key(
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
    // The generated SwiftPM resource accessor header rides the key of the
    // units that pre-include it (a C unit never consumes it).
    if preincludes_resource_accessor(language)
        && let Some(header) = unit
            .settings
            .get("SWIFTPM_RESOURCE_ACCESSOR_HEADER")
            .filter(|header| !header.is_empty())
    {
        let token = PathToken::new(header).map_err(|_| CompileError::DepPathOutside {
            path: header.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }

    let module_files: Vec<(String, String)> = unit
        .modules
        .iter()
        .map(|input| (input.name.clone(), input.file.clone()))
        .collect();
    // HM-43 A2: the overlay's framework root lives under the overlay
    // directory, so the directory is the framework search path.
    let (framework_dirs, overlay_path) = match &unit.overlay {
        Some(overlay) => (vec![overlay.dir()], Some(overlay.path.as_str())),
        None => (Vec::new(), None),
    };
    // HM-67: the triple derives from the config's destination.
    let triple = config.triple_for(&unit.min_os);
    let arch = config
        .arch
        .unwrap_or(hbr_model::Arch::Arm64)
        .as_str()
        .to_owned();
    let argv = clang_compile_argv(
        root,
        config.sdk_root.as_deref(),
        ClangCompilePlan {
            language,
            source: &unit.source,
            output: &unit.out_object,
            dep_file: &unit.dep_file,
            triple: &triple,
            arch: &arch,
            min_os: &unit.min_os,
            settings: &unit.settings,
            pch: unit.pch.as_ref().map(|pch| pch.path.as_str()),
            module_files: &module_files,
            framework_dirs: &framework_dirs,
            overlay: overlay_path,
            swift_header: unit.swift_header.as_ref().map(|h| h.path.as_str()),
            link_backend: config.link_backend,
        },
    )?;
    let mut settings = base_settings(&unit.module_name, &unit.platform, &unit.min_os);
    if let Some(pch) = &unit.pch {
        settings.insert("pch".to_owned(), pch.key.to_string());
    }
    // HM-42 slice 3: dependency PCM changes propagate to the TU key.
    for module in &unit.modules {
        settings.insert(format!("dep:{}", module.name), module.key.to_string());
    }
    // HM-43 A3: the swift module's generated -Swift.h rides the TU key, so
    // a header change invalidates exactly the TUs that include it.
    let mut deps = unit
        .modules
        .iter()
        .map(|module| {
            ActionId::new(format!("module:{}", module.name)).expect("module ids are valid")
        })
        .collect::<Vec<_>>();
    if let Some(header) = &unit.swift_header {
        settings.insert("dep:swift-header".to_owned(), header.key.to_string());
        deps.push(
            ActionId::new(format!("swiftc:{}", header.module)).expect("module ids are valid"),
        );
    }
    let key_side = key_argv(&argv, &["-isysroot"], root);
    let key = build_key(config, Domain::Clang, &key_side, inputs, settings)?;
    let normalized = KeyRewriter::new(root)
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
        deps,
        overlay: unit.overlay.clone(),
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

    let pch_framework_dirs: Vec<String> = unit
        .overlay
        .as_ref()
        .map(|overlay| vec![overlay.dir()])
        .unwrap_or_default();
    let pch_triple = config.triple_for(&unit.min_os);
    let pch_arch = config
        .arch
        .unwrap_or(hbr_model::Arch::Arm64)
        .as_str()
        .to_owned();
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
            triple: &pch_triple,
            arch: &pch_arch,
            min_os: &unit.min_os,
            settings: &unit.settings,
            pch: None,
            module_files: &[],
            framework_dirs: &pch_framework_dirs,
            overlay: unit.overlay.as_ref().map(|o| o.path.as_str()),
            swift_header: None,
            link_backend: config.link_backend,
        },
    )?;
    let key_side = key_argv(&argv, &["-isysroot"], root);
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
        overlay: unit.overlay.clone(),
        driver: Arc::clone(&config.driver),
    })
}

/// The key-side view of an executed argv: drops the value pairs of the
/// named flags, and drops single `-fmodule-file=<dep>=<path>` tokens whose
/// path is absolute OUTSIDE the worktree root (HM-42 slice 2: the `@sdk`
/// seam — an SDK-resolved interface is out of preimage reach, its identity
/// rides the key's `sdk_fingerprint`). Repo-internal `-fmodule-file=`
/// tokens (relative or root-absolute paths) stay in the preimage. The SDK
/// root sits outside the worktree root and cannot enter a preimage (§5.2;
/// the [`KeyRewriter`] rejects out-of-root absolute paths), so
/// `-sdk`/`-isysroot` pairs ride out of the KEY argv too — the same
/// contract the link stage applies to `-syslibroot`.
fn key_argv(argv: &[String], value_flags: &[&str], root: &Path) -> Vec<String> {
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
        if let Some(("fmodule-file", pair)) =
            element.strip_prefix('-').and_then(|e| e.split_once('='))
            && let Some((_, path)) = pair.split_once('=')
            && Path::new(path).is_absolute()
            && !Path::new(path).starts_with(root)
        {
            continue;
        }
        out.push(element.clone());
    }
    out
}

/// The HM-46 incremental pieces of one module job: the declared
/// `.swiftdeps` state outputs and the optional journaled fallback
/// (code, reason).
type IncrementalPieces = (Vec<String>, Option<(&'static str, String)>);

/// The HM-46 incremental pieces of one module job: delegate mode appends
/// `-incremental` to the argv and declares the output file map's
/// per-source `.swiftdeps` state files as captured outputs; a graph-read
/// failure or the whole-module incompatibility yields the journaled
/// fallback reason; `primary-files` refuses (`HBR-0624`, ADR-0020).
fn incremental_module_pieces(
    config: &CompileConfig,
    unit: &SwiftUnit,
    argv: &mut Vec<String>,
) -> CompileResult<IncrementalPieces> {
    let module_name = hbr_model::swift_module_name(&unit.module_name);
    match crate::incremental::incremental_decision(
        config.swift_incremental,
        &unit.settings,
        &config.root,
        &module_name,
        &unit.sources,
    )? {
        crate::incremental::SwiftIncrementalDecision::Off => Ok((Vec::new(), None)),
        crate::incremental::SwiftIncrementalDecision::Delegate => {
            argv.push("-incremental".to_owned());
            Ok((
                crate::incremental::swiftdeps_paths_in(
                    &module_output_dir(config, &module_name),
                    &unit.sources,
                ),
                None,
            ))
        }
        crate::incremental::SwiftIncrementalDecision::Fallback { code, reason } => {
            Ok((Vec::new(), Some((code, reason))))
        }
    }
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
    let inputs = swift_module_inputs(root, unit)?;
    // The Swift module name is the c99-extended identifier form (SwiftPM/
    // Xcode derivation): a hyphenated target compiles as `iina_cli`, and
    // every output path and dependency import ride that module name.
    let module_name = hbr_model::swift_module_name(&unit.module_name);
    // HM-71 A2: every swift output rides the (possibly prefixed) module
    // dir, so a per-platform plan's outputs never collide with the
    // phase-1 layout or with another platform's.
    let module_dir = module_output_dir(config, &module_name);

    let output_map_rel = format!("{module_dir}/output-file-map.json");
    let interface_rel = format!("{module_dir}/{module_name}.swiftmodule");
    let map_content =
        crate::filemap::output_file_map_in(&module_dir, &unit.sources, Some(&module_dir));
    let mut argv = swift_compile_argv(
        root,
        config.sdk_root.as_deref(),
        SwiftCompilePlan {
            module_name: &module_name,
            module_dir: &module_dir,
            sources: &unit.sources,
            triple: &config.triple_for(&unit.min_os),
            min_os: &unit.min_os,
            settings: &unit.settings,
            toolchain_fingerprint: &config.toolchain_fingerprint,
            parse_as_library: unit.parse_as_library,
            num_threads: unit.num_threads,
            jobs: (config.jobs > 0).then_some(config.jobs),
            explicit_modules: unit.module_map.is_some(),
            bridging_header: unit.bridging_header.as_deref(),
            macro_plugins: &unit.macro_plugins,
            toolchain_plugins: &config.toolchain_plugins,
        },
    )?;
    // HM-44: the toolchain's plugin search directories ride `-plugin-path`
    // (the testing macros live in `<toolchain>/usr/lib/swift/host/plugins/
    // testing`); the key side drops the pair so absolute toolchain paths
    // never enter a key.
    if let Some(toolchain_dir) = &config.toolchain_dir {
        for plugin_path in crate::macros::plugin_search_paths(toolchain_dir) {
            argv.push("-plugin-path".to_owned());
            argv.push(plugin_path.display().to_string());
        }
    }
    // HM-46: the incremental decision rides the REAL policy.
    let (swiftdeps, fallback) = incremental_module_pieces(config, unit, &mut argv)?;
    // overlay rides `-vfsoverlay`.
    if let Some(overlay) = &unit.overlay {
        argv.push(format!("-F{}", overlay.dir()));
        argv.push("-vfsoverlay".to_owned());
        argv.push(overlay.path.clone());
    }
    if let Some(map) = &unit.module_map {
        push_explicit_module_flags(&mut argv);
        push_explicit_module_map(&mut argv, map);
    }
    for module in &unit.imported_modules {
        let module = hbr_model::swift_module_name(module);
        argv.push("-Xcc".to_owned());
        argv.push(format!(
            "-fmodule-file={module}={}/{module}.swiftmodule",
            module_output_dir(config, &module)
        ));
    }
    // HM-25 A1: the module search path carries the dependency closure —
    // the direct deps' dirs lead, then the transitive closure's (a
    // dependent module's `.swiftmodule` resolves through the search path,
    // the corpus's two-level-import hole). The target's own dir stays off
    // the path (a module never searches itself).
    let mut searched: Vec<String> = Vec::new();
    for module in unit
        .swift_module_deps
        .iter()
        .chain(config.swift_module_closure.iter())
    {
        let module = hbr_model::swift_module_name(module);
        if module != module_name && !searched.contains(&module) {
            searched.push(module);
        }
    }
    for module in &searched {
        argv.push(format!("-I{}", module_output_dir(config, module)));
    }
    let mut settings = base_settings(&module_name, &unit.platform, &unit.min_os);
    // HM-42 slice 3: the built module inputs ride `-Xcc -fmodule-file=`
    // (the module table's deterministic outputs) and their keys ride the
    // TU key (A1's TU half).
    push_module_inputs(&mut argv, &mut settings, &unit.module_inputs);
    // HM-44 A1: the macro plugins' keys ride the module key (constructive
    // trace — a macro source edit invalidates exactly the dependents) and
    // the macro builds are graph deps.
    let mut deps = unit
        .module_inputs
        .iter()
        .map(|module| {
            ActionId::new(format!("module:{}", module.name)).expect("module ids are valid")
        })
        .collect::<Vec<_>>();
    push_macro_plugins(&mut settings, &mut deps, &unit.macro_plugins);
    for source in &unit.sources {
        argv.push(source.clone());
    }

    // The key side drops the `-sdk` pair (SDK identity rides the
    // fingerprint) and the `-external-plugin-path` pairs (toolchain paths
    // out of preimage reach — their identity rides the toolchain
    // fingerprint, HM-44 A4).
    let key_side = key_argv(
        &argv,
        &["-sdk", "-external-plugin-path", "-plugin-path"],
        root,
    );
    let key = build_key(config, Domain::Swiftc, &key_side, inputs, settings)?;
    let normalized = KeyRewriter::new(root)
        .rewrite_argv(&key_side)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let id = ActionId::new(format!("swiftc:{module_name}")).expect("module ids are non-empty");
    let objects: Vec<String> = if crate::swift::whole_module(&unit.settings)? {
        vec![format!("{module_dir}/{module_name}.o")]
    } else {
        unit.sources
            .iter()
            .map(|source| swift_object_path(&module_dir, source))
            .collect()
    };
    // HM-43 A1: the generated ObjC interface header is a declared action
    // output — the same function of the settings the argv's
    // `-emit-objc-header-path` rides.
    let objc_header = crate::swift::objc_interface_header_path_in(&module_dir, &unit.settings);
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
        objc_header,
        overlay: unit.overlay.clone(),
        swiftdeps,
        fallback,
        deps,
        driver: Arc::clone(&config.driver),
    })
}

/// The module output dir (HM-71 A2): the planner's platform prefix
/// (`build/<platform>/<module>`) when one rides the config, the phase-1
/// `build/<module>` layout otherwise. Every swift path synthesis (the
/// output-file map, the interface, the objects, the imported-module
/// flags) consults this one helper so a prefixed plan cannot blend with
/// the legacy layout.
pub(crate) fn module_output_dir(config: &CompileConfig, module_name: &str) -> String {
    match &config.build_dir_prefix {
        Some(prefix) => format!("build/{prefix}/{module_name}"),
        None => format!("build/{module_name}"),
    }
}

/// The deterministic per-file object path, mirroring
/// [`crate::filemap::output_file_map`].
fn swift_object_path(module_dir: &str, source: &str) -> String {
    let stem = source.trim_end_matches(".swift");
    format!("{module_dir}/{stem}.o")
}

/// The sorted key inputs of one swift module compile: every module
/// source's digest plus the bridging header's when present (HM-43: a
/// bridging-header edit moves the module's key).
fn swift_module_inputs(
    root: &Path,
    unit: &SwiftUnit,
) -> CompileResult<BTreeMap<PathToken, Digest>> {
    let mut inputs = BTreeMap::new();
    for source in &unit.sources {
        let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
            path: source.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }
    if let Some(header) = &unit.bridging_header {
        let token = PathToken::new(header).map_err(|_| CompileError::DepPathOutside {
            path: header.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }
    Ok(inputs)
}

/// The `-Xcc -fmodule-file=` tokens and the `dep:<name>` key settings of
/// one swift TU's consumed module inputs (HM-42 slice 3: the constructive
/// trace — a dependency PCM/interface change propagates to exactly the
/// dependent TUs).
fn push_module_inputs(
    argv: &mut Vec<String>,
    settings: &mut BTreeMap<String, String>,
    inputs: &[TuModuleInput],
) {
    for module in inputs {
        argv.push("-Xcc".to_owned());
        argv.push(format!("-fmodule-file={}={}", module.name, module.file));
        settings.insert(format!("dep:{}", module.name), module.key.to_string());
    }
}

/// The `dep:macro:<module>` key settings and the `macro:<module>` graph
/// deps of one swift TU's loaded macro plugins (HM-44 A1: the constructive
/// trace over the macro executables — a macro source edit moves the
/// macro's key, which moves exactly the dependents' keys; ADR-0019 keys on
/// identity, never the binary bytes).
fn push_macro_plugins(
    settings: &mut BTreeMap<String, String>,
    deps: &mut Vec<ActionId>,
    plugins: &[crate::macros::MacroPluginInput],
) {
    for plugin in plugins {
        settings.insert(
            format!("dep:macro:{}", plugin.module),
            plugin.key.to_string(),
        );
        deps.push(ActionId::new(format!("macro:{}", plugin.module)).expect("module ids are valid"));
    }
}

/// Builds the scan action for one module (HM-09 A1/A2; HM-42 slice 2 the
/// scan-cache policy): the key covers the scanned sources, the scan flags
/// and the SDK identity ("scan cached by sources, flags and SDK" — the
/// source digests ride the typed inputs, the flags ride the argv tokens
/// and the SDK rides the key's fingerprint); `run` parses the scanner JSON
/// and stores its canonical re-serialization.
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
    flags: &[String],
) -> CompileResult<ScanAction> {
    let root = &config.root;
    let mut inputs = BTreeMap::new();
    let mut argv = vec![
        "swift-frontend".to_owned(),
        "-frontend".to_owned(),
        "-scan-dependencies".to_owned(),
    ];
    for flag in flags {
        argv.push(flag.clone());
    }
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
/// The swift-only surface of the HM-42 module table: a graph carrying
/// clang modules refuses with `HBR-0614` — build mixed graphs through
/// [`module_actions`].
///
/// # Errors
///
/// [`CompileError::ModuleBuilderKindUnsupported`] (`HBR-0614`) when the
/// graph contains a non-swift buildable module;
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
    let actions = module_actions(config, &[graph])?;
    actions
        .into_iter()
        .map(|action| match action {
            ModuleBuildAction::Swift(action) => Ok(action),
            ModuleBuildAction::Pcm(pcm) => Err(CompileError::ModuleBuilderKindUnsupported {
                detail: format!(
                    "{} ({}, clang) — use module_actions",
                    pcm.id(),
                    ScanModuleKind::Clang,
                ),
            }),
        })
        .collect()
}

/// The swift-driver explicit-module triple (swift-driver
/// `ExplicitDependencyBuildPlanner.swift`: the flags prohibit the frontend
/// from implicitly building textual modules into binary modules).
fn push_explicit_module_flags(argv: &mut Vec<String>) {
    argv.push("-Xfrontend".to_owned());
    argv.push("-disable-implicit-swift-modules".to_owned());
    argv.push("-Xcc".to_owned());
    argv.push("-fno-implicit-modules".to_owned());
    argv.push("-Xcc".to_owned());
    argv.push("-fno-implicit-module-maps".to_owned());
}

/// The frontend-only `-explicit-swift-module-map-file` option (swift-driver
/// marks it `.frontend`, `.noDriver`): the swiftc driver forwards it to
/// `swift-frontend` through `-Xfrontend`, one `-Xfrontend` per pair, so the
/// real toolchain accepts the explicit-module argv the module table emits.
fn push_explicit_module_map(argv: &mut Vec<String>, map: &str) {
    argv.push("-Xfrontend".to_owned());
    argv.push("-explicit-swift-module-map-file".to_owned());
    argv.push("-Xfrontend".to_owned());
    argv.push(map.to_owned());
}

/// Builds the explicit-module actions for one or more targets' scan graphs
/// (HM-42): the module table merges the graphs by module name — two
/// targets defining the same module differently refuse (`HBR-0616`) —
/// schedules the merged graph topologically (A2), and builds ONE action
/// per module name, so two targets importing the same module share one
/// action and key (A3). Kind dispatch:
///
/// - `swift`: [`SwiftModuleAction`] (`swiftc -emit-module`, the
///   explicit-module triple and the map file on the argv, dependency keys
///   riding the key — constructive trace).
/// - `clang`: [`ClangPcmAction`] (the scanner-recorded command line
///   replayed, `-o` the deterministic `build/modules/<name>.pcm`); a clang
///   module without a repo-internal module map is SDK-external and
///   toolchain-resolved (the `@sdk` seam rides slice 2).
/// - `swiftPrebuiltExternal`: no build action — repo-internal interfaces
///   ride the importers' argv (`-fmodule-file=<name>=<path>`) and keys
///   (the interface digest; the plan's "keyed by interface digest").
/// - `swiftPlaceholder` / `swiftSource`: accepted kinds with no separate
///   action today; a swift-source module's sources ride the importing
///   module's key inputs (they compile with the importing TU — the TU
///   wiring rides slice 3).
///
/// Actions come back in wave order over the merged graph, buildable
/// modules only.
///
/// # Errors
///
/// [`CompileError::ModuleDefinitionConflict`] (`HBR-0616`) when two
/// targets define the same module differently;
/// [`CompileError::PcmCommandLineMissing`] (`HBR-0617`) when an internal
/// clang module carries no recorded command line;
/// [`CompileError::ScanCycle`] (`HBR-0605`),
/// [`CompileError::ScanOutputInvalid`] (`HBR-0604`),
/// [`CompileError::SourceUnreadable`] (`HBR-0601`),
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects a `module:<name>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn module_actions(
    config: &CompileConfig,
    graphs: &[&ModuleScanGraph],
) -> CompileResult<Vec<ModuleBuildAction>> {
    // The merge: one definition per module name across every target (A3's
    // sharing precondition). Conflicting definitions refuse the whole run.
    let mut nodes = BTreeMap::new();
    for graph in graphs {
        for (name, node) in graph.nodes() {
            match nodes.get(name) {
                Some(existing) if existing != node => {
                    return Err(CompileError::ModuleDefinitionConflict {
                        detail: format!(
                            "{name}: the targets' scans disagree (kind, sources, dependencies \
                             or per-kind details)"
                        ),
                    });
                }
                Some(_) => {}
                None => {
                    nodes.insert(name.clone(), node.clone());
                }
            }
        }
    }
    let merged = ModuleScanGraph::from_nodes(nodes);
    let waves = merged.waves()?;
    // The @sdk seam (HM-42 slice 2): SDK-external modules resolve through
    // the config's probed SDK before the table builds; with no probed SDK
    // the resolution is empty and out-of-root modules stay
    // toolchain-resolved.
    let sdk_externals = crate::sdk::resolve_sdk_externals(config, &merged)?;
    let map_content = module_map_file(&merged);
    let map_path_rel = "build/modules/module-map.json";

    let mut built: BTreeMap<String, ModuleBuildAction> = BTreeMap::new();
    let mut ordered = Vec::new();
    for wave in &waves {
        for name in wave {
            let node = merged
                .get(name)
                .expect("waves only reference graph modules");
            match node.kind {
                ScanModuleKind::Swift => {
                    let action = swift_module_action_for(
                        config,
                        &merged,
                        node,
                        &sdk_externals,
                        &map_content,
                        map_path_rel,
                        &built,
                    )?;
                    let action = ModuleBuildAction::Swift(action);
                    built.insert(name.clone(), action.clone());
                    ordered.push(action);
                }
                ScanModuleKind::Clang => {
                    // SDK-external clang modules (module map outside the
                    // root) are toolchain-resolved: no action; when a SDK
                    // is probed the @sdk seam verified their coverage and
                    // keys them through the SDK fingerprint.
                    let internal = node.module_map_path.as_deref().is_some_and(|p| {
                        PathToken::new(p).is_ok()
                            && node.source_files.iter().all(|s| PathToken::new(s).is_ok())
                    });
                    if internal {
                        let action = clang_pcm_action_for(config, node, &built)?;
                        let action = ModuleBuildAction::Pcm(action);
                        built.insert(name.clone(), action.clone());
                        ordered.push(action);
                    }
                }
                // Prebuilt externals are consumed through their interface
                // digest by the importers (no build action); placeholders
                // and swift-source modules have no separate action today.
                ScanModuleKind::SwiftPrebuiltExternal
                | ScanModuleKind::SwiftPlaceholder
                | ScanModuleKind::SwiftSource => {}
            }
        }
    }
    Ok(ordered)
}

/// Maps one module's scan-graph dependencies to the [`TuModuleInput`] list
/// its translation units consume (HM-42 slice 3): the module table builds
/// the graph's actions, and every BUILT dependency of `module_name` (swift
/// interface or clang PCM) contributes its deterministic output file and
/// action key. Prebuilt externals have no build action, so they contribute
/// nothing here (their interface digest rides the module table's importer
/// keys); placeholders and swift-source modules likewise.
///
/// # Errors
///
/// As [`module_actions`] (the table is built to read the dependency keys).
///
/// # Panics
///
/// Only if `ActionId::new` rejects a `module:<name>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn target_module_inputs(
    config: &CompileConfig,
    graph: &ModuleScanGraph,
    module_name: &str,
) -> CompileResult<Vec<TuModuleInput>> {
    let node = graph.get(module_name);
    let Some(node) = node else {
        return Ok(Vec::new());
    };
    let actions = module_actions(config, &[graph])?;
    let by_id: BTreeMap<String, &ModuleBuildAction> = actions
        .iter()
        .map(|action| (action.id().as_str().to_owned(), action))
        .collect();
    let mut inputs = Vec::new();
    for dep in &node.depends_on {
        let Some(dep_node) = graph.get(dep) else {
            continue;
        };
        let file = match dep_node.kind {
            ScanModuleKind::Clang => format!("build/modules/{dep}.pcm"),
            ScanModuleKind::Swift => format!("build/{dep}/{dep}.swiftmodule"),
            ScanModuleKind::SwiftPrebuiltExternal
            | ScanModuleKind::SwiftPlaceholder
            | ScanModuleKind::SwiftSource => continue,
        };
        let Some(action) = by_id.get(&format!("module:{dep}")) else {
            continue;
        };
        inputs.push(TuModuleInput {
            name: dep.clone(),
            file,
            key: action.key(),
        });
    }
    // Sorted by module name: the TU key is order-stable.
    inputs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(inputs)
}

/// Builds one swift module action over the merged graph (HM-42): the
/// heritage HM-09 per-module build with the kind-aware dependency flags —
/// built internal deps ride `-Xcc -fmodule-file=` (swift interface or
/// clang PCM, repo-relative), repo-internal prebuilt externals ride
/// `-fmodule-file=<name>=<path>` plus the interface digest as a key input,
/// SDK-external prebuilt externals ride `-fmodule-file=<name>=<abs path>`
/// with the token dropped from the key side (SDK identity rides the
/// fingerprint), and the swift-driver explicit-module triple precedes the
/// map file.
fn swift_module_action_for(
    config: &CompileConfig,
    merged: &ModuleScanGraph,
    node: &ModuleScanNode,
    sdk_externals: &crate::sdk::SdkResolved,
    map_content: &str,
    map_path_rel: &str,
    built: &BTreeMap<String, ModuleBuildAction>,
) -> CompileResult<SwiftModuleAction> {
    let root = &config.root;
    let name = &node.name;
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
        let dep_node = merged.get(dep);
        match dep_node.map(|n| n.kind) {
            Some(ScanModuleKind::SwiftPrebuiltExternal) => {
                let dep_node = dep_node.expect("a kind match implies a node");
                let Some(interface) = &dep_node.module_path else {
                    continue; // no recorded interface: toolchain-resolved
                };
                if let Ok(token) = PathToken::new(interface) {
                    inputs.insert(token.clone(), digest_input(root, &token)?);
                    argv.push(format!("-fmodule-file={dep}={interface}"));
                } else if let Some(external) = sdk_externals.resolved(dep)
                    && let Some(resolved_interface) = &external.interface
                {
                    // The @sdk seam: the interface sits inside the probed
                    // SDK root. The argv carries it absolute; the KEY side
                    // drops the token (out of preimage reach) and SDK
                    // identity rides the key's sdk_fingerprint.
                    argv.push(format!("-fmodule-file={dep}={resolved_interface}"));
                }
            }
            Some(ScanModuleKind::SwiftSource) => {
                // The sources compile with the importing TU, so the
                // importing module's key covers them (no flag today; the
                // TU wiring rides slice 3).
                let dep_node = dep_node.expect("a kind match implies a node");
                for source in &dep_node.source_files {
                    if let Ok(token) = PathToken::new(source) {
                        inputs.insert(token.clone(), digest_input(root, &token)?);
                    }
                }
            }
            // Placeholders ride the toolchain; no flag, no key input.
            Some(ScanModuleKind::SwiftPlaceholder) => {}
            _ => {
                // A built internal dependency (swift or clang): the
                // constructive trace — its action key rides this module's
                // key, its interface/PCM rides the argv. A dependency
                // without a built action is an external SDK module.
                let Some(dep_action) = built.get(dep) else {
                    continue;
                };
                let dep_node = merged.get(dep).expect("a built dep implies a node");
                let module_file = match dep_node.kind {
                    ScanModuleKind::Clang => format!("build/modules/{dep}.pcm"),
                    _ => format!("build/{dep}/{dep}.swiftmodule"),
                };
                argv.push("-Xcc".to_owned());
                argv.push(format!("-fmodule-file={dep}={module_file}"));
                deps.push(ActionId::new(format!("module:{dep}")).expect("module ids are valid"));
                dep_keys.insert(format!("dep:{dep}"), dep_action.key().to_string());
            }
        }
    }
    for source in &node.source_files {
        let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
            path: source.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
        argv.push(root.join(source).display().to_string());
    }
    let out_rel = format!("build/{name}/{name}.swiftmodule");
    push_explicit_module_flags(&mut argv);
    push_explicit_module_map(&mut argv, &root.join(map_path_rel).display().to_string());
    argv.push("-o".to_owned());
    argv.push(root.join(&out_rel).display().to_string());

    let mut settings = base_settings(name, &config.platform, &config.min_os);
    settings.extend(dep_keys);
    // The key side drops the `-sdk` pair (none today) and the SDK-external
    // `-fmodule-file=` tokens (out-of-root absolute); their identity rides
    // the key's sdk_fingerprint (the §5.2 `-isysroot` contract).
    let key_side = key_argv(&argv, &["-sdk"], root);
    let key = build_key(config, Domain::Module, &key_side, inputs, settings)?;
    let normalized = KeyRewriter::new(root)
        .rewrite_argv(&key_side)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let id = ActionId::new(format!("module:{name}")).expect("module ids are valid");
    Ok(SwiftModuleAction {
        id,
        key,
        argv,
        normalized,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        out_path: PathBuf::from(&out_rel),
        map_path: root.join(map_path_rel),
        map_content: map_content.to_owned(),
        deps,
        driver: Arc::clone(&config.driver),
    })
}

/// Builds one clang PCM action (HM-42): the scanner-recorded command line
/// is the argv (`-o` the deterministic `build/modules/<name>.pcm` when the
/// recording omits it), the module map and header digests are the key
/// inputs, and internal dependency keys ride the key (constructive trace —
/// a dependency PCM change propagates without re-running anything, A1).
///
/// # Errors
///
/// [`CompileError::PcmCommandLineMissing`] (`HBR-0617`) when the scan
/// entry carries no recorded command line;
/// [`CompileError::ScanOutputInvalid`] (`HBR-0604`) when the entry has no
/// module map; [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for [`clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `module:<name>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
fn clang_pcm_action_for(
    config: &CompileConfig,
    node: &ModuleScanNode,
    built: &BTreeMap<String, ModuleBuildAction>,
) -> CompileResult<ClangPcmAction> {
    let root = &config.root;
    let name = &node.name;
    if node.command_line.is_empty() {
        return Err(CompileError::PcmCommandLineMissing {
            detail: name.clone(),
        });
    }
    let Some(map_rel) = &node.module_map_path else {
        return Err(CompileError::ScanOutputInvalid {
            detail: format!("clang module {name} carries no moduleMapPath"),
        });
    };
    let mut inputs = BTreeMap::new();
    let map_token = PathToken::new(map_rel).map_err(|_| CompileError::DepPathOutside {
        path: map_rel.clone(),
    })?;
    inputs.insert(map_token.clone(), digest_input(root, &map_token)?);
    for header in &node.source_files {
        let token = PathToken::new(header).map_err(|_| CompileError::DepPathOutside {
            path: header.clone(),
        })?;
        inputs.insert(token.clone(), digest_input(root, &token)?);
    }
    let mut deps = Vec::new();
    let mut dep_keys = BTreeMap::new();
    for dep in &node.depends_on {
        let Some(dep_action) = built.get(dep) else {
            continue; // external or not-yet-actionable dependency
        };
        deps.push(ActionId::new(format!("module:{dep}")).expect("module ids are valid"));
        dep_keys.insert(format!("dep:{dep}"), dep_action.key().to_string());
    }

    let mut argv = node.command_line.clone();
    let out_rel = format!("build/modules/{name}.pcm");
    if !argv.windows(2).any(|pair| pair[0] == "-o") {
        argv.push("-o".to_owned());
        argv.push(root.join(&out_rel).display().to_string());
    }
    let mut settings = base_settings(name, &config.platform, &config.min_os);
    settings.extend(dep_keys);
    let key = build_key(config, Domain::Module, &argv, inputs, settings)?;
    let id = ActionId::new(format!("module:{name}")).expect("module ids are valid");
    Ok(ClangPcmAction {
        id,
        key,
        argv,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        out_path: PathBuf::from(&out_rel),
        deps,
        driver: Arc::clone(&config.driver),
    })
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
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        // HM-43 A2: the VFS overlay is written before the tool runs, so
        // the `-ivfsoverlay` path resolves at invocation time.
        if let Some(overlay) = &self.overlay {
            write_map(&self.root.join(&overlay.path), &overlay.content)?;
        }
        ensure_output_parent(&self.root, &self.out_path)?;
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
        if let Some(overlay) = &self.overlay {
            write_map(&self.root.join(&overlay.path), &overlay.content)?;
        }
        ensure_output_parent(&self.root, &self.out_path)?;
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
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        write_map(&self.map_path, &self.map_content)?;
        // HM-46 A3: the journaled fallback — the reason (the unreadable
        // prior state or the whole-module incompatibility) lands in the
        // build journal beside the scheduler's own events.
        if let Some((code, reason)) = &self.fallback {
            ctx.sink.emit(hbr_events::Event::Fallback {
                action_id: self.id.to_string(),
                backend: "swift-incremental".to_owned(),
                reason: format!("{code}: {reason}"),
            });
        }
        // HM-43 A2: the VFS overlay is written before the tool runs, so
        // the `-vfsoverlay` path resolves at invocation time.
        if let Some(overlay) = &self.overlay {
            write_map(&self.root.join(&overlay.path), &overlay.content)?;
        }
        for path in self.objects.iter().map(String::as_str).chain(
            self.interface
                .iter()
                .map(String::as_str)
                .chain(self.objc_header.iter().map(String::as_str))
                .chain(self.swiftdeps.iter().map(String::as_str)),
        ) {
            ensure_output_parent(&self.root, Path::new(path))?;
        }
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "swiftc", &self.root)?;
        // The module's products: every object plus the interface and the
        // generated ObjC interface header (HM-43 A1), read back and
        // bundled canonically (the CAS payload; the per-object bytes
        // survive cache hits for the link stage's digests). HM-46
        // delegate mode: the per-source `.swiftdeps` state files ride the
        // same payload — outputs captured to the CAS after each build, so
        // the per-file digest delta between builds is measurable and the
        // state dir is durable content.
        let mut product = ModuleProduct::new();
        let mut declared: Vec<&str> = self.objects.iter().map(String::as_str).collect();
        declared.extend(self.interface.iter().map(String::as_str));
        declared.extend(self.objc_header.iter().map(String::as_str));
        declared.extend(self.swiftdeps.iter().map(String::as_str));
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
        let graph = self.scan(ctx)?;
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
        ensure_output_parent(&self.root, &self.out_path)?;
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "swiftc", &self.root)?;
        let payload = read_output(&self.root, &self.out_path)?;
        Ok(ActionOutput { payload })
    }
}

impl Action for ClangPcmAction {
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
        ensure_output_parent(&self.root, &self.out_path)?;
        let response = invoke(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "clang", &self.root)?;
        let payload = read_output(&self.root, &self.out_path)?;
        Ok(ActionOutput { payload })
    }
}

impl Action for ModuleBuildAction {
    fn kind(&self) -> ActionKind {
        match self {
            ModuleBuildAction::Swift(action) => action.kind(),
            ModuleBuildAction::Pcm(action) => action.kind(),
        }
    }

    fn id(&self) -> ActionId {
        match self {
            ModuleBuildAction::Swift(action) => action.id(),
            ModuleBuildAction::Pcm(action) => action.id(),
        }
    }

    fn key(&self) -> ActionKey {
        match self {
            ModuleBuildAction::Swift(action) => action.key(),
            ModuleBuildAction::Pcm(action) => action.key(),
        }
    }

    fn deps(&self) -> &[ActionId] {
        match self {
            ModuleBuildAction::Swift(action) => action.deps(),
            ModuleBuildAction::Pcm(action) => action.deps(),
        }
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        match self {
            ModuleBuildAction::Swift(action) => action.run(ctx),
            ModuleBuildAction::Pcm(action) => action.run(ctx),
        }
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

/// One sanitizer runtime-library embed action (HM-45 A4: "Sanitizer builds
/// plan runtime-library embed actions"): the compiler-rt runtime dylib a
/// sanitizer build needs beside its product, copied from the toolchain's
/// clang resource dir into the target's build directory. The runtime's
/// identity rides the `@toolchain/<rel>` token and the toolchain
/// fingerprint (the HM-14 A2 contract — never the absolute path), the
/// declared output is the repo-relative embed path, and `run` copies the
/// bytes (the CAS payload is the runtime itself, so a cache hit replays
/// the embed without the toolchain).
pub struct SanitizerEmbedAction {
    /// The stable id (`embed:<target>/<library>`).
    id: ActionId,
    /// The content-addressed key (A.6 `Resource` domain: the copied
    /// runtime's identity).
    key: ActionKey,
    /// The sanitizer the runtime serves.
    sanitizer: crate::flags::Sanitizer,
    /// The runtime library name (`libclang_rt.asan_osx_dynamic.dylib`).
    library: &'static str,
    /// The toolchain-relative token of the runtime (`usr/lib/clang/…`).
    runtime_token: PathToken,
    /// The absolute runtime path the copy reads (plan-side; never keyed).
    runtime: PathBuf,
    /// The repo-relative output path (`build/<target>/<library>`).
    out_path: String,
    /// The worktree root.
    root: PathBuf,
}

impl SanitizerEmbedAction {
    /// The repo-relative path the runtime embeds at.
    #[must_use]
    pub fn output_path(&self) -> &str {
        &self.out_path
    }

    /// The sanitizer the runtime serves.
    #[must_use]
    pub const fn sanitizer(&self) -> crate::flags::Sanitizer {
        self.sanitizer
    }

    /// The runtime library name the action embeds
    /// (`libclang_rt.asan_osx_dynamic.dylib`).
    #[must_use]
    pub const fn library(&self) -> &'static str {
        self.library
    }

    /// The runtime's `@toolchain/<rel>` token (the identity that rides the
    /// key side and the plan dumps).
    #[must_use]
    pub const fn runtime_token(&self) -> &PathToken {
        &self.runtime_token
    }
}

/// Plans one sanitizer runtime embed action (HM-45 A4): `runtime` is the
/// resolved toolchain path ([`crate::sanitizer_runtime_path`]); the
/// `@toolchain` token is derived from the runtime's clang-resource layout
/// (`usr/lib/clang/…`), so the key is R0-stable at every checkout root.
///
/// # Errors
///
/// [`CompileError::KeyInvalid`] when the runtime path does not carry the
/// clang-resource layout (`usr/lib/clang/<ver>/lib/darwin`).
///
/// # Panics
///
/// Only if the target or library name is empty, which no real target or
/// compiler-rt runtime reaches (the `ActionId` contract rejects empty
/// ids).
pub fn sanitizer_embed_action(
    root: &Path,
    target: &str,
    sanitizer: crate::flags::Sanitizer,
    runtime: &Path,
) -> CompileResult<SanitizerEmbedAction> {
    let runtime_str = runtime.display().to_string();
    let marker = "usr/lib/clang/";
    let marker_index = runtime_str
        .find(marker)
        .ok_or_else(|| CompileError::KeyInvalid {
            detail: format!(
                "the sanitizer runtime does not live under a clang resource dir: {runtime_str}"
            ),
        })?;
    let runtime_rel = runtime_str[marker_index..].to_owned();
    let library = sanitizer.runtime_library();
    let out_path = format!("build/{target}/{library}");
    let token = PathToken::toolchain(&runtime_rel).map_err(|error| CompileError::KeyInvalid {
        detail: error.to_string(),
    })?;
    let key = ActionKey::of(
        &KeyBuilder::new(Domain::Resource)
            .args([
                ArgToken::Lit("embed".to_owned()),
                ArgToken::Lit(target.to_owned()),
                ArgToken::Lit(sanitizer.flag().to_owned()),
                ArgToken::Path(token.clone()),
            ])
            .build(),
    );
    let id = ActionId::new(format!("embed:{target}/{library}"))
        .expect("target and library names are non-empty");
    Ok(SanitizerEmbedAction {
        id,
        key,
        sanitizer,
        library,
        runtime_token: token,
        runtime: runtime.to_path_buf(),
        out_path,
        root: root.to_path_buf(),
    })
}

impl Action for SanitizerEmbedAction {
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

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let out = self.root.join(&self.out_path);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                CompileError::OutputInvalid {
                    path: self.out_path.clone(),
                    detail: error.to_string(),
                }
                .diagnostic()
            })?;
        }
        std::fs::copy(&self.runtime, &out).map_err(|error| {
            CompileError::SanitizerRuntimeUnresolved {
                detail: format!("embedding {} failed: {error}", self.runtime.display()),
            }
            .diagnostic()
        })?;
        let payload = std::fs::read(&out).map_err(|error| {
            CompileError::OutputInvalid {
                path: self.out_path.clone(),
                detail: error.to_string(),
            }
            .diagnostic()
        })?;
        Ok(ActionOutput { payload })
    }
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
            jobs: 0,
            swift_module_closure: Vec::new(),
            root: root.clone(),
            driver: Arc::new(RecordingDriver(Mutex::new(Vec::new()))),
            toolchain_fingerprint: "t".to_owned(),
            sdk_fingerprint: None,
            sdk_root: None,
            sdk: None,
            settings_stack: None,
            toolchain_plugins: Vec::new(),
            link_backend: crate::flags::LinkBackend::Ld64,
            toolchain_dir: None,
            swift_incremental: crate::incremental::SwiftIncremental::Off,
            env_path: "/usr/bin:/bin".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            destination: None,
            arch: None,
            build_dir_prefix: None,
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
                module_inputs: Vec::new(),
                bridging_header: None,
                overlay: None,
                macro_plugins: Vec::new(),
                swift_module_deps: Vec::new(),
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

    #[test]
    fn toolchain_plugin_search_paths_ride_the_argv_but_not_the_key() {
        let root = std::env::temp_dir().join(format!("hbr-compile-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Sources/App")).expect("root");
        std::fs::write(root.join("Sources/App/main.swift"), b"let main = 1\n").expect("source");
        let toolchain = root.join("toolchain");
        let testing = toolchain.join("usr/lib/swift/host/plugins/testing");
        std::fs::create_dir_all(&testing).expect("plugin dir");
        let build = |toolchain_dir: Option<PathBuf>| {
            let config = CompileConfig {
                jobs: 0,
                swift_module_closure: Vec::new(),
                root: root.clone(),
                driver: Arc::new(RecordingDriver(Mutex::new(Vec::new()))),
                toolchain_fingerprint: "t".to_owned(),
                sdk_fingerprint: None,
                sdk_root: None,
                sdk: None,
                settings_stack: None,
                toolchain_plugins: Vec::new(),
                link_backend: crate::flags::LinkBackend::Ld64,
                toolchain_dir,
                swift_incremental: crate::incremental::SwiftIncremental::Off,
                env_path: "/usr/bin:/bin".to_owned(),
                platform: "macos".to_owned(),
                min_os: "13.0".to_owned(),
                destination: None,
                arch: None,
                build_dir_prefix: None,
            };
            swiftc_action(
                &config,
                &SwiftUnit {
                    module_name: "App".to_owned(),
                    sources: vec!["Sources/App/main.swift".to_owned()],
                    module_map: None,
                    imported_modules: Vec::new(),
                    min_os: "13.0".to_owned(),
                    platform: "macos".to_owned(),
                    settings: BTreeMap::new(),
                    parse_as_library: false,
                    num_threads: None,
                    module_inputs: Vec::new(),
                    bridging_header: None,
                    overlay: None,
                    macro_plugins: Vec::new(),
                    swift_module_deps: Vec::new(),
                },
            )
            .expect("unit builds")
        };
        let bare = build(None);
        let with_plugins = build(Some(toolchain));
        let flagged = with_plugins
            .argv()
            .windows(2)
            .any(|w| w[0] == "-plugin-path" && w[1] == testing.display().to_string());
        assert!(
            flagged,
            "the discovered host plugin dir rides the argv: {:?}",
            with_plugins.argv()
        );
        assert_eq!(
            bare.key(),
            with_plugins.key(),
            "the absolute toolchain path stays out of the key"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
