//! The A.11 CLI surface (HM-30, extended by HM-31): `hobereau doctor |
//! plan | build | clean | cache | verify | why | graph | diff | explain`
//! with the global flags `--repo`, `--json`, `--dry-run`, `--jobs`,
//! `--linker`, `--verify-cas`, `--verbose`, exit codes `0/1/2` and one
//! final JSON object on stdout with `--json`. The surface grows only
//! additively (A.11); the v0.1 row is now complete with HM-31's verify,
//! why, graph, diff and explain.

use std::collections::BTreeMap;
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use hbr_exec::{RealDriver, RecordingDriver, ToolDriver};
use hbr_link::BackendConfig;

use crate::build_diff;
use crate::config;
use crate::diff;
use crate::error::{CliError, CliResult};
use crate::explain;
use crate::graph::{self, GraphFormat};
use crate::init;
use crate::pipeline::{self, Pipeline};
use crate::preimage;
use crate::project;
use crate::query;
use crate::support;
use crate::test_cmd;
use crate::unstable;
use crate::verify;
use crate::version;
use crate::why;

/// The host classes `doctor --host` reports a ship path for (HM-102).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Host {
    /// A Linux host: the resource census against the limits registry.
    Linux,
}

/// The `--progress` modes the `tui` command accepts (HM-104 scope:
/// `--progress auto|tui|plain|json|ninja`); the spellings are the
/// `hbr-tui` mode names verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum ProgressArg {
    /// Detect by the TTY answer: dashboard on a TTY, plain lines on a
    /// non-TTY (A2).
    Auto,
    /// The full ratatui dashboard.
    Tui,
    /// Plain line mode without escape sequences.
    Plain,
    /// One schema-versioned JSON object.
    Json,
    /// `[k/n]` progress lines (ninja style).
    Ninja,
}

impl ProgressArg {
    /// The `hbr-tui` mode this argument selects.
    fn mode(self) -> hbr_tui::ProgressMode {
        match self {
            ProgressArg::Auto => hbr_tui::ProgressMode::Auto,
            ProgressArg::Tui => hbr_tui::ProgressMode::Tui,
            ProgressArg::Plain => hbr_tui::ProgressMode::Plain,
            ProgressArg::Json => hbr_tui::ProgressMode::Json,
            ProgressArg::Ninja => hbr_tui::ProgressMode::Ninja,
        }
    }
}

/// The `hobereau` command line (A.11). With no subcommand at all the
/// no-args status screen answers instead of a bare usage error (HM-116).
#[derive(Parser)]
#[command(
    name = "hobereau",
    version,
    about = "The Rust-native build orchestrator for Apple platforms",
    arg_required_else_help = true
)]
pub struct Cli {
    /// The subcommand to run.
    #[command(subcommand)]
    command: Command,
    /// The worktree root (A.11 global flags).
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    /// The output-mode flags (one flattened group: the pedantic bool
    /// budget counts them once as one concern, the surface is unchanged).
    #[command(flatten)]
    flags: OutputFlags,
    /// CI mode (HM-103): no interactive output, workflow-command
    /// annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY`
    /// is set; deterministic bytes, never ANSI-painted.
    #[arg(long, global = true)]
    ci: bool,
    /// Bounded scheduler concurrency; 0 means `num_cpus` (A.11).
    #[arg(long, global = true, value_name = "N")]
    jobs: Option<usize>,
    /// The §5.5 backend policy: auto | peregrine | ld64 (A.11).
    #[arg(long, global = true, value_name = "BACKEND")]
    linker: Option<String>,
    /// Re-execute cache-hit actions and compare digests (§5.2).
    #[arg(long, global = true)]
    verify_cas: Option<bool>,
    /// Run the build under the HM-119 chaos fault schedule (optional
    /// seed; development aid — the faults land through the real driver,
    /// cache and store seams and the cache integrity is swept after the
    /// run).
    #[arg(long, global = true, value_name = "SEED", num_args = 0..=1, default_missing_value = "0")]
    chaos: Option<u64>,
    /// HM-125: enable an experimental feature for this run (repeatable;
    /// `hobereau unstable list` names the registry). The `[unstable]
    /// features` table enables the same features repo-wide.
    #[arg(long, global = true, value_name = "FEATURE")]
    unstable: Vec<String>,
}

/// The global output-mode flags (A.11 surface): JSON, dry-run, verbose,
/// and the HM-103 CI mode. One flattened group — the surface is exactly
/// the A.11 flags plus `--ci`.
#[derive(clap::Args)]
struct OutputFlags {
    /// One final JSON object per command on stdout (A.11).
    #[arg(long, global = true)]
    json: bool,
    /// Emit the plan instead of building (`build --dry-run`).
    #[arg(long, global = true)]
    dry_run: bool,
    /// Print every tool invocation's deterministic record (the
    /// `RecordingDriver` log) to stderr after the command runs.
    #[arg(long, global = true)]
    verbose: bool,
}

/// The `unstable` operations (HM-125 A3).
#[derive(Subcommand)]
enum UnstableCommand {
    /// List the registered experimental features, their descriptions and
    /// their enabled state (the `--unstable` flags ∪ the `[unstable]`
    /// table).
    List,
}

/// The phase-1 command set (A.11 v0.1 surface — HM-30's commands plus
/// HM-31's verify, why, graph, diff and explain).
#[derive(Subcommand)]
enum Command {
    /// Probe the toolchain and report per-check diagnostics.
    Doctor {
        /// HM-45: add the flags catalog's per-target settings-coverage
        /// report (mapped vs not-supported settings) to the doctor JSON.
        #[arg(long)]
        settings_coverage: bool,
        /// HM-102: add the ship-path report for a host class — `linux`
        /// censuses the repo's resources against the limits registry.
        #[arg(long, value_enum)]
        host: Option<Host>,
        /// HM-116: apply the safe fixes after the report — the cache
        /// directory repair and the stale daemon socket cleanup — and
        /// report every check as `fix_applied` or `no_safe_fix`.
        /// Hardware and toolchain checks are never touched.
        #[arg(long)]
        fix: bool,
        /// HM-124: write the support bundle instead of the probe report —
        /// the manifest-first redacted zip (versions, probes, config,
        /// last journals, tokenized plan, system info) the user reviews
        /// before sending anything. Dispatches before the pipeline stage:
        /// the bundle must work on a broken project. Nothing is ever
        /// sent automatically.
        #[arg(long)]
        bundle: bool,
        /// HM-124: the directory the bundle (the manifest and the zip)
        /// lands in. Defaults to `support-bundle` in the current
        /// directory.
        #[arg(long, value_name = "DIR")]
        bundle_out: Option<String>,
        /// HM-124 A3: exclude a manifest entry non-interactively (repeat:
        /// `--exclude plan.json --exclude probes.json`). The excluded
        /// names ride the manifest's `excluded` list.
        #[arg(long, value_name = "PATH")]
        exclude: Vec<String>,
    },
    /// Print the prefilled, non-sensitive issue URL (HM-124): the kind,
    /// the title, the version and the OS ride the query — never a path,
    /// a username or a secret. The support bundle attaches the detail;
    /// nothing is ever sent automatically.
    Issue {
        /// The issue kind (`bug`, `feature` — free text the template
        /// names).
        #[arg(long, default_value = "bug")]
        kind: String,
        /// The issue title (one line).
        #[arg(long)]
        title: String,
    },
    /// The unstable tier (HM-125 A3): list the registered experimental
    /// features and their gate state. The features themselves are
    /// reachable only behind the gates the list documents.
    Unstable {
        /// The unstable operation.
        #[command(subcommand)]
        command: UnstableCommand,
    },
    /// Emit the deterministic plan dump (compile, link, bundle). The
    /// HM-122 A1 `--target` filter re-roots the plan at the target's
    /// transitive closure — only the closure loads, and the instrumented
    /// count rides the report's `load` field.
    Plan {
        /// Plan only the named target's transitive dependency closure.
        #[arg(long, value_name = "TARGET")]
        target: Option<String>,
    },
    /// Compile, link and assemble the project (HM-55 slice b: the v0.2
    /// selection flags re-root the build, `--target` filters it and the
    /// tuple feeds the settings context; `--print-commands` and
    /// `--result-json` report the executed argv and the final object).
    Build {
        /// The v0.2 project selection flags.
        #[command(flatten)]
        selection: SelectionArgs,
        /// Print every executed tool invocation's argv, one line each, on
        /// stderr after the run (the `RecordingDriver` log; cached
        /// actions print nothing).
        #[arg(long)]
        print_commands: bool,
        /// Write the final JSON result object to PATH (atomically).
        #[arg(long, value_name = "PATH")]
        result_json: Option<String>,
        /// The build profile (HM-60 A2): `default` or `dev-loop`. The
        /// `dev-loop` preset injects `Onone` + batch-mode incremental
        /// compilation + no dSYM + only the active arch into the settings
        /// stack's CLI layer — the inner-loop single-file fast path.
        #[arg(long, value_name = "PROFILE", default_value = "default")]
        profile: String,
        /// Render the per-phase timing breakdown (scan, compile, link,
        /// bundle, sign) from the journal after the build (HM-60 A3).
        #[arg(long)]
        timing: bool,
        /// Watch the repo and rebuild on change (HM-57 A4): the build runs
        /// as a cancellable subprocess; a relevant file change cancels the
        /// in-flight build and restarts it. Persists until a build fails.
        #[arg(long)]
        watch: bool,
    },
    /// Remove `<repo>/build` and `<repo>/.hobereau`.
    Clean,
    /// Inspect and maintain the global content-addressed cache.
    Cache {
        /// The cache operation.
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// CI integrations (HM-103): emit provider configs (`ci init`).
    Ci {
        /// The CI operation.
        #[command(subcommand)]
        command: CiCommand,
    },
    /// Rebuild in a scratch checkout at a different path and diff the
    /// output digests (R0); exits 1 when a target differs (A4).
    Verify,
    /// Explain the reason chain for a target, file or action.
    Why {
        /// The target name, repo-relative file or action id.
        #[arg(value_name = "TARGET|FILE|ACTION")]
        query: String,
        /// HM-109: invert the question — why did this NOT rebuild. The
        /// answer names each matched action's latest verdict (`cached`
        /// with the serving tier, or `ran` with its recorded reason); an
        /// unmatched query answers `matched: false` honestly.
        #[arg(long)]
        not: bool,
    },
    /// Render the compile-action DAG.
    Graph {
        /// The render format.
        #[arg(long, value_enum, default_value_t = GraphFormat::Json)]
        format: GraphFormat,
    },
    /// Compare two artifacts: two Mach-O files or two bundle directories.
    Diff {
        /// The first artifact (repo-relative).
        #[arg(value_name = "A")]
        a: String,
        /// The second artifact (repo-relative).
        #[arg(value_name = "B")]
        b: String,
    },
    /// Compare two recorded builds' journals (HM-109 A3): the added,
    /// removed and changed actions with reasons and durations.
    DiffBuilds {
        /// The first build id (a journal under the cache directory).
        #[arg(value_name = "A")]
        a: String,
        /// The second build id.
        #[arg(value_name = "B")]
        b: String,
    },
    /// Print the long-form documentation of a diagnostic code.
    Explain {
        /// The code, e.g. `HBR-0903`.
        #[arg(value_name = "CODE")]
        code: String,
    },
    /// Resolve `SwiftPM` dependency versions into `Package.resolved`
    /// (HM-51): builds never resolve implicitly, this command owns the
    /// solve.
    Resolve {
        /// Re-solve these package identities even when a valid pin
        /// exists (`--update pkg`).
        #[arg(long, value_name = "PKG")]
        update: Vec<String>,
        /// Resolve from the recorded pins only; zero network I/O.
        #[arg(long)]
        offline: bool,
    },
    /// Detect the project inputs at PATH and write the minimal
    /// schema-valid `hobereau.toml` plus the `.gitignore` entries (HM-54
    /// A1); an existing manifest is never overwritten without `--force`.
    /// Runs before the pipeline stage: the directory carries no manifest
    /// yet by definition.
    Init {
        /// The directory to initialize (default: the current directory).
        #[arg(value_name = "PATH")]
        path: Option<String>,
        /// Overwrite an existing `hobereau.toml` (HM-54 A1).
        #[arg(long)]
        force: bool,
    },
    /// Analyze the project inputs at PATH and report every unsupported
    /// feature with its HBR code, planned milestone and workaround, plus
    /// the readiness score (HM-54 A2/A3). Runs before the pipeline stage:
    /// a foreign project carries no manifest yet.
    ImportReport {
        /// The directory to analyze (default: the current directory).
        #[arg(value_name = "PATH")]
        path: Option<String>,
    },
    /// List the selected project's targets, configurations and schemes
    /// (HM-55 A2): stable and schema-versioned (`hobereau-list-v1`).
    List {
        /// The v0.2 project selection flags.
        #[command(flatten)]
        selection: SelectionArgs,
    },
    /// Show the resolved build settings of one (project, target,
    /// configuration, sdk) tuple (HM-55 A1) through the real settings
    /// engine; `--oracle PATH` checks the rendering against a recorded
    /// capture.
    ShowSettings {
        /// The v0.2 project selection flags.
        #[command(flatten)]
        selection: SelectionArgs,
        /// The oracle capture fixture (settings-oracle-capture-v1) to
        /// check the rendered settings against.
        #[arg(long, value_name = "PATH")]
        oracle: Option<String>,
    },
    /// Run the project's tests (HM-107 A3): `test --list` emits the
    /// `hobereau-test-list-v1` document the editors' Test Explorer reads
    /// (targets over the real lowering, cases from the recorded
    /// swift-testing streams); plain `test` spawns the real `swift test`
    /// runner through the sanctioned seam and reports results from the
    /// event stream (`hobereau-test-run-v1`).
    Test {
        /// The v0.2 project selection flags.
        #[command(flatten)]
        selection: SelectionArgs,
        /// List the collected tests instead of running them.
        #[arg(long)]
        list: bool,
    },
    /// The resident daemon surface (HM-56, A.11 v0.3): `status` prints the
    /// `daemon-status-v1` document, `stop` asks the daemon to exit and
    /// `logs` serves the lifecycle ring.
    Daemon {
        /// The daemon operation.
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// The compilation-cache proxy surface (HM-62, A.11 v0.3): `cas proxy`
    /// prints the proxy's backing-store status over the real `hbr-cas`
    /// store; `cas gc` runs the proxy's mark-sweep GC over that store
    /// (HM-62 A4: "GC ... apply"); `xcode-env` prints the
    /// `COMPILATION_CACHE_*` build settings that route xcodebuild at the
    /// proxy socket (the FENCE holds: no Xcode project modification,
    /// ADR-0024).
    Cas {
        /// The proxy operation.
        #[command(subcommand)]
        command: CasCommand,
    },
    /// Turn a recorded journal into answers (HM-64, A.11 v0.3): the
    /// `profile-report-v1` document — the critical path (A1), the cache
    /// savings (A2) and the what-if replay (A4) — plus the
    /// self-contained `--html` report and the `profile-diff-v1`
    /// comparison (`--diff BEFORE`).
    Profile {
        /// The NDJSON journal a build wrote (any path the journal
        /// reader parses).
        #[arg(value_name = "JOURNAL")]
        journal: String,
        /// The what-if job count (the default is 1 — the serial replay
        /// the pin names).
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        /// Write the self-contained HTML report to PATH.
        #[arg(long, value_name = "PATH")]
        html: Option<String>,
        /// Diff against the BEFORE journal (A = BEFORE, B = JOURNAL).
        #[arg(long, value_name = "JOURNAL", conflicts_with = "html")]
        diff: Option<String>,
    },
    /// Print the `COMPILATION_CACHE_*` build settings that route xcodebuild
    /// at the compilation-cache proxy socket (HM-62, ADR-0024 §"Decision"
    /// 4: the FENCE holds — no Xcode project modification, only build
    /// settings; the user wires them).
    XcodeEnv,
    /// Import a user-supplied Apple SDK or Xcode archive into the
    /// content-fingerprinted cache (HM-101, ADR-0031). The FENCE holds in
    /// the surface too: `sdk` carries an import verb and no export verb.
    Sdk {
        /// The sdk operation.
        #[command(subcommand)]
        command: SdkCommand,
    },
    /// The terminal dashboard (HM-104, A.11 v0.8): replays a recorded
    /// journal with proportional timing (A4), attaches to the running
    /// daemon, or renders the plain/json/ninja fallbacks (A2); the
    /// cancel key ends the session with the documented interrupted code
    /// (A3).
    Tui {
        /// The recorded journal to replay (schema-1 NDJSON).
        #[arg(long, value_name = "JOURNAL")]
        replay: Option<String>,
        /// Attach to the running daemon's status over its socket.
        #[arg(long)]
        attach: bool,
        /// The replay speed multiplier (10 = 10x).
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        /// The progress output mode (A2: a non-TTY auto falls back to
        /// plain lines without escape sequences).
        #[arg(long, value_enum, default_value_t = ProgressArg::Auto)]
        progress: ProgressArg,
    },
    /// The Build Server Protocol server (HM-106): serves the JSON-RPC
    /// surface SourceKit-LSP speaks over stdio until `shutdown`/`exit`.
    /// A BSP client spawns it through the discovery files the root
    /// carries.
    Bsp,
    /// Export the clangd compilation database (HM-106 A4): every
    /// C-family TU of the real target table, each argv the real factory
    /// output with tokens resolved, validated and written atomically.
    Compdb {
        /// The output path (default `build/compile_commands.json` under
        /// the root).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
    },
    /// Generate the deterministic `.xcodeproj` for the selected project
    /// (HM-110): synchronized folders over the real target table, the
    /// `hobereau` external build target and one shared scheme per
    /// native target. Xcode becomes the viewer/debugger; builds stay
    /// hobereau's. Regeneration is byte-identical, so `--check` refuses
    /// a drift (`HBR-2502`) instead of writing.
    Generate {
        /// Verify the on-disk project matches a fresh generation
        /// instead of writing; a byte mismatch refuses typed (exit 1).
        #[arg(long)]
        check: bool,
    },
    /// The `xcodebuild` compatibility shim (HM-111): the raw
    /// xcodebuild argv rides verbatim — the single-dash surface never
    /// reaches clap's parser. The recorded markers and exit codes, the
    /// query surfaces over the real lowering, and the opt-in
    /// `--install-shim PATH` (the fence: no silent installation) live
    /// in the `hbr_cli::xcodebuild` runner.
    Xcodebuild {
        /// The xcodebuild argv, captured verbatim.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "XCODEBUILD_ARGV"
        )]
        args: Vec<String>,
    },
    /// The out-of-process plugin surface (HM-112, A.11 v0.8): `plugin
    /// add <url>@<digest>` pins an audited local binary into
    /// `hobereau.toml` (never a download — remote schemes refuse typed)
    /// and `plugin list` prints the declared plugins as the
    /// `plugin-list-v1` document.
    Plugin {
        /// The plugin operation.
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// The documentation front end (HM-114): `doc build` plans and runs
    /// the symbol-graph extraction and `docc convert` actions through the
    /// process seam (the typed `HBR-0633` probe refusal on a host without
    /// docc) and applies the deterministic static-hosting transform under
    /// `--base-path`; `doc preview` hands the real `docc preview` argv to
    /// the driver in the foreground (docc's own local server — the FENCE:
    /// no hosting service).
    Doc {
        /// The documentation operation.
        #[command(subcommand)]
        command: DocCommand,
    },
    /// The HM-116 completion surfaces: `complete <shell>` prints the
    /// static script for one of the five shells (generated over this
    /// exact command tree) and `complete-words -- <words>` answers the
    /// dynamic value completion — targets, schemes and destinations from
    /// the real project lowering. Both dispatch before the pipeline
    /// stage; completion never errors.
    Complete {
        /// The shell whose script to print.
        #[arg(value_enum)]
        shell: clap_complete::shells::Shell,
    },
    /// The dynamic completion entry point the shells call back into: the
    /// words so far (the last one is the partial being completed), the
    /// candidates one per line on stdout.
    CompleteWords {
        /// The command words so far, captured verbatim after `--`.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "WORDS"
        )]
        words: Vec<String>,
    },
    /// The layered-configuration surface (HM-116): `config get`,
    /// `config set` (validate, then write the user layer atomically),
    /// `config edit` (spawn `$EDITOR` over the user config) and
    /// `config list`. Dispatches before the pipeline stage.
    Config {
        /// The config operation.
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Print the `hobereau-env-v1` environment report (HM-116): versions,
    /// resolved paths, daemon socket, effective config values and the
    /// network policy. Zero subprocesses, zero network.
    Env,
    /// The explicit upgrade surface (HM-116): check the latest release
    /// (the one networked command) and, under `--apply`, download the
    /// host archive through the sanctioned seam and replace the running
    /// binary atomically. Nothing downloads without `--apply`.
    Upgrade {
        /// Download the release archive for this host and replace the
        /// running binary atomically (the check alone never downloads).
        #[arg(long)]
        apply: bool,
    },
}

/// The HM-116 config operations over the layered configuration: the
/// writes ride the user layer only (`~/.config/hobereau/config.toml`);
/// the manifest and the `HBR_*` env keep their precedence.
#[derive(Subcommand)]
enum ConfigCommand {
    /// Print the effective value of one writable key and the layer that
    /// won (`config get build.jobs`).
    Get {
        /// The dotted config key.
        #[arg(value_name = "KEY")]
        key: String,
    },
    /// Validate the value against the key's schema by resolving the stack
    /// with it, then write the user layer through the atomic seam.
    Set {
        /// The dotted config key.
        #[arg(value_name = "KEY")]
        key: String,
        /// The value text (rendered by the key's schema).
        #[arg(value_name = "VALUE")]
        value: String,
    },
    /// Spawn `$EDITOR` (or `VISUAL`) over the user config file through
    /// the sanctioned process seam; a missing editor refuses typed.
    Edit,
    /// Print every writable key with its effective value and origin.
    List,
}

/// The HM-114 documentation operations: build runs the actions to the
/// output tree (plus the hosting transform), preview runs docc's own
/// preview server over the built catalog.
#[derive(Subcommand)]
enum DocCommand {
    /// Plan and run the documentation actions for one target to
    /// `build/docs/<target>`, optionally rewriting the output tree for
    /// static hosting under `--base-path`.
    Build {
        /// The target to document (the doc actions are per-target).
        #[arg(long)]
        target: String,
        /// The static hosting base path (a rooted URL prefix, e.g.
        /// `/docs`); the transform is validated (`HBR-0636`) before any
        /// tree is touched.
        #[arg(long)]
        base_path: Option<String>,
        /// Synthesize a minimal catalog when the target has none
        /// (symbol-graph-only docs, HM-114 A3).
        #[arg(long)]
        symbol_graph_only: bool,
    },
    /// Run the extraction half, then docc's own preview server over the
    /// built catalog in the foreground.
    Preview {
        /// The target to document.
        #[arg(long)]
        target: String,
        /// Synthesize a minimal catalog when the target has none.
        #[arg(long)]
        symbol_graph_only: bool,
    },
}

/// The HM-112 plugin operations: the add verb writes the digest-pinned
/// declaration (the user vendors the binary and computes the digest —
/// hobereau never auto-downloads); list reads the declarations back.
#[derive(Subcommand)]
enum PluginCommand {
    /// Pin an audited local plugin binary into `hobereau.toml` as
    /// `[plugins.<name>]`: the actual BLAKE3 digest of the binary must
    /// equal the pinned one (fail closed, `HBR-2202`) and a
    /// already-declared name refuses (`HBR-2201`).
    Add {
        /// The `<url>@<digest>` spec: a local path or `file://` url plus
        /// the pinned 64-hex BLAKE3 digest.
        #[arg(value_name = "URL@DIGEST")]
        spec: String,
        /// The plugin's name (default: the binary's file stem).
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
    },
    /// Print the `plugin-list-v1` document over the parsed
    /// `[plugins.*]` tables.
    List,
}

/// The HM-101 sdk operations (ADR-0031 §"Consequences"): the import verb
/// only — no export, no download, no bundling surface exists.
#[derive(Subcommand)]
enum SdkCommand {
    /// Import an `Xcode.xip`, `Xcode.app` or SDK archive into the
    /// content-fingerprinted cache directory the archive's own digest
    /// names (HM-101 A1). Prints the `sdk-import-v1` report; a re-import
    /// of the same archive is a recorded no-op.
    Import {
        /// Path to the archive file the user supplies.
        #[arg(value_name = "ARCHIVE")]
        archive: String,
    },
}

/// The HM-56 daemon operations (A.11 v0.3 surface, additive).
#[derive(Subcommand)]
enum DaemonCommand {
    /// Print the running daemon's `daemon-status-v1` document (auto-spawns
    /// the daemon when none is running, so the surface always answers).
    Status,
    /// Ask the daemon to exit cleanly (no stale socket or lock).
    Stop,
    /// Serve the daemon's lifecycle log ring.
    Logs {
        /// How many lines to serve.
        #[arg(long, default_value_t = 50)]
        tail: usize,
    },
}

/// The HM-62 compilation-cache proxy operations (A.11 v0.3 surface,
/// additive). Slice a lands `proxy` (status): the backing-store status over
/// the real `hbr-cas` store. Slice b (A4) lands `gc`: the mark-sweep GC
/// over that store ("GC ... apply"). The daemon slice lands `serve`: the
/// LLVM `RemoteCacheProto` gRPC server over the real Unix domain socket
/// (ADR-0024 §"Decision" 3), serving until terminated; the real
/// `xcodebuild` exchange over that socket stays the T3 macOS seam.
#[derive(Subcommand)]
enum CasCommand {
    /// Print the proxy's backing-store status (the real `hbr-cas` action
    /// cache and content store the proxy fronts, ADR-0024 §2).
    Proxy,
    /// Run the proxy's mark-sweep GC over the real `hbr-cas` content store
    /// and print the `casproxy-gc-v1` sweep report (HM-62 A4: "GC ...
    /// apply"). Marks every content blob referenced by an action-cache
    /// manifest, sweeps the rest through the real `CasStore::
    /// mark_sweep_content` (HM-10).
    Gc,
    /// Serve the LLVM `RemoteCacheProto` daemon (ADR-0024 §"Decision" 3:
    /// "The proxy is a local Unix-socket gRPC server, the shape Tuist and
    /// Bitrise both use"): binds the real tonic server over the socket,
    /// prints the `casproxy-serve-v1` startup document as the one JSON
    /// line and serves until terminated. xcodebuild points at the socket
    /// through `xcode-env`'s `COMPILATION_CACHE_REMOTE_SERVICE_PATH` (the
    /// FENCE holds — no Xcode project modification).
    Serve {
        /// The Unix socket path the daemon binds (an existing path fails
        /// the bind — the daemon never unlinks another process's socket).
        #[arg(long, value_name = "PATH")]
        socket: PathBuf,
    },
}

/// The v0.2 project selection flags (HM-55): the `xcodebuild` shape
/// rendered as the A.11 long flags — exactly one project selector
/// (or none: the `--repo` root), then the scheme/target/configuration/
/// destination/sdk/arch filters.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct SelectionArgs {
    /// The workspace selector (`-workspace PATH`).
    #[arg(long, value_name = "PATH")]
    workspace: Option<String>,
    /// The project selector (`-project PATH`).
    #[arg(long, value_name = "PATH")]
    project: Option<String>,
    /// The package selector (`-package PATH`).
    #[arg(long, value_name = "PATH")]
    package: Option<String>,
    /// The scheme filter (`-scheme SCHEME`).
    #[arg(long, value_name = "SCHEME")]
    scheme: Option<String>,
    /// The target filter (`-target TARGET`).
    #[arg(long, value_name = "TARGET")]
    target: Option<String>,
    /// The configuration filter (`-configuration CONFIG`).
    #[arg(long, value_name = "CONFIG")]
    configuration: Option<String>,
    /// The destination specifier (`-destination SPEC`).
    #[arg(long, value_name = "SPEC")]
    destination: Option<String>,
    /// The SDK selector (`-sdk SDK`).
    #[arg(long, value_name = "SDK")]
    sdk: Option<String>,
    /// The architecture selector (`-arch ARCH`).
    #[arg(long, value_name = "ARCH")]
    arch: Option<String>,
}

impl SelectionArgs {
    /// Converts the parsed flags into the [`crate::query::Selection`].
    #[must_use]
    pub fn into_selection(self) -> crate::query::Selection {
        crate::query::Selection {
            workspace: self.workspace,
            project: self.project,
            package: self.package,
            scheme: self.scheme,
            target: self.target,
            configuration: self.configuration,
            destination: self.destination,
            sdk: self.sdk,
            arch: self.arch,
            oracle: None,
        }
    }
}

/// The `cache` subcommands (HM-10's stats/gc/verify APIs at the CLI level,
/// HM-103's prefetch).
#[derive(Subcommand, Debug, Clone)]
pub enum CacheCommand {
    /// The store's blob count and byte total.
    Stats,
    /// Sweep blobs no repo state or action-cache manifest references.
    Gc,
    /// Re-hash every referenced content blob; mismatches are quarantined.
    Verify,
    /// Download the action-entry blobs for a plan's keys in parallel and
    /// report coverage (HM-103 A4). HM-125: `--remote URL` fetches the
    /// missing keys through the real remote CAS tier (the REAPI HTTP
    /// client), reachable only behind the `remote-cache` unstable gate.
    Prefetch {
        /// The plan document (`hobereau plan --json` wrote it).
        #[arg(long, value_name = "PATH")]
        plan: std::path::PathBuf,
        /// The remote CAS base URL (`http://127.0.0.1:8080`). Refuses
        /// typed (`HBR-0934`) unless the `remote-cache` feature is
        /// enabled via `--unstable` or the `[unstable]` table.
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
    },
    /// The cache-miss doctor (HM-109 A2/A4): fold the recorded journals'
    /// key-preimage events into a bounded ring per action id, name the
    /// differing preimage field between consecutive keys of the same
    /// action id and report absolute-path leakage with the argv index.
    Doctor,
}

/// The `ci` subcommands (HM-103): the provider config emitter.
#[derive(Subcommand, Debug, Clone, Copy)]
pub enum CiCommand {
    /// Write the provider's config files into the worktree (an existing
    /// file whose bytes would change refuses typed; a re-run over the
    /// same bytes is a no-op).
    Init {
        /// The CI provider.
        #[arg(value_enum)]
        provider: crate::ci::Provider,
    },
}

/// The A.11 command tree exactly as clap builds it (HM-116): the
/// completions and man pages generate over this definition, so they
/// follow the surface automatically and can never drift from what the
/// parser accepts.
#[must_use]
pub fn command_tree() -> clap::Command {
    Cli::command()
}

/// Runs one argv slice against the A.11 surface and returns the exit code
/// (`0` ok, `1` failure, `2` usage). `driver` overrides the §5.4 seam for
/// tests; `env` overrides the process env the same way. Human output goes
/// to stderr; `--json` prints the one final JSON object to stdout.
///
/// # Errors
///
/// [`CliError::Usage`] for flag values the A.11 surface rejects before the
/// pipeline runs; pipeline errors ride through unchanged.
pub fn run_argv(
    argv: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<i32> {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    run_argv_with_output(argv, driver, env, &mut out, &mut err)
}

/// [`run_argv`] with injectable output streams: the same surface, exit
/// codes and JSON contract, with stdout/stderr captured by the caller
/// (the T2 goldens and the A3 pin assert on them).
///
/// # Errors
///
/// [`CliError::Usage`] as in [`run_argv`].
pub fn run_argv_with_output(
    argv: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> CliResult<i32> {
    // HM-56: the auto-spawned daemon runs THIS binary with the serve env
    // hook set — run the serve loop instead of dispatching commands. The
    // serve process inherits the client's env map, so the knobs (socket
    // dir, idle budget, protocol version) agree on both halves.
    let serve_env: BTreeMap<String, String> =
        env.cloned().unwrap_or_else(|| std::env::vars().collect());
    if hbr_daemon::DaemonEnv::from_map(&serve_env).serve {
        return hbr_daemon::serve_from_env(&serve_env)
            .map_err(|error| CliError::Failure(error.diagnostic()));
    }
    // HM-116: `help [topic]` renders the long-form topic pages (and a
    // subcommand name renders that subcommand's own help) before clap
    // parses — the topics live outside the command tree on purpose, so
    // they can document the surface without being commands.
    if argv.get(1).is_some_and(|word| *word == "help") {
        return Ok(help_dispatch(argv, out, err));
    }
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(clap_error) => return Ok(render_clap_error(argv, &clap_error, &serve_env, out, err)),
    };
    // The --linker flag is usage-level (exit 2) before the config stage
    // resolves: the value must be one of auto | peregrine | ld64. The
    // error maps to its exit code here, not through `?` — usage errors
    // are command outcomes, not aborts.
    if let Some(value) = cli.linker.as_deref()
        && value.parse::<BackendConfig>().is_err()
    {
        let error = CliError::Usage {
            detail: format!("--linker {value:?} is not one of auto | peregrine | ld64"),
        };
        let _ = writeln!(err, "{}", error.diagnostic().message());
        return Ok(error.exit_code());
    }
    // HM-103: `--ci` and `--watch` are opposed modes — the watcher is the
    // interactive surface, CI mode is the non-interactive one. The argv
    // refuses at usage level, never a silent override.
    if cli.ci
        && let Command::Build { watch: true, .. } = cli.command
    {
        let error = CliError::Usage {
            detail: "--ci disables interactive output; build --watch is the interactive surface"
                .to_owned(),
        };
        let _ = writeln!(err, "{}", error.diagnostic().message());
        return Ok(error.exit_code());
    }
    // HM-116: explain reads only the diagnostic registry — no project, no
    // pipeline. Dispatching it here means `hobereau explain HBR-0401`
    // answers even when the manifest is exactly what is broken, and the
    // iterate-the-registry pin runs 500+ lookups without a project load
    // each.
    if let Command::Explain { code } = &cli.command {
        let value = explain::explain(code);
        return Ok(finish_result(&cli, value, &serve_env, out, err));
    }
    // HM-54: the onboarding commands dispatch BEFORE the pipeline stage —
    // they serve directories that carry no manifest yet (init creates one;
    // import-report analyzes a foreign project). Their human output goes
    // straight to stderr here, and the machine value rides the same
    // one-final-JSON contract as every other command.
    if let Some(code) = run_onboarding(&cli, out, err) {
        return Ok(code);
    }
    // HM-56/HM-62: the daemon, cas-proxy and xcode-env surfaces dispatch
    // before the pipeline stage — they answer in a directory that carries
    // no manifest (the daemon fronts the resident process; the proxy fronts
    // the global cache, not the repo's pipeline; ADR-0024 §"Decision" 4).
    if let Some(code) = pre_pipeline_dispatch(&cli, &serve_env, env, driver.as_ref(), out, err) {
        return Ok(code);
    }
    let driver_injected = driver.is_some();
    let (pipeline, recording) = match pipeline_from(&cli, driver, env) {
        Ok(pair) => pair,
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            return Ok(error.exit_code());
        }
    };
    let result = match &cli.command {
        Command::Doctor {
            settings_coverage,
            host,
            fix,
            ..
        } => pipeline::doctor_with_host(
            &pipeline,
            *settings_coverage,
            *host == Some(Host::Linux),
            match (*fix, cli.flags.dry_run) {
                (false, _) => pipeline::DoctorFix::Report,
                (true, false) => pipeline::DoctorFix::Apply,
                (true, true) => pipeline::DoctorFix::DryRun,
            },
        ),
        Command::Plan { target } => pipeline::plan_with_selection(
            &pipeline,
            &crate::query::Selection {
                target: target.clone(),
                ..crate::query::Selection::default()
            },
        ),
        // The `build --dry-run` plan: the build's own selection re-roots
        // it (HM-122 A1: a scoped build plans its closure).
        Command::Build { selection, .. } if cli.flags.dry_run => {
            pipeline::plan_with_selection(&pipeline, &selection.clone().into_selection())
        }
        Command::Build {
            selection,
            print_commands: _,
            result_json,
            profile,
            timing,
            watch,
        } => {
            // HM-57 A4: `build --watch` runs the build as a cancellable
            // subprocess under a real notify watcher; a relevant file change
            // cancels the in-flight build and restarts it (the watch loop
            // owns the rebuild decision). The injected-driver test surface
            // never takes this path (it owns the in-process build).
            if *watch && !driver_injected {
                return Ok(run_build_watch(&pipeline, argv, &serve_env, out, err));
            }
            // HM-56 A1: a compatible daemon hosts the build; a missing or
            // incompatible one falls back to the identical in-process
            // build below (the consult is skipped for injected drivers —
            // the in-process test surface owns those).
            if let Some(exit) = consult_daemon_build(&pipeline, argv, driver_injected, out, err) {
                return Ok(exit);
            }
            let selected = selection.clone().into_selection();
            // HM-60 A2: the `--profile` value is usage-level (exit 2)
            // before the pipeline runs: an unknown profile rejects the
            // build at the surface, never a silent default.
            let profile = match parse_profile(profile, err) {
                Ok(profile) => profile,
                Err(exit) => return Ok(exit),
            };
            pipeline::build_selected(
                &pipeline,
                &selected,
                result_json.as_deref().map(std::path::Path::new),
                profile,
                *timing,
                err,
            )
        }
        Command::Clean => pipeline::clean(&pipeline),
        Command::Cache {
            command: CacheCommand::Stats,
        } => pipeline::cache_stats(&pipeline),
        Command::Cache {
            command: CacheCommand::Gc,
        } => pipeline::cache_gc(&pipeline),
        Command::Cache {
            command: CacheCommand::Verify,
        } => pipeline::cache_verify(&pipeline),
        Command::Cache {
            command: CacheCommand::Prefetch { plan, remote },
        } => crate::ci::cache_prefetch(&pipeline, plan, remote.as_deref(), &cli.unstable),
        Command::Cache {
            command: CacheCommand::Doctor,
        } => preimage::cache_doctor(&pipeline),
        Command::Ci {
            command: CiCommand::Init { provider },
        } => crate::ci::ci_init(&pipeline.root, *provider),
        Command::Verify => verify::verify(&pipeline),
        Command::Why { query, not } => why::why(&pipeline, query, *not),
        Command::Graph { format } => graph::graph(&pipeline, *format),
        Command::Diff { a, b } => diff::diff(&pipeline, a, b),
        Command::DiffBuilds { a, b } => build_diff::diff_builds(&pipeline, a, b),
        // HM-116: explain dispatches before the pipeline stage (it reads
        // only the registry) — this arm stays for the match's
        // exhaustiveness only and is unreachable.
        Command::Explain { code } => explain::explain(code),
        // HM-124: `issue` dispatches before the pipeline stage (it prints
        // the prefilled URL from constants); this arm keeps the match
        // exhaustive and is unreachable.
        Command::Issue { .. } => Err(CliError::Usage {
            detail: "the issue surface dispatches before the pipeline stage".to_owned(),
        }),
        // HM-125: `unstable` dispatches before the pipeline stage (it
        // answers from the registry); this arm keeps the match
        // exhaustive and is unreachable.
        Command::Unstable { .. } => Err(CliError::Usage {
            detail: "the unstable surface dispatches before the pipeline stage".to_owned(),
        }),
        // HM-116: the polish surfaces dispatch before the pipeline stage
        // too (the pre-pipeline dispatch above owns them); these arms
        // keep the match exhaustive and are unreachable.
        Command::Complete { .. }
        | Command::CompleteWords { .. }
        | Command::Config { .. }
        | Command::Env
        | Command::Upgrade { .. } => Err(CliError::Usage {
            detail: "the completions, config, env and upgrade surfaces dispatch before the \
                     pipeline stage"
                .to_owned(),
        }),
        Command::Resolve { update, offline } => project::resolve(&pipeline, update, *offline),
        Command::List { selection } => query::list(&pipeline, &selection.clone().into_selection()),
        Command::Test { selection, list } => {
            let selected = selection.clone().into_selection();
            if *list {
                test_cmd::test_list(&pipeline, &selected)
            } else {
                test_cmd::test_run(&pipeline, &selected)
            }
        }
        Command::ShowSettings { selection, oracle } => {
            show_settings_selected(&pipeline, selection, oracle.as_ref())
        }
        // Unreachable in practice: the pre-pipeline dispatch above returned
        // for both onboarding commands and the daemon surface; the match
        // stays exhaustive without inventing a panic path.
        Command::Init { .. } | Command::ImportReport { .. } | Command::Daemon { .. } => {
            Err(pre_pipeline_only(
                "the onboarding and daemon commands dispatch before the pipeline stage",
            ))
        }
        // HM-62: the cas proxy and xcode-env surfaces dispatch before the
        // pipeline stage too (the global cache, not the repo's pipeline).
        // HM-64: the profile surface likewise (the journal path comes
        // from argv, the pipeline never runs). HM-101: the sdk surface
        // likewise (the cache root is the user's global cache). HM-104:
        // the tui surface likewise (the journal path and the daemon
        // socket come from argv).
        Command::Cas { .. }
        | Command::XcodeEnv
        | Command::Profile { .. }
        | Command::Sdk { .. }
        | Command::Tui { .. }
        | Command::Bsp
        | Command::Compdb { .. }
        | Command::Generate { .. }
        | Command::Xcodebuild { .. }
        | Command::Plugin { .. }
        | Command::Doc { .. } => Err(pre_pipeline_only(
            "the cas, xcode-env, profile, sdk, tui, bsp, compdb, generate, xcodebuild, plugin and doc commands dispatch before the pipeline stage",
        )),
    };
    // The post-command drains: the progress buffer (suppressed under
    // `--ci` — HM-103 A2 disables interactive output), the `--verbose`
    // NDJSON log and the `build --print-commands` argv lines (HM-55 b).
    drain_outputs(&cli, &pipeline, recording.as_ref(), err);
    Ok(finish_result(&cli, result, &serve_env, out, err))
}

/// The `ShowSettings` dispatch: the selection carries its oracle
/// preference. Extracted from `run_argv_with_output` to keep the
/// dispatch under the clippy line budget.
fn show_settings_selected(
    pipeline: &Pipeline,
    selection: &SelectionArgs,
    oracle: Option<&String>,
) -> CliResult<serde_json::Value> {
    let mut selected = selection.clone().into_selection();
    selected.oracle.clone_from(&oracle.cloned());
    query::show_settings(pipeline, &selected)
}

/// The orchestrational refusal for a command that the pre-pipeline
/// dispatch already handled (unreachable in practice; the match stays
/// exhaustive without inventing a panic path).
fn pre_pipeline_only(detail: &str) -> CliError {
    CliError::Orchestration {
        detail: detail.to_owned(),
    }
}

/// The command's surface name for the `--ci` step summary heading (the
/// A.11 verb spellings, hyphenated where the surface hyphenates).
fn command_label(command: &Command) -> &'static str {
    match command {
        Command::Doctor { .. } => "doctor",
        Command::Issue { .. } => "issue",
        Command::Unstable { .. } => "unstable",
        Command::Plan { target: _ } => "plan",
        Command::Build { .. } => "build",
        Command::Clean => "clean",
        Command::Cache { .. } => "cache",
        Command::Ci { .. } => "ci",
        Command::Verify => "verify",
        Command::Why { .. } => "why",
        Command::Graph { .. } => "graph",
        Command::Diff { .. } => "diff",
        Command::DiffBuilds { .. } => "diff-builds",
        Command::Explain { .. } => "explain",
        Command::Resolve { .. } => "resolve",
        Command::List { .. } => "list",
        Command::Test { .. } => "test",
        Command::ShowSettings { .. } => "show-settings",
        Command::Init { .. } => "init",
        Command::ImportReport { .. } => "import-report",
        Command::Daemon { .. } => "daemon",
        Command::Cas { .. } => "cas",
        Command::XcodeEnv => "xcode-env",
        Command::Profile { .. } => "profile",
        Command::Sdk { .. } => "sdk",
        Command::Tui { .. } => "tui",
        Command::Bsp => "bsp",
        Command::Compdb { .. } => "compdb",
        Command::Generate { .. } => "generate",
        Command::Xcodebuild { .. } => "xcodebuild",
        Command::Plugin { .. } => "plugin",
        Command::Doc { .. } => "doc",
        Command::Complete { .. } => "complete",
        Command::CompleteWords { .. } => "complete-words",
        Command::Config { .. } => "config",
        Command::Env => "env",
        Command::Upgrade { .. } => "upgrade",
    }
}

/// HM-56 A1: a compatible daemon hosts the build; a missing or
/// incompatible one falls back (returns `None`) to the identical in-process
/// build. The consult is skipped for injected drivers (the in-process test
/// surface owns those). Extracted from `run_argv_with_output` to keep the
/// build dispatch under the clippy line budget.
fn consult_daemon_build(
    pipeline: &Pipeline,
    argv: &[&str],
    driver_injected: bool,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> Option<i32> {
    if driver_injected {
        return None;
    }
    crate::daemon::consult_build(
        pipeline,
        &argv
            .iter()
            .skip(1)
            .map(|arg| (*arg).to_owned())
            .collect::<Vec<_>>(),
        out,
        err,
    )
}

/// HM-60 A2: parses the `--profile` value (usage-level, exit 2 on an
/// unknown value). On a parse failure the diagnostic message is written
/// to `err` and the usage exit code is returned; on success the parsed
/// [`hbr_compile::Profile`] is returned. Extracted from
/// `run_argv_with_output` to keep the build dispatch under the clippy
/// line budget.
fn parse_profile(value: &str, err: &mut dyn IoWrite) -> Result<hbr_compile::Profile, i32> {
    hbr_compile::Profile::parse(value).map_err(|error| {
        let usage = CliError::Usage {
            detail: error.diagnostic().message().to_string(),
        };
        let _ = writeln!(err, "{}", usage.diagnostic().message());
        usage.exit_code()
    })
}

/// The command result tail: the verdict-driven exit code mapping (A.11
/// "failure": verify exits 1 on an R0 regression, diff exits 1 when the
/// artifacts differ) and the one-final-JSON emission.
fn finish_result(
    cli: &Cli,
    result: CliResult<serde_json::Value>,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    // HM-103 A2/A3: under `--ci` a failing run renders the diagnostic as
    // the workflow-command annotation (the strict warnings policy: every
    // error and warning annotates), and — when `GITHUB_STEP_SUMMARY`
    // names a file — the Markdown step summary rides every run.
    let summary =
        |exit: i32, diagnostics: &[(hbr_diag::Severity, String, String)], err: &mut dyn IoWrite| {
            if cli.ci
                && let Some(path) = env
                    .get("GITHUB_STEP_SUMMARY")
                    .filter(|value| !value.is_empty())
            {
                let markdown =
                    crate::ci::summary_markdown(command_label(&cli.command), exit, diagnostics);
                let _ = std::fs::write(path, markdown).inspect_err(|error| {
                    let _ = writeln!(err, "the step summary cannot be written to {path}: {error}");
                });
            }
        };
    match result {
        Ok(value) => {
            let exit = verdict_exit(&cli.command, &value);
            summary(exit, &[], err);
            if cli.flags.json {
                let _ = writeln!(out, "{value}");
            } else {
                let _ = writeln!(err, "{value}");
            }
            exit
        }
        Err(error) => {
            if cli.ci {
                if let Some(annotation) = crate::ci::annotation_for_error(&error) {
                    let _ = writeln!(err, "{annotation}");
                }
            } else {
                let _ = writeln!(err, "{}", error.diagnostic().message());
            }
            let exit = error.exit_code();
            summary(
                exit,
                &[(
                    error.diagnostic().severity(),
                    error.diagnostic().code().to_string(),
                    error.diagnostic().message().to_owned(),
                )],
                err,
            );
            exit
        }
    }
}

/// The post-command stderr drains: the progress buffer first, then
/// `--verbose` echoes the `RecordingDriver`'s deterministic NDJSON log (one
/// line per invocation — empty on a no-change rebuild), and
/// `build --print-commands` (HM-55 slice b) prints one human argv line
/// per executed invocation (cached actions print nothing either way).
fn drain_outputs(
    cli: &Cli,
    pipeline: &Pipeline,
    recording: Option<&Arc<RecordingDriver>>,
    err: &mut dyn IoWrite,
) {
    // HM-103 A2: `--ci` disables the interactive progress drain; the
    // verbose NDJSON log stays (the CI artifact-upload contract).
    if !cli.ci
        && let Some(buffer) = &pipeline.progress
        && let Ok(guard) = buffer.lock()
    {
        let _ = err.write_all(&guard);
    }
    if cli.flags.verbose
        && let Some(recording) = recording
    {
        let log = recording.log_bytes();
        if !log.is_empty() {
            let _ = err.write_all(&log);
        }
    }
    if let Command::Build {
        print_commands: true,
        ..
    } = &cli.command
        && let Some(recording) = recording
    {
        for line in recording.argv_lines() {
            let _ = writeln!(err, "{line}");
        }
    }
}

/// The onboarding dispatch (HM-54): `init` and `import-report` run
/// before the pipeline stage and return their exit code directly;
/// every other command yields `None` and falls through to the pipeline.
/// The clap parse-failure rendering (A.11): usage errors exit 2 and
/// help/version exit 0, help/version render on stdout, usage errors on
/// stderr. HM-32 A2: with `--json`, `--version` swaps clap's plain
/// rendering for the release metadata report — still exactly one JSON
/// object on stdout (the A.11 `--json` contract).
fn render_clap_error(
    argv: &[&str],
    clap_error: &clap::error::Error,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    if clap_error.kind() == clap::error::ErrorKind::DisplayVersion && argv.contains(&"--json") {
        let _ = writeln!(out, "{}", version::version_report());
        return 0;
    }
    // HM-116: no subcommand at all answers the status screen (exit 0) —
    // the first-run delight replaces the bare usage error. `--json` on
    // the same line rides the one-final-JSON contract like every other
    // command.
    if matches!(
        clap_error.kind(),
        clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            | clap::error::ErrorKind::MissingSubcommand
    ) {
        let root = repo_arg_from(argv);
        let report = crate::status::status_report(&root, env);
        if argv.contains(&"--json") {
            let _ = writeln!(out, "{}", crate::status::status_json(&report));
        } else {
            let _ = writeln!(err, "{}", crate::status::status_screen(&report));
        }
        return 0;
    }
    // HM-116 A2: a mistyped subcommand or flag suggests the closest valid
    // one — the candidates come from the real command tree through the
    // suggest module, the exit stays the usage code 2.
    if clap_error.kind() == clap::error::ErrorKind::InvalidSubcommand {
        let typed = clap_error
            .get(clap::error::ContextKind::InvalidSubcommand)
            .and_then(|value| match value {
                clap::error::ContextValue::String(text) => Some(text.as_str()),
                _ => None,
            })
            .unwrap_or_default();
        let names = crate::suggest::subcommand_names();
        let candidates: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some(candidate) = crate::suggest::closest(typed, &candidates) {
            let _ = writeln!(
                err,
                "error: unrecognized subcommand `{typed}`\n\n  did you mean `{candidate}`?\n\nFor \
                 more information, try `--help`."
            );
            return 2;
        }
    }
    if clap_error.kind() == clap::error::ErrorKind::UnknownArgument {
        let typed = clap_error
            .get(clap::error::ContextKind::InvalidArg)
            .and_then(|value| match value {
                clap::error::ContextValue::String(text) => Some(text.as_str()),
                clap::error::ContextValue::Strings(items) => items.first().map(String::as_str),
                _ => None,
            })
            .unwrap_or_default();
        if typed.starts_with("--") {
            let flags = crate::suggest::long_flags(Some(command_word_from(argv)));
            let candidates: Vec<&str> = flags.iter().map(String::as_str).collect();
            if let Some(candidate) =
                crate::suggest::closest(typed.trim_start_matches('-'), &candidates)
            {
                let _ = writeln!(
                    err,
                    "error: unexpected argument `{typed}` found\n\n  did you mean \
                     `--{candidate}`?\n\nFor more information, try `--help`."
                );
                return 2;
            }
        }
    }
    let rendered = clap_error.render().to_string();
    if clap_error.use_stderr() {
        let _ = writeln!(err, "{rendered}");
    } else {
        let _ = writeln!(out, "{rendered}");
    }
    clap_error.exit_code()
}

/// The `--repo PATH` value in `argv` (the status screen reads it before
/// clap parses; a missing flag means the current directory).
fn repo_arg_from(argv: &[&str]) -> PathBuf {
    for (index, word) in argv.iter().enumerate() {
        if *word == "--repo"
            && let Some(next) = argv.get(index + 1)
        {
            return PathBuf::from(next);
        }
        if let Some(value) = word.strip_prefix("--repo=") {
            return PathBuf::from(value);
        }
    }
    PathBuf::from(".")
}

/// The first non-flag word after the binary name — the subcommand whose
/// flag set the did-you-mean hint walks.
fn command_word_from<'a>(argv: &[&'a str]) -> &'a str {
    argv.iter()
        .skip(1)
        .find(|word| !word.starts_with('-'))
        .copied()
        .unwrap_or("")
}

/// The `help [topic]` dispatch (HM-116): no topic renders the root help
/// plus the topic index; a topic renders its page; a subcommand name
/// renders that subcommand's own help from the real tree; an unknown
/// topic refuses typed (`HBR-0923`) with the did-you-mean hint. The
/// global flags (`--repo PATH` and friends) are skipped, so
/// `hobereau help --repo X exit-codes` renders the topic.
fn help_dispatch(argv: &[&str], out: &mut dyn IoWrite, err: &mut dyn IoWrite) -> i32 {
    // The first non-flag word after `help`, skipping a global flag's
    // value (`--repo PATH`): the topic the caller named.
    let mut topic: Option<&str> = None;
    let mut skip_value = false;
    for word in argv.iter().skip(2) {
        if skip_value {
            skip_value = false;
            continue;
        }
        if *word == "--repo" {
            skip_value = true;
            continue;
        }
        if word.starts_with('-') {
            continue;
        }
        topic = Some(word);
        break;
    }
    let Some(topic) = topic else {
        let mut command = command_tree();
        let _ = writeln!(out, "{}", command.render_help());
        let _ = writeln!(out, "{}", crate::help_topics::index());
        return 0;
    };
    match crate::help_topics::page(topic) {
        Ok(text) => {
            let _ = writeln!(out, "{text}");
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// HM-57 A4: runs `build --watch` — the build runs as a cancellable
/// subprocess (the `hobereau` binary with the captured argv tail and env,
/// `HBR_NO_DAEMON` guarded so it never re-consults the daemon), under a
/// real `notify` watcher over the repo root. A relevant file change
/// cancels the in-flight build and restarts it; the loop persists until a
/// build fails (the last exit code propagates).
fn run_build_watch(
    pipeline: &Pipeline,
    argv: &[&str],
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    use hbr_daemon::watch::{
        BuildOutcome, NotifySource, SubprocessBuildRunner, WatchLoop, Watcher,
    };
    // The watch root: canonicalized so notify's event paths strip cleanly
    // and the subprocess cwd is absolute (the child resolves its own repo
    // root from there).
    let root = std::fs::canonicalize(&pipeline.root).unwrap_or_else(|_| pipeline.root.clone());
    // The child argv tail: the build subcommand and its flags, minus
    // `--watch` (the child must not loop) — the binary itself is resolved
    // by the runner (`current_exe`).
    let argv_tail: Vec<String> = argv
        .iter()
        .skip(1)
        .filter(|arg| **arg != "--watch")
        .map(|arg| (*arg).to_owned())
        .collect();
    let runner = SubprocessBuildRunner::new(argv_tail, env.clone());
    let source = match NotifySource::new(&root) {
        Ok(source) => source,
        Err(error) => {
            let diag = error.diagnostic();
            let _ = writeln!(err, "{}", diag.message());
            return 1;
        }
    };
    let watcher = Watcher::default();
    let mut watch = WatchLoop::new(Box::new(source), watcher, Box::new(runner), root);
    let outcome = match watch.run_persistent() {
        Ok(outcome) => outcome,
        Err(error) => {
            let diag = error.diagnostic();
            let _ = writeln!(err, "{}", diag.message());
            return 1;
        }
    };
    let exit = match outcome.final_outcome {
        BuildOutcome::Completed(code) => code,
        // A cancelled build with no restart left is a clean exit (the user
        // interrupted the watch intentionally).
        BuildOutcome::Cancelled => 0,
    };
    let _ = out;
    exit
}

/// The pre-pipeline dispatch for the daemon, cas-proxy and xcode-env
/// surfaces (HM-56/HM-62): these answer in a directory that carries no
/// manifest, so they run before the pipeline stage. Returns `Some(exit)`
/// when the command was handled, `None` to fall through to the pipeline.
fn pre_pipeline_dispatch(
    cli: &Cli,
    serve_env: &BTreeMap<String, String>,
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> Option<i32> {
    // HM-116: the polish surfaces dispatch before the pipeline stage —
    // the completions, the config surface, the env report and the
    // explicit upgrade answer without a project (and the completions
    // must never fail a shell on a broken manifest).
    if let Command::Complete { shell } = &cli.command {
        return Some(complete_command_exit(cli, *shell, out, err));
    }
    if let Command::CompleteWords { words } = &cli.command {
        let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
        return Some(complete_words_exit(
            cli, &root, env, driver, words, out, err,
        ));
    }
    if let Command::Config { command } = &cli.command {
        let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
        return Some(config_command_exit(
            cli, &root, env, driver, command, out, err,
        ));
    }
    if let Command::Env = &cli.command {
        let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
        return Some(env_command_exit(cli, &root, env, out, err));
    }
    if let Command::Upgrade { apply } = &cli.command {
        let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
        return Some(upgrade_command_exit(
            cli, &root, env, driver, *apply, out, err,
        ));
    }
    if let Command::Daemon { command } = &cli.command {
        return Some(daemon_command_exit(cli, command, env, out, err));
    }
    // HM-111: the xcodebuild shim dispatches before the pipeline stage —
    // it carries its own exit-code contract (0/65, the recorded
    // xcodebuild codes) and lowers the project surface itself.
    if let Command::Xcodebuild { args } = &cli.command {
        let root = cli.repo.clone().unwrap_or_default();
        return Some(crate::xcodebuild::xcodebuild_command_exit(
            cli, &root, args, env, driver, out, err,
        ));
    }
    if let Command::Cas { command } = &cli.command {
        return Some(cas_command_exit(cli, command, serve_env, out, err));
    }
    if let Command::Sdk { command } = &cli.command {
        return Some(sdk_command_exit(cli, command, serve_env, out, err));
    }
    if let Command::XcodeEnv = &cli.command {
        return Some(xcode_env_exit(cli, serve_env, out, err));
    }
    if let Command::Profile {
        journal,
        jobs,
        html,
        diff,
    } = &cli.command
    {
        return Some(profile_command_exit(
            cli,
            journal,
            *jobs,
            html.as_deref(),
            diff.as_deref(),
            out,
            err,
        ));
    }
    if let Command::Tui {
        replay,
        attach,
        speed,
        progress,
    } = &cli.command
    {
        let invocation = crate::tui::TuiInvocation {
            replay: replay.clone(),
            attach: *attach,
            speed: *speed,
            progress: progress.mode(),
        };
        return Some(tui_command_exit(cli, &invocation, env, out, err));
    }
    // HM-124: the support-bundle flow dispatches before the pipeline
    // stage — the bundle must work on a broken project (it reads the
    // recorded artifacts, never the manifest). `doctor` without
    // `--bundle` falls through to the pipeline stage unchanged.
    if let Command::Doctor {
        bundle: true,
        bundle_out,
        exclude,
        ..
    } = &cli.command
    {
        return Some(doctor_bundle_command_exit(
            cli,
            serve_env,
            bundle_out.as_deref(),
            exclude,
            out,
            err,
        ));
    }
    // HM-124: the `issue` verb answers from constants only (the version,
    // the OS, the typed kind and title) — no project, no pipeline, no
    // network I/O (it prints the URL; sending is the user's act).
    if let Command::Issue { kind, title } = &cli.command {
        return Some(issue_command_exit(cli, kind, title, out, err));
    }
    // HM-125: `unstable list` answers from the registry (constants +
    // the two gates' state) — no project, no pipeline.
    if let Command::Unstable {
        command: UnstableCommand::List,
    } = &cli.command
    {
        let flags = cli.unstable.clone();
        let table = table_unstable_features(cli, serve_env);
        let _ = writeln!(err, "{}", unstable::render_human(&flags, &table));
        let value = unstable::list_json(&flags, &table);
        return Some(finish_value(cli, out, err, &value));
    }
    if let Command::Bsp = &cli.command {
        let serve_env: BTreeMap<String, String> =
            env.cloned().unwrap_or_else(|| std::env::vars().collect());
        let root = cli
            .repo
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return Some(bsp_command_exit(&root, &serve_env, err));
    }
    if let Command::Generate { check } = &cli.command {
        let root = cli
            .repo
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return Some(generate_command_exit(
            cli, &root, *check, serve_env, driver, out, err,
        ));
    }
    if let Command::Compdb { out: out_path } = &cli.command {
        let serve_env: BTreeMap<String, String> =
            env.cloned().unwrap_or_else(|| std::env::vars().collect());
        let root = cli
            .repo
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return Some(compdb_command_exit(
            cli,
            &root,
            out_path.as_deref(),
            &serve_env,
            out,
            err,
        ));
    }
    if let Command::Plugin { command } = &cli.command {
        let root = cli
            .repo
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return Some(plugin_command_exit(cli, &root, command, out, err));
    }
    if let Command::Doc { command } = &cli.command {
        let root = cli
            .repo
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return Some(doc_command_exit(
            cli, &root, command, serve_env, driver, out, err,
        ));
    }
    None
}

/// The `[unstable] features` table's enabled names for the pre-pipeline
/// surfaces (`unstable list`): the layered config resolves over the
/// repo root (user config, `hobereau.toml`, `hobereau.local.toml`
/// layers). A layer that does not resolve leaves the table empty — the
/// list still answers, from the argv flags and the registry.
fn table_unstable_features(cli: &Cli, env: &BTreeMap<String, String>) -> Vec<String> {
    let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
    config::resolve(&root, env, &BTreeMap::new())
        .map(|resolved| resolved.unstable_features)
        .unwrap_or_default()
}

/// The `doctor --bundle` dispatch (HM-124 slice c): plan the manifest,
/// refuse redacted material through the secrets layer (A1) and write the
/// manifest-first zip — nothing is sent automatically. The one-final-JSON
/// value carries the schema, the zip path and the reviewed manifest.
fn doctor_bundle_command_exit(
    cli: &Cli,
    env: &BTreeMap<String, String>,
    bundle_out: Option<&str>,
    excludes: &[String],
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
    let dest = match bundle_out {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from("support-bundle"),
    };
    let result = support::plan_bundle(&root, env, excludes).and_then(|manifest| {
        let redactor = support::env_redactor(env);
        support::assert_redacted(&manifest, &redactor)?;
        let (zip_path, manifest_json) = support::write_bundle(&manifest, &dest)?;
        let _ = writeln!(
            err,
            "support bundle: {} file(s) reviewed in {}, zip at {} — nothing was sent; \
             attach it to the issue yourself",
            manifest.entries.len(),
            dest.join("manifest.json").display(),
            zip_path.display(),
        );
        Ok(serde_json::json!({
            "schema": support::BUNDLE_SCHEMA,
            "zip": zip_path.display().to_string(),
            "manifest": manifest_json,
        }))
    });
    match result {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `issue` dispatch (HM-124 slice c): the prefilled, non-sensitive
/// URL from [`support::issue_url`]. Printing is the whole command — no
/// network I/O, the user opens and sends the URL themselves.
fn issue_command_exit(
    cli: &Cli,
    kind: &str,
    title: &str,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let url = support::issue_url(kind, title);
    let _ = writeln!(err, "{url}");
    finish_value(
        cli,
        out,
        err,
        &serde_json::json!({
            "schema": "hbr-issue-url-v1",
            "kind": kind,
            "url": url,
        }),
    )
}

/// The env map the pre-pipeline surfaces resolve under: the injected one
/// when a test passed it, the process environment otherwise.
fn dispatch_env(env: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    env.cloned().unwrap_or_else(|| std::env::vars().collect())
}

/// The driver the pre-pipeline surfaces run tool calls over: the
/// injected test driver when present, the real process driver otherwise.
fn dispatch_driver(driver: Option<&Arc<dyn ToolDriver>>) -> Arc<dyn ToolDriver> {
    driver
        .cloned()
        .unwrap_or_else(|| Arc::new(RealDriver::new()))
}

/// The `complete` dispatch (HM-116): the script prints to stdout (the
/// redirect IS the contract); `--json` carries the one-final-JSON report
/// instead.
fn complete_command_exit(
    cli: &Cli,
    shell: clap_complete::shells::Shell,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let script = crate::completions::script(shell);
    if cli.flags.json {
        let value = serde_json::json!({
            "command": "complete",
            "shell": shell.to_string(),
            "bytes": script.len(),
        });
        finish_value(cli, out, err, &value)
    } else {
        let _ = writeln!(out, "{script}");
        0
    }
}

/// The `complete-words` dispatch (HM-116): one candidate per line on
/// stdout (the shell parses lines); `--json` carries the candidates as
/// the one-final-JSON object. A project that cannot load yields an empty
/// candidate list and exit 0 — completion never errors.
fn complete_words_exit(
    cli: &Cli,
    root: &Path,
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    words: &[String],
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let env = dispatch_env(env);
    let driver = dispatch_driver(driver);
    let candidates = crate::completions::dynamic_values(root, &env, &driver, words);
    if cli.flags.json {
        let value = serde_json::json!({
            "command": "complete-words",
            "candidates": candidates,
        });
        finish_value(cli, out, err, &value)
    } else {
        for candidate in candidates {
            let _ = writeln!(out, "{candidate}");
        }
        0
    }
}

/// The `config` dispatch (HM-116): get/set/edit/list over the layered
/// configuration, the writes riding the user layer only.
fn config_command_exit(
    cli: &Cli,
    root: &Path,
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    command: &ConfigCommand,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let env = dispatch_env(env);
    let driver = dispatch_driver(driver);
    let result = match command {
        ConfigCommand::Get { key } => crate::config_cmd::get_value(root, &env, key),
        ConfigCommand::Set { key, value } => crate::config_cmd::set_value(root, &env, key, value),
        ConfigCommand::Edit => crate::config_cmd::edit(root, &env, &driver),
        ConfigCommand::List => crate::config_cmd::list_values(root, &env),
    };
    match result {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `env` dispatch (HM-116): the `hobereau-env-v1` report through the
/// one-final-JSON contract (the human channel prints the same object —
/// the report IS the document).
fn env_command_exit(
    cli: &Cli,
    root: &Path,
    env: Option<&BTreeMap<String, String>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let env = dispatch_env(env);
    match crate::env_cmd::env_report(root, &env) {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `upgrade` dispatch (HM-116): the explicit networked surface, the
/// check (and the apply under the flag) through the sanctioned process
/// seam.
fn upgrade_command_exit(
    cli: &Cli,
    root: &Path,
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    apply: bool,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let env = dispatch_env(env);
    let driver = dispatch_driver(driver);
    match crate::upgrade::upgrade(root, &env, &driver, apply) {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `bsp` server's dispatch (HM-106): the session loop runs on the
/// process's stdio; a refused start prints the diagnostic and exits 1.
fn bsp_command_exit(root: &Path, env: &BTreeMap<String, String>, err: &mut dyn IoWrite) -> i32 {
    match crate::bsp::bsp_command(root, env) {
        Ok(exit) => exit,
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `compdb` command's dispatch (HM-106 A4): the export writes through
/// the atomic seam and the report prints (JSON under `--json`, the human
/// line stderr otherwise).
fn compdb_command_exit(
    cli: &Cli,
    root: &Path,
    out_path: Option<&Path>,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match crate::bsp::compdb_command(root, out_path, env) {
        Ok(report) => {
            if cli.flags.json {
                let _ = writeln!(out, "{report}");
            } else {
                let _ = writeln!(
                    out,
                    "wrote {} entries to {}",
                    report["entries"], report["written"]
                );
            }
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `generate` command's dispatch (HM-110): the report prints (JSON
/// under `--json`, the human line stderr otherwise); `--check` drift is
/// a typed refusal with exit 1.
fn generate_command_exit(
    cli: &Cli,
    root: &Path,
    check: bool,
    env: &BTreeMap<String, String>,
    driver: Option<&Arc<dyn ToolDriver>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match crate::generate::generate_command(root, env, check, driver) {
        Ok(report) => {
            if cli.flags.json {
                let _ = writeln!(out, "{report}");
            } else if check {
                let _ = writeln!(
                    out,
                    "{} matches the current model (objectVersion {})",
                    report["project_dir"], report["object_version"]
                );
            } else {
                let _ = writeln!(
                    out,
                    "wrote {} ({} target(s), {} scheme(s))",
                    report["project_dir"],
                    report["targets"].as_array().map_or(0, Vec::len),
                    report["schemes"].as_array().map_or(0, Vec::len),
                );
            }
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `doc` command's pre-pipeline dispatch (HM-114): the doc actions
/// run through the real driver against the loaded project — the pipeline
/// never runs (the same stage as `generate`).
fn doc_command_exit(
    cli: &Cli,
    root: &Path,
    command: &DocCommand,
    env: &BTreeMap<String, String>,
    driver: Option<&Arc<dyn ToolDriver>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let result = match command {
        DocCommand::Build {
            target,
            base_path,
            symbol_graph_only,
        } => crate::doc::doc_build_command(
            root,
            env,
            target,
            *symbol_graph_only,
            base_path.as_deref(),
            driver,
        ),
        DocCommand::Preview {
            target,
            symbol_graph_only,
        } => crate::doc::doc_preview_command(root, env, target, *symbol_graph_only, driver),
    };
    match result {
        Ok(report) => {
            if cli.flags.json {
                let _ = writeln!(out, "{report}");
            } else {
                match report["version"].as_str() {
                    Some("docc-build-report-v1") => {
                        let _ = writeln!(
                            out,
                            "documented {} into {} ({} action(s), tree digest {})",
                            report["target"].as_str().unwrap_or("?"),
                            report["output_dir"].as_str().unwrap_or("?"),
                            report["actions"].as_array().map_or(0, Vec::len),
                            report["tree_digest"].as_str().unwrap_or("?"),
                        );
                        if report["hosting"].is_object() {
                            let _ = writeln!(
                                out,
                                "hosted {} reference(s) rewritten across {} file(s) under {}",
                                report["hosting"]["rewritten"],
                                report["hosting"]["files"],
                                report["hosting"]["base_path"].as_str().unwrap_or("?"),
                            );
                        }
                    }
                    Some("docc-preview-report-v1") => {
                        let _ = writeln!(
                            out,
                            "previewing {} over {} (docc exit {})",
                            report["target"].as_str().unwrap_or("?"),
                            report["argv"]
                                .get(2)
                                .and_then(|value| value.as_str())
                                .unwrap_or("?"),
                            report["exit"],
                        );
                    }
                    _ => {
                        let _ = writeln!(out, "{report}");
                    }
                }
            }
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `plugin` command's pre-pipeline dispatch (HM-112, A.11 v0.8):
/// the declarations live in the worktree's `hobereau.toml` and the
/// pinned binaries are local — the pipeline never runs.
fn plugin_command_exit(
    cli: &Cli,
    root: &Path,
    command: &PluginCommand,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let result = match command {
        PluginCommand::Add { spec, name } => {
            crate::plugin_cmd::plugin_add_command(root, spec, name.clone())
        }
        PluginCommand::List => crate::plugin_cmd::plugin_list_command(root),
    };
    match result {
        Ok(value) => {
            if cli.flags.json {
                let _ = writeln!(out, "{value}");
            } else {
                let _ = writeln!(out, "{}", human_plugin_line(&value));
            }
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The human rendering of the plugin reports (the `--json` flag prints
/// the document verbatim instead).
fn human_plugin_line(value: &serde_json::Value) -> String {
    match value.get("schema").and_then(|schema| schema.as_str()) {
        Some("plugin-add-v1") => format!(
            "pinned plugin {} (digest {}…) into hobereau.toml",
            value["plugin"].as_str().unwrap_or("?"),
            value["digest"]
                .as_str()
                .unwrap_or("?")
                .chars()
                .take(8)
                .collect::<String>()
        ),
        Some("plugin-list-v1") => {
            let count = value["plugins"].as_array().map_or(0, Vec::len);
            format!("{count} plugin(s) declared in hobereau.toml")
        }
        _ => value.to_string(),
    }
}

/// The `tui` command's pre-pipeline dispatch (HM-104, A.11 v0.8): the
/// journal path and the daemon socket come from argv and the global
/// cache — the pipeline never runs.
fn tui_command_exit(
    cli: &Cli,
    invocation: &crate::tui::TuiInvocation,
    env: Option<&BTreeMap<String, String>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let serve_env: BTreeMap<String, String> =
        env.cloned().unwrap_or_else(|| std::env::vars().collect());
    match crate::tui::tui_command(invocation, &serve_env, out) {
        Ok(outcome) => {
            // The one-final-object contract: `--json` emits the object on
            // stdout; the human line rides stderr through the caller's
            // drain — the interactive leg prints only the trailing
            // newline.
            if cli.flags.json {
                let _ = writeln!(out, "{}", outcome.value);
            } else {
                let _ = writeln!(err, "{}", outcome.value);
            }
            outcome.exit
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `profile` command's pre-pipeline dispatch (HM-64, A.11 v0.3): the
/// journal path comes from argv and the command answers in a directory
/// that carries no manifest — the analysis layer reads the recorded
/// journal, the pipeline never runs.
fn profile_command_exit(
    cli: &Cli,
    journal: &str,
    jobs: usize,
    html: Option<&str>,
    diff: Option<&str>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match crate::profile::profile_command(journal, jobs, html, diff) {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `daemon` subcommand's pre-pipeline dispatch (the A.11 v0.3
/// surface): maps the parsed operation onto the daemon client and prints
/// the one-final-JSON value.
fn daemon_command_exit(
    cli: &Cli,
    command: &DaemonCommand,
    env: Option<&BTreeMap<String, String>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let operation = match command {
        DaemonCommand::Status => crate::daemon::DaemonCommand::Status,
        DaemonCommand::Stop => crate::daemon::DaemonCommand::Stop,
        DaemonCommand::Logs { tail } => crate::daemon::DaemonCommand::Logs(*tail),
    };
    let env_map = env.cloned().unwrap_or_else(|| std::env::vars().collect());
    match crate::daemon::run_daemon_command(cli.repo.as_ref(), &env_map, operation) {
        Ok(value) => finish_value(cli, out, err, &value),
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

/// The `cas proxy` / `cas gc` subcommand's pre-pipeline dispatch (HM-62,
/// A.11 v0.3): `cas proxy` prints the proxy's backing-store status over
/// the real `hbr-cas` store (ADR-0024 §2); `cas gc` runs the proxy's
/// mark-sweep GC over that store and prints the `casproxy-gc-v1` report
/// (HM-62 A4: "GC ... apply").
fn cas_command_exit(
    cli: &Cli,
    command: &CasCommand,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match command {
        CasCommand::Proxy => match crate::casproxy::proxy_status(env) {
            Ok(value) => finish_value(cli, out, err, &value),
            Err(error) => {
                let _ = writeln!(err, "{}", error.diagnostic().message());
                error.exit_code()
            }
        },
        CasCommand::Gc => match crate::casproxy::proxy_gc(env) {
            Ok(value) => finish_value(cli, out, err, &value),
            Err(error) => {
                let _ = writeln!(err, "{}", error.diagnostic().message());
                error.exit_code()
            }
        },
        // The daemon: the startup document rides the one-final-JSON
        // contract and is flushed BEFORE the park (the process serves
        // until terminated — a signal death never flushes), then the
        // process parks holding the server (Drop would shut it down).
        CasCommand::Serve { socket } => match crate::casproxy::proxy_serve(env, socket) {
            Ok((value, server)) => {
                finish_value(cli, out, err, &value);
                let _ = out.flush();
                let _ = err.flush();
                crate::casproxy::serve_park(server);
            }
            Err(error) => {
                let _ = writeln!(err, "{}", error.diagnostic().message());
                error.exit_code()
            }
        },
    }
}

/// The `sdk import` subcommand's pre-pipeline dispatch (HM-101,
/// ADR-0031): runs the real importer over the user-supplied archive and
/// prints the `sdk-import-v1` report. The verb dispatches before the
/// pipeline stage (the cache root is the user's global cache, not the
/// repo's pipeline). There is no `sdk export` — the clap surface refuses
/// it as a usage error (the A1 pin's negative half).
fn sdk_command_exit(
    cli: &Cli,
    command: &SdkCommand,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match command {
        SdkCommand::Import { archive } => match crate::sdk::sdk_import(archive, env) {
            Ok(value) => finish_value(cli, out, err, &value),
            Err(error) => {
                // The stable code rides the refusal line (D14: codes are
                // the user's handles), then the message.
                let diagnostic = error.diagnostic();
                let _ = writeln!(err, "{} {}", diagnostic.code(), diagnostic.message());
                error.exit_code()
            }
        },
    }
}

/// The `xcode-env` subcommand's pre-pipeline dispatch (HM-62, A.11 v0.3):
/// prints the `COMPILATION_CACHE_*` build settings that route xcodebuild
/// at the proxy socket (ADR-0024 §"Decision" 4: the FENCE holds). The
/// human line rides stderr; the machine value rides the one-final-JSON
/// contract.
fn xcode_env_exit(
    cli: &Cli,
    env: &BTreeMap<String, String>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    match crate::casproxy::xcode_env(env) {
        Ok(value) => {
            if !cli.flags.json {
                let _ = writeln!(err, "{}", crate::casproxy::render_xcode_env_human(&value));
            }
            finish_value(cli, out, err, &value)
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            error.exit_code()
        }
    }
}

fn run_onboarding(cli: &Cli, out: &mut dyn IoWrite, err: &mut dyn IoWrite) -> Option<i32> {
    match &cli.command {
        Command::Init { path, force } => {
            let (root, label) = command_root(path.as_deref());
            match init::init_run(&root, &label, *force) {
                Ok((outcome, value)) => {
                    let _ = writeln!(err, "{}", init::render_human(&label, &outcome));
                    Some(finish_value(cli, out, err, &value))
                }
                Err(error) => {
                    let _ = writeln!(err, "{}", error.diagnostic().message());
                    Some(error.exit_code())
                }
            }
        }
        Command::ImportReport { path } => {
            let (root, label) = command_root(path.as_deref());
            let result = hbr_import::report::analyze(&root, &label)
                .map_err(|error| CliError::Failure(error.diagnostic()));
            match result {
                Ok(report) => {
                    let _ = writeln!(err, "{}", report.render_human());
                    Some(finish_value(cli, out, err, &report.report_json()))
                }
                Err(error) => {
                    let _ = writeln!(err, "{}", error.diagnostic().message());
                    Some(error.exit_code())
                }
            }
        }
        _ => None,
    }
}

/// The final-output contract for a command that already produced its
/// machine value (HM-54's pre-pipeline commands): the exit code mirrors
/// the verdict, `--json` prints the one final JSON object to stdout and
/// human mode prints the same object to stderr (A.11).
fn finish_value(
    cli: &Cli,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
    value: &serde_json::Value,
) -> i32 {
    let exit = verdict_exit(&cli.command, value);
    if cli.flags.json {
        let _ = writeln!(out, "{value}");
    } else {
        let _ = writeln!(err, "{value}");
    }
    exit
}

/// The root and its output label for HM-54's positional PATH argument:
/// the label is the argument exactly as typed (deterministic output never
/// carries a canonicalized absolute path), defaulting to the current
/// directory.
fn command_root(path: Option<&str>) -> (PathBuf, String) {
    match path {
        Some(path) => (PathBuf::from(path), path.to_owned()),
        None => (PathBuf::from("."), ".".to_owned()),
    }
}

/// The exit code a command's JSON verdict maps to (A.11): `verify` exits
/// 1 when the mirror disagreed (`reproducible: false`, the R0
/// stop-ship); `diff` exits 1 when the artifacts differ
/// (`identical: false`). Every other command exits 0 on success.
fn verdict_exit(command: &Command, value: &serde_json::Value) -> i32 {
    match command {
        Command::Verify if value["reproducible"] == false => 1,
        // HM-109 A3: diff-builds mirrors the artifact diff's diff(1)
        // semantics — a difference exits 1, the object still prints.
        Command::Diff { .. } | Command::DiffBuilds { .. } if value["identical"] == false => 1,
        // HM-109 A4: the cache-miss doctor exits 1 when a key preimage
        // leaked an absolute path (the hermeticity defect); a clean scan
        // — or a diagnosis that only names differing fields between
        // consecutive keys, the NORMAL miss shape — exits 0.
        Command::Cache {
            command: CacheCommand::Doctor,
        } if value["clean"] == false => 1,
        // HM-107 A3: the run verdict rides the document (`ok`), so the
        // final object always prints and the exit carries the verdict.
        Command::Test { .. } if value["ok"] == false => 1,
        _ => 0,
    }
}

/// Assembles the [`Pipeline`] from the parsed CLI: the layered config
/// resolution (defaults < user config < `hobereau.toml` <
/// `hobereau.local.toml` < `HBR_*` env < CLI flags) feeds jobs, backend,
/// cache dir and verify flag; `--verbose` wraps the driver in a
/// [`RecordingDriver`].
///
/// # Errors
///
/// The config stage's errors (`HBR-0901` for an unparseable layer,
/// `HBR-0902` for an unusable `cache.dir`).
pub(crate) fn pipeline_from(
    cli: &Cli,
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<(Pipeline, Option<Arc<RecordingDriver>>)> {
    let env: BTreeMap<String, String> = env.cloned().unwrap_or_else(|| std::env::vars().collect());
    let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
    let mut overrides = BTreeMap::new();
    if let Some(jobs) = cli.jobs {
        overrides.insert("build.jobs".to_owned(), jobs.to_string());
    }
    if let Some(value) = cli.linker.as_deref() {
        overrides.insert("link.backend".to_owned(), value.to_owned());
    }
    if cli.verify_cas == Some(true) {
        overrides.insert("cache.verify".to_owned(), "true".to_owned());
    }
    let resolved = config::resolve(&root, &env, &overrides)?;
    // HM-119: `--chaos [SEED]` installs the fault schedule's store hook
    // on the pipeline; the schedule itself derives at scheduler time
    // from the build's action ids (the seed is the schedule).
    let chaos = cli.chaos.map(|seed| pipeline::ChaosPlan {
        seed,
        hook: Arc::new(hbr_cas::sim::ChaosFaultHook::new()),
    });
    let base: Arc<dyn ToolDriver> = driver.unwrap_or_else(|| Arc::new(RealDriver::new()));
    // `--verbose` records for the NDJSON drain; `build --print-commands`
    // (HM-55 slice b) records for the argv-line drain — either wraps the
    // driver in the deterministic `RecordingDriver`.
    let wants_recording = cli.flags.verbose
        || matches!(
            &cli.command,
            Command::Build {
                print_commands: true,
                ..
            }
        );
    let recording = wants_recording.then(|| Arc::new(RecordingDriver::new(Arc::clone(&base))));
    let driver: Arc<dyn ToolDriver> = match &recording {
        Some(recording) => Arc::clone(recording) as Arc<dyn ToolDriver>,
        None => base,
    };
    Ok((
        Pipeline {
            root,
            driver,
            env,
            jobs: resolved.jobs,
            cache_dir: resolved.cache_dir,
            backend: resolved.backend,
            verify_cas: resolved.verify_cas,
            swift_incremental: resolved.swift_incremental,
            progress: Some(Arc::new(std::sync::Mutex::new(Vec::new()))),
            chaos,
            unstable_features: resolved.unstable_features,
        },
        recording,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_fixtures::FakeDriver;

    #[test]
    fn usage_errors_exit_two_and_ok_exit_zero() {
        assert_eq!(
            run_argv(&["hobereau", "frobnicate"], None, None).expect("parses"),
            2,
            "unknown subcommands are usage errors (A3)"
        );
        assert_eq!(
            run_argv(
                &["hobereau", "build", "--linker", "warp"],
                Some(Arc::new(FakeDriver::new(Vec::new()))),
                None,
            )
            .expect("parses"),
            2,
            "an unknown --linker value is a usage error (A3)"
        );
        assert_eq!(
            run_argv(&["hobereau", "--version"], None, None).expect("parses"),
            0,
            "help and version exit 0"
        );
    }

    #[test]
    fn json_output_lands_on_stdout_and_errors_on_stderr() {
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_argv_with_output(&["hobereau", "--version"], None, None, &mut out, &mut err)
            .expect("parses");
        assert_eq!(code, 0);
        assert!(!out.is_empty(), "help/version render on stdout");
        assert!(err.is_empty(), "nothing leaks to stderr");

        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code =
            run_argv_with_output(&["hobereau", "frobnicate"], None, None, &mut out, &mut err)
                .expect("parses");
        assert_eq!(code, 2);
        assert!(!err.is_empty(), "usage errors render on stderr");
        assert!(out.is_empty(), "nothing leaks to stdout");
    }

    /// HM-101 A1, negative half: "no export command exists" — the argv is
    /// a clap usage error at the real parser surface (exit 2).
    #[test]
    fn sdk_export_is_a_usage_error() {
        assert_eq!(
            run_argv(&["hobereau", "sdk", "export", "x"], None, None).expect("parses"),
            2,
            "no sdk export command exists (HM-101 A1)"
        );
        assert_eq!(
            run_argv(&["hobereau", "sdk", "download", "url"], None, None).expect("parses"),
            2,
            "no sdk download command exists either (the ADR-0031 fence)"
        );
    }

    /// HM-101 A1, positive half: `sdk import` runs the REAL importer over
    /// a fixture xip through the argv surface, lands the
    /// fingerprinted directory under the cache root, and a re-import
    /// reports `reused: true`.
    #[test]
    fn sdk_import_runs_the_real_importer() {
        let source = tempfile::tempdir().expect("the source dir creates");
        let home = tempfile::tempdir().expect("the home dir creates");
        let fixture = hbr_fixtures::xip::write_sdk_xip(
            source.path(),
            &hbr_fixtures::xip::iphoneos_sdk_tree(),
        );
        let fixture_arg = fixture.display().to_string();
        let env = std::collections::BTreeMap::from([(
            "HOME".to_owned(),
            home.path().display().to_string(),
        )]);
        let cache_dir = home.path().join(".cache").join("hobereau");

        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_argv_with_output(
            &["hobereau", "sdk", "import", &fixture_arg, "--json"],
            None,
            Some(&env),
            &mut out,
            &mut err,
        )
        .expect("parses");
        assert_eq!(code, 0, "the import succeeds");
        let value: serde_json::Value =
            serde_json::from_slice(&out).expect("the one-final-JSON lands on stdout");
        assert_eq!(value["schema"], "sdk-import-v1");
        assert_eq!(value["files"], 2, "the tree extracted");
        let digest = value["destination"].as_str().expect("the digest rides");
        let destination = cache_dir.join(digest);
        assert!(
            destination.join("iPhoneOS.sdk/SDKSettings.plist").is_file(),
            "the fingerprinted directory holds the tree"
        );

        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_argv_with_output(
            &["hobereau", "sdk", "import", &fixture_arg, "--json"],
            None,
            Some(&env),
            &mut out,
            &mut err,
        )
        .expect("parses");
        assert_eq!(code, 0, "the re-import succeeds");
        let value: serde_json::Value = serde_json::from_slice(&out).expect("the JSON lands");
        assert_eq!(value["reused"], true, "the re-import is a recorded no-op");

        // A missing archive is a typed failure with a diagnostic message
        // on stderr, exit 1.
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_argv_with_output(
            &[
                "hobereau",
                "sdk",
                "import",
                "/nonexistent/archive.xip",
                "--json",
            ],
            None,
            Some(&env),
            &mut out,
            &mut err,
        )
        .expect("parses");
        assert_eq!(code, 1, "an import refusal exits 1");
        assert!(
            String::from_utf8_lossy(&err).contains("HBR-26"),
            "the refusal names its HBR-26xx code: {}",
            String::from_utf8_lossy(&err)
        );
    }

    /// HM-119 scope ("`hobereau --chaos` for development"): the flag
    /// installs the chaos plan on the pipeline — the explicit seed is
    /// kept verbatim, the bare flag defaults to seed 0, and without the
    /// flag no plan exists.
    #[test]
    fn hm119_chaos_flag_installs_the_plan() {
        let cli = Cli::parse_from(["hobereau", "build", "--chaos", "42"]);
        let (pipeline, _) = pipeline_from(&cli, Some(Arc::new(FakeDriver::new(Vec::new()))), None)
            .expect("the pipeline resolves");
        let plan = pipeline.chaos.expect("--chaos installs the plan");
        assert_eq!(plan.seed, 42, "the explicit seed is kept verbatim");

        let cli = Cli::parse_from(["hobereau", "build", "--chaos"]);
        let (pipeline, _) = pipeline_from(&cli, Some(Arc::new(FakeDriver::new(Vec::new()))), None)
            .expect("the pipeline resolves");
        assert_eq!(
            pipeline
                .chaos
                .expect("the bare flag installs the plan")
                .seed,
            0,
            "the bare flag defaults to seed 0"
        );

        let cli = Cli::parse_from(["hobereau", "build"]);
        let (pipeline, _) = pipeline_from(&cli, Some(Arc::new(FakeDriver::new(Vec::new()))), None)
            .expect("the pipeline resolves");
        assert!(
            pipeline.chaos.is_none(),
            "without the flag the build is fault-free"
        );
    }
}
