//! The `hbr-cli` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0901`…`HBR-0915`, the append-only registry 09xx block, HM-30,
//! HM-31, HM-54 and HM-102). Diagnostics raised by the workspace crates ride
//! through unchanged in [`CliError::Failure`] — the registry code is
//! theirs. `HBR-0903` (verify mirror) was registered by the pre-HM-30
//! surface and is consumed again by the HM-31 verify command — codes are
//! never removed or reused.

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0901`: the `hobereau.toml` manifest is missing or invalid.
    pub const MANIFEST_INVALID: u16 = 901;
    /// `HBR-0932`: the support bundle was refused (HM-124 A1).
    pub const BUNDLE_REFUSED: u16 = 932;
    /// `HBR-0933`: the internal error a crash report rides (HM-124 A2).
    pub const CRASH_REPORT_INTERNAL: u16 = 933;
    /// `HBR-0934`: an experimental surface ran without its unstable gate
    /// (HM-125 A3).
    pub const UNSTABLE_DISABLED: u16 = 934;
    /// `HBR-0935`: the project root carries no usable project frontier
    /// (HM-55 A4 xcodeproj follow-up).
    pub const PROJECT_FRONTIER_INVALID: u16 = 935;
    /// `HBR-0902`: the build orchestration failed (package lowering,
    /// source materialization, request assembly).
    pub const ORCHESTRATION: u16 = 902;
    /// `HBR-0903`: the verify command's scratch mirror failed to prepare.
    pub const VERIFY_MIRROR: u16 = 903;
    /// `HBR-0904`: the clean command failed to remove repo state.
    pub const CLEAN_FAILED: u16 = 904;
    /// `HBR-0905`: the CLI usage is invalid (exit code 2).
    pub const USAGE: u16 = 905;
    /// `HBR-0906`: a cache command (stats/gc/verify) failed.
    pub const CACHE_FAILED: u16 = 906;
    /// `HBR-0907`: the why query matched no build evidence.
    pub const WHY_UNMATCHED: u16 = 907;
    /// `HBR-0908`: the diff artifacts are unreadable or unsupported.
    pub const DIFF_UNREADABLE: u16 = 908;
    /// `HBR-0909`: explain was asked for an unregistered code.
    pub const EXPLAIN_UNKNOWN_CODE: u16 = 909;
    /// `HBR-0910`: init refuses to overwrite an existing manifest
    /// without `--force` (HM-54 A1).
    pub const INIT_REFUSES_OVERWRITE: u16 = 910;
    /// `HBR-0911`: the profile command cannot read or profile a journal.
    pub const PROFILE_JOURNAL_INVALID: u16 = 911;
    /// `HBR-0912`: a resource compiles only through a macOS-only tool on
    /// a Linux host (HM-102 A3); the message names the remote-execution
    /// option (the native-engine option was withdrawn by ADR-0032).
    pub const SHIP_RESOURCE_UNSUPPORTED: u16 = 912;
    /// `HBR-0913`: the Linux ship path invoked a macOS-only process
    /// (HM-102 A2); the zero-macOS-process ledger refuses it.
    pub const SHIP_MACOS_PROCESS: u16 = 913;
    /// `HBR-0914`: the app does not carry exactly one Swift source for
    /// the Linux ship path's cross-compile (HM-102 A2).
    pub const SHIP_SOURCE_INVALID: u16 = 914;
    /// `HBR-0915`: the preflight found an error-severity finding, so the
    /// IPA is not validated (HM-102 A2).
    pub const SHIP_PREFLIGHT_FAILED: u16 = 915;
    /// `HBR-0916`: a plan document the cache prefetch cannot use (HM-103
    /// A4): not readable, not a hobereau plan, or a node without its key.
    pub const PREFETCH_PLAN_INVALID: u16 = 916;
    /// `HBR-0917`: a recorded swift-testing event stream does not read
    /// (HM-107): the list refuses rather than guessing.
    pub const TEST_STREAM_UNREADABLE: u16 = 917;
    /// `HBR-0918`: a test target rides the xctest lane, which runs only
    /// on a macOS host (HM-107); the run document's `notes` carry it.
    pub const TEST_LANE_UNAVAILABLE: u16 = 918;
    /// `HBR-0919`: the swift toolchain does not answer on this host
    /// (HM-107); the run mode spawns the real runner and refuses typed.
    pub const TEST_RUNNER_UNAVAILABLE: u16 = 919;
    /// `HBR-0920`: the cache-miss doctor found an absolute path inside a
    /// recorded key preimage (HM-109 A4); the finding names the argv index.
    pub const PREIMAGE_LEAK: u16 = 920;
    /// `HBR-0921`: a recorded key preimage does not reconstruct to its
    /// key, so the doctor refuses to diff it rather than guessing a
    /// field (HM-109 A2).
    pub const PREIMAGE_UNPARSABLE: u16 = 921;
    /// `HBR-0922`: diff-builds named a build id no journal records
    /// (HM-109 A3).
    pub const BUILD_JOURNAL_UNRECORDED: u16 = 922;
    /// `HBR-0923`: `help` named a topic the topic registry does not
    /// carry (HM-116).
    pub const HELP_TOPIC_UNKNOWN: u16 = 923;
    /// `HBR-0924`: the config surface named a key outside the writable
    /// keys (HM-116).
    pub const CONFIG_KEY_UNKNOWN: u16 = 924;
    /// `HBR-0925`: the config value a `set` carries fails the key's
    /// schema at resolve time (HM-116).
    pub const CONFIG_VALUE_INVALID: u16 = 925;
    /// `HBR-0926`: the user config write failed through the atomic seam
    /// (HM-116).
    pub const CONFIG_WRITE_FAILED: u16 = 926;
    /// `HBR-0927`: `config edit` found no editor to spawn (HM-116).
    pub const CONFIG_EDITOR_UNAVAILABLE: u16 = 927;
    /// `HBR-0928`: the explicit upgrade's release check failed (HM-116).
    pub const UPGRADE_CHECK_FAILED: u16 = 928;
    /// `HBR-0929`: the upgrade apply refused to replace the binary
    /// (HM-116).
    pub const UPGRADE_APPLY_REFUSED: u16 = 929;
    /// `HBR-0930`: a doctor safe fix could not be applied (HM-116).
    pub const DOCTOR_FIX_FAILED: u16 = 930;
}

/// Errors raised by the `hobereau` CLI while wiring the workspace crates.
/// Every variant maps to a registered HBR code via [`CliError::diagnostic`]
/// (A.10 convention).
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The `hobereau.toml` manifest is invalid (`HBR-0901`).
    #[error("hobereau.toml is invalid: {detail}")]
    ManifestInvalid {
        /// What the manifest loader rejected.
        detail: String,
    },
    /// The build orchestration failed (`HBR-0902`): package lowering,
    /// source materialization, toolchain probing or request assembly.
    #[error("build orchestration failed: {detail}")]
    Orchestration {
        /// What the wiring could not do.
        detail: String,
    },
    /// The clean command failed (`HBR-0904`).
    #[error("clean failed: {detail}")]
    CleanFailed {
        /// What could not be removed.
        detail: String,
    },
    /// The verify command's scratch mirror failed to prepare
    /// (`HBR-0903`): the package inputs could not be copied to the fresh
    /// checkout root the mirror build runs in.
    #[error("verify mirror failed: {detail}")]
    VerifyMirror {
        /// What the mirror could not do.
        detail: String,
    },
    /// The why query matched no build evidence (`HBR-0907`): no state
    /// record, journal event or input token carries the queried target,
    /// file or action id.
    #[error("no build evidence matches the query: {query}")]
    WhyUnmatched {
        /// The query that matched nothing.
        query: String,
    },
    /// The diff artifacts are unreadable or unsupported (`HBR-0908`): a
    /// path is missing, a file pair is not Mach-O, or the pair mixes a
    /// file with a directory.
    #[error("diff cannot read the artifacts: {detail}")]
    DiffUnreadable {
        /// What the differ rejected.
        detail: String,
    },
    /// explain was asked for an unregistered code (`HBR-0909`): the text
    /// parses as `HBR-xxxx` but the append-only registry has no entry
    /// under it.
    #[error("no diagnostic is registered under {code}")]
    ExplainUnknownCode {
        /// The code the registry does not carry.
        code: String,
    },
    /// The CLI usage is invalid (`HBR-0905`, exit code 2).
    #[error("usage error: {detail}")]
    Usage {
        /// The invalid usage.
        detail: String,
    },
    /// A cache command (stats/gc/verify) failed (`HBR-0906`).
    #[error("cache operation failed: {detail}")]
    CacheFailed {
        /// What the cache operation could not do.
        detail: String,
    },
    /// `hobereau init` found an existing `hobereau.toml` and `--force`
    /// was not passed (`HBR-0910`, HM-54 A1).
    #[error("hobereau.toml exists at {root}; pass --force to overwrite it")]
    InitRefusesOverwrite {
        /// The init root as the caller passed it.
        root: String,
    },
    /// The profile command cannot read the journal or cannot yield a
    /// coherent profile from it (`HBR-0911`, HM-64).
    #[error("the profile command cannot read the journal at {path}: {detail}")]
    ProfileJournalInvalid {
        /// The journal path the command was given.
        path: String,
        /// What is wrong (the underlying read or analysis error).
        detail: String,
    },
    /// A resource the app ships compiles only through a macOS-only tool,
    /// so the Linux ship path refuses it (HM-102 A3): the message names
    /// the resource, its tool and the option — remote execution (the
    /// native-engine option was withdrawn by ADR-0032, the HM-74 spike).
    #[error(
        "resource {path} ({kind}) compiles only through {tool}, which does not run on a Linux host: {options}"
    )]
    ShipResourceUnsupported {
        /// The repo-relative resource root.
        path: String,
        /// The resource kind (`asset catalog`).
        kind: String,
        /// The macOS-only tool the kind delegates to (`actool`).
        tool: String,
        /// The option the diagnostic names.
        options: String,
    },
    /// The Linux ship path was asked to spawn a macOS-only process
    /// (HM-102 A2): the run's ledger refuses it — a ship that reaches the
    /// IPA has spawned none, by construction.
    #[error(
        "the Linux ship path invoked {tool}, a macOS-only process; the zero-macOS-process contract refuses it"
    )]
    ShipMacOsProcess {
        /// The macOS-only tool the seam was asked to spawn.
        tool: String,
    },
    /// The app does not carry exactly one Swift source for the
    /// cross-compile lane (HM-102 A2, `HBR-0914`).
    #[error("the Linux ship path compiles exactly one Swift source; the app {app} carries {count}")]
    ShipSourceInvalid {
        /// The app's source directory under the repo root.
        app: String,
        /// How many Swift sources it carries.
        count: usize,
    },
    /// The preflight reported an error-severity finding, so the IPA is
    /// not validated (HM-102 A2, `HBR-0915`).
    #[error(
        "the preflight over {ipa} reported {count} error-severity findings; the IPA is not validated: {evidence}"
    )]
    ShipPreflightFailed {
        /// The IPA path the preflight walked.
        ipa: String,
        /// How many error-severity findings it reported.
        count: usize,
        /// The findings' rule and evidence lines.
        evidence: String,
    },
    /// A plan document the cache prefetch cannot use (HM-103 A4,
    /// `HBR-0916`): unreadable, not a hobereau plan document, or an
    /// action node without its key.
    #[error("the plan document {path} is not a hobereau plan document: {detail}")]
    PrefetchPlanInvalid {
        /// The plan document path (repo-relative or absolute).
        path: String,
        /// What is wrong (the read error or the malformed node).
        detail: String,
    },
    /// A recorded swift-testing event stream does not read (HM-107,
    /// `HBR-0917`): the list refuses rather than guessing the cases.
    #[error("the recorded event stream for {target} does not read: {detail}")]
    TestStreamUnreadable {
        /// The test target the stream belongs to.
        target: String,
        /// What the real hbr-test parser refused.
        detail: String,
    },
    /// The swift toolchain does not answer on this host (HM-107,
    /// `HBR-0919`): the run mode spawns the real `swift test` runner
    /// through the sanctioned seam and refuses typed otherwise.
    #[error("the swift toolchain does not answer on this host: {detail}")]
    TestRunnerUnavailable {
        /// The spawn's own diagnostic (the code and message).
        detail: String,
    },
    /// A recorded key preimage does not reconstruct to its recorded key
    /// (HM-109 A2, `HBR-0921`): the rendering is malformed, or its
    /// fields no longer hash to the key the event carries. The
    /// cache-miss doctor refuses to diff what it cannot reconstruct
    /// exactly — never a guessed field.
    #[error("recorded key preimage for {action} does not reconstruct: {detail}")]
    PreimageUnparsable {
        /// The action the rendering claims to describe.
        action: String,
        /// What the reconstruction rejected.
        detail: String,
    },
    /// diff-builds named a build id no journal records (HM-109 A3,
    /// `HBR-0922`).
    #[error("no journal records build {build}")]
    BuildUnrecorded {
        /// The build id that has no journal.
        build: String,
    },
    /// `hobereau help` was asked for a topic the topic registry does not
    /// carry (HM-116, `HBR-0923`).
    #[error("help topic {topic} is not one of the registered topics")]
    HelpTopicUnknown {
        /// The topic the registry does not carry.
        topic: String,
    },
    /// `config get`/`config set` named a key outside the writable config
    /// keys (HM-116, `HBR-0924`).
    #[error("config key {key} is not a writable config key")]
    ConfigKeyUnknown {
        /// The key that is not writable (or unknown).
        key: String,
    },
    /// `config set` was handed a value the key's schema rejects (HM-116,
    /// `HBR-0925`): the layered configuration refuses it at resolve time.
    #[error("config value for {key} is invalid: {detail}")]
    ConfigValueInvalid {
        /// The key whose value was refused.
        key: String,
        /// What the resolution rejected.
        detail: String,
    },
    /// `config set`/`config edit` could not persist the user config
    /// (HM-116, `HBR-0926`).
    #[error("the user config cannot be written: {detail}")]
    ConfigWriteFailed {
        /// What the atomic write rejected.
        detail: String,
    },
    /// `config edit` found no editor to spawn (HM-116, `HBR-0927`).
    #[error("no editor is available for config edit: {detail}")]
    ConfigEditorUnavailable {
        /// What the editor lookup found.
        detail: String,
    },
    /// `hobereau upgrade` could not complete its release check (HM-116,
    /// `HBR-0928`).
    #[error("the upgrade check failed: {detail}")]
    UpgradeCheckFailed {
        /// What the check could not do.
        detail: String,
    },
    /// `hobereau upgrade --apply` refused to replace the binary (HM-116,
    /// `HBR-0929`).
    #[error("the upgrade apply refused: {detail}")]
    UpgradeApplyRefused {
        /// What the apply refused.
        detail: String,
    },
    /// `doctor --fix` could not apply a safe fix (HM-116, `HBR-0930`).
    #[error("the doctor safe fix for {check} failed: {detail}")]
    DoctorFixFailed {
        /// The check whose fix failed.
        check: String,
        /// What the fix could not do.
        detail: String,
    },
    /// The support bundle was refused by its own redaction scan
    /// (`HBR-0932`, HM-124 A1): a bundle byte carries a registered
    /// secret, the absolute home path or the username.
    #[error("the support bundle was refused: {detail}")]
    BundleRefused {
        /// What the scan hit, with the entry named.
        detail: String,
    },
    /// (`HBR-0934`, HM-125 A3): an experimental surface ran without its
    /// unstable gate — the feature is registered but neither the
    /// `--unstable` flag nor the `[unstable]` table enabled it.
    #[error("the unstable feature {feature:?} is not enabled, which {surface} needs")]
    UnstableDisabled {
        /// The registered feature name (`remote-cache`).
        feature: String,
        /// The surface that needs the feature (`cache prefetch --remote`).
        surface: String,
    },
    /// The selected project root carries no usable project frontier
    /// (`HBR-0935`): neither a `Package.swift` nor exactly one
    /// `.xcodeproj` bundle, or the chosen `.xcodeproj` has no readable
    /// `project.pbxproj`.
    #[error("the project root carries no usable project frontier: {detail}")]
    ProjectFrontierInvalid {
        /// What the frontier detection rejected.
        detail: String,
    },
    /// A workspace crate reported a [`Diagnostic`] (its own registered
    /// code rides through): the command failed, exit code 1.
    #[error("{}", .0.message())]
    Failure(Diagnostic),
}

/// The internal-error message the crash handler prints (HM-124 A2): the
/// `HBR-0933` diagnostic text — the panic and the report file's path —
/// rendered the way every other CLI diagnostic renders.
#[must_use]
pub fn internal_error_message(panic: &str, report_path: &std::path::Path) -> String {
    let diagnostic = plain(
        codes::CRASH_REPORT_INTERNAL,
        format!(
            "internal error: {panic} (the crash report is at {})",
            report_path.display()
        ),
        "inspect the crash report file and attach the reviewed support bundle when \
         reporting; nothing was sent anywhere",
        report_path.display().to_string(),
    );
    hbr_diag::render_human(&diagnostic)
}

impl CliError {
    /// Maps this error into its registered [`Diagnostic`].
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            CliError::ManifestInvalid { detail } => plain(
                codes::MANIFEST_INVALID,
                format!("hobereau.toml is invalid: {detail}"),
                "fix the manifest per the phase-1 schema ([project] with name, platforms, \
                 min_os; optional [toolchain], [link], [cache], [build] sections)",
                detail.clone(),
            ),
            CliError::Orchestration { detail } => plain(
                codes::ORCHESTRATION,
                format!("build orchestration failed: {detail}"),
                "check the Package.swift subset (HM-21), the target source layout and the \
                 toolchain probe (HBR_DEVELOPER_DIR); the underlying diagnostic names the \
                 stage",
                detail.clone(),
            ),
            CliError::CleanFailed { detail } => plain(
                codes::CLEAN_FAILED,
                format!("clean failed: {detail}"),
                "remove <repo>/build and <repo>/.hobereau manually if the removal keeps \
                 failing; the global cache is never touched by clean",
                detail.clone(),
            ),
            CliError::VerifyMirror { detail } => plain(
                codes::VERIFY_MIRROR,
                format!("verify mirror failed: {detail}"),
                "the scratch mirror copies package inputs (Package.swift, sources, resources) \
                 into a fresh root; check disk space and permissions",
                detail.clone(),
            ),
            CliError::WhyUnmatched { query } => plain(
                codes::WHY_UNMATCHED,
                format!("no build evidence matches the query: {query}"),
                "run `hobereau build` first — why reads the per-repo state and the build \
                 journals; query a target name (HelloApp), a repo-relative file \
                 (Sources/HelloApp/main.swift) or an action id (swiftc:<module>, \
                 scan:<module>, link:<target>, bundle:<target>)",
                query.clone(),
            ),
            CliError::DiffUnreadable { detail } => plain(
                codes::DIFF_UNREADABLE,
                format!("diff cannot read the artifacts: {detail}"),
                "diff compares two repo-relative files (Mach-O, parsed headers, load \
                 commands, sections and symbols) or two directories (bundle trees); check \
                 both paths exist under the worktree root and form a file pair or a \
                 directory pair",
                detail.clone(),
            ),
            CliError::ExplainUnknownCode { code } => plain(
                codes::EXPLAIN_UNKNOWN_CODE,
                format!("no diagnostic is registered under {code}"),
                "the registered codes live in crates/hbr-diag/registry.toml with their \
                 owning blocks; explain prints the long-form text for every registered \
                 HBR-xxxx code",
                code.clone(),
            ),
            CliError::Usage { detail } => plain(
                codes::USAGE,
                format!("usage error: {detail}"),
                "run `hobereau <command> --help` for the exact surface: doctor | plan | \
                 build | clean | cache (stats | gc | verify) | verify | why | graph | \
                 diff | explain with --repo, --json, --dry-run, --jobs, --linker, \
                 --verify-cas, --verbose",
                detail.clone(),
            ),
            CliError::CacheFailed { detail } => plain(
                codes::CACHE_FAILED,
                format!("cache operation failed: {detail}"),
                "check the cache directory for permissions and disk space; `hobereau cache \
                 verify` quarantines corrupt blobs and `hobereau cache gc` sweeps blobs no \
                 repo state or action-cache manifest references",
                detail.clone(),
            ),
            // Foreign diagnostics keep their own registered code.
            CliError::BundleRefused { detail } => plain(
                codes::BUNDLE_REFUSED,
                format!("the support bundle was refused: {detail}"),
                "the bundle's contents carried redacted material (a registered secret, \
                 the absolute home path or the username); remove the source of the leak \
                 and re-plan the bundle",
                detail.clone(),
            ),
            CliError::UnstableDisabled { .. } => hm125_diagnostic(self),
            CliError::ProjectFrontierInvalid { detail } => project_frontier_diagnostic(detail),
            CliError::Failure(diagnostic) => diagnostic.clone(),
            CliError::InitRefusesOverwrite { root } => plain(
                codes::INIT_REFUSES_OVERWRITE,
                format!("hobereau.toml exists at {root}; pass --force to overwrite it"),
                "rerun with --force to overwrite the existing manifest, or keep it and edit \
                 it by hand; init never rewrites an existing manifest without the flag",
                root.clone(),
            ),
            CliError::ProfileJournalInvalid { path, detail } => plain(
                codes::PROFILE_JOURNAL_INVALID,
                format!("the profile command cannot read the journal at {path}: {detail}"),
                "pass the NDJSON journal a build wrote under .hobereau/journal (or any file \
                 JournalReader::read_all parses); the profile command answers any journal path",
                path.clone(),
            ),
            CliError::ShipResourceUnsupported {
                path,
                kind,
                tool,
                options,
            } => plain(
                codes::SHIP_RESOURCE_UNSUPPORTED,
                format!(
                    "resource {path} ({kind}) compiles only through {tool}, which does not run on a \
                     Linux host: {options}"
                ),
                "route the compile through remote execution on a macOS worker (the hbr-remote \
                 RemoteRunner decorates the tool seam, HM-99) or drop the resource; the native \
                 .car writer was closed NO-GO by the HM-74 spike (ADR-0032) — `hobereau doctor \
                 --host linux` lists every unsupported resource",
                path.clone(),
            ),
            CliError::ShipMacOsProcess { tool } => plain(
                codes::SHIP_MACOS_PROCESS,
                format!(
                    "the Linux ship path invoked {tool}, a macOS-only process; the \
                     zero-macOS-process contract refuses it"
                ),
                "the ship path never spawns macOS tools: the re-seal (hbr-sign) and the archive \
                 (hbr-dist) run in process; route a closed resource tool through remote \
                 execution on a macOS worker (HM-99) and report the invocation if the path \
                 itself issued it",
                tool.clone(),
            ),
            CliError::ShipSourceInvalid { app, count } => plain(
                codes::SHIP_SOURCE_INVALID,
                format!(
                    "the Linux ship path compiles exactly one Swift source; the app {app} carries {count}"
                ),
                "give the app exactly one Swift entry source (the hbr-sdk cross-compile lane \
                 compiles one file, HM-101); an app with several sources waits for that lane \
                 to grow a module compile",
                app.clone(),
            ),
            CliError::ShipPreflightFailed {
                ipa,
                count,
                evidence,
            } => plain(
                codes::SHIP_PREFLIGHT_FAILED,
                format!(
                    "the preflight over {ipa} reported {count} error-severity findings; the IPA \
                     is not validated: {evidence}"
                ),
                "fix every error-severity finding the preflight report names (HM-84's rules \
                 carry each remediation) and ship again; the store refuses the artifact otherwise",
                evidence.clone(),
            ),
            CliError::PrefetchPlanInvalid { path, detail } => plain(
                codes::PREFETCH_PLAN_INVALID,
                format!("the plan document {path} is not a hobereau plan document: {detail}"),
                "pass the plan `hobereau plan --json` wrote (its actions' keys are the \
                 prefetch's input); an empty path means the plan document itself was not \
                 parseable before a path was known",
                detail.clone(),
            ),
            CliError::TestStreamUnreadable { target, detail } => plain(
                codes::TEST_STREAM_UNREADABLE,
                format!("the recorded event stream for {target} does not read: {detail}"),
                "run `hobereau test` once — the real runner records its stream at \
                 .hobereau/test-streams/<target>.jsonl through the documented \
                 --event-stream-output-path, and the list reads the same bytes through the \
                 real hbr-test parser; a hand-edited stream refuses typed",
                detail.clone(),
            ),
            CliError::TestRunnerUnavailable { detail } => plain(
                codes::TEST_RUNNER_UNAVAILABLE,
                format!("the swift toolchain does not answer on this host: {detail}"),
                "install a Swift toolchain (swift.org) so `swift test` can run; the run mode \
                 spawns the real runner through the sanctioned ToolDriver seam and never \
                 fakes a run",
                detail.clone(),
            ),
            CliError::PreimageUnparsable { action, detail } => plain(
                codes::PREIMAGE_UNPARSABLE,
                format!("recorded key preimage for {action} does not reconstruct: {detail}"),
                "rebuild so the journal records a fresh preimage rendering; the doctor diffs \
                 only renderings the hbr-cas explain shape reconstructs and never guesses a \
                 field",
                detail.clone(),
            ),
            CliError::BuildUnrecorded { build } => plain(
                codes::BUILD_JOURNAL_UNRECORDED,
                format!("no journal records build {build}"),
                "run `hobereau build` first; diff-builds compares the journals of two recorded \
                 builds under the configured cache directory",
                build.clone(),
            ),
            CliError::HelpTopicUnknown { .. }
            | CliError::ConfigKeyUnknown { .. }
            | CliError::ConfigValueInvalid { .. }
            | CliError::ConfigWriteFailed { .. }
            | CliError::ConfigEditorUnavailable { .. }
            | CliError::UpgradeCheckFailed { .. }
            | CliError::UpgradeApplyRefused { .. }
            | CliError::DoctorFixFailed { .. } => hm116_diagnostic(self),
        }
    }

    /// The exit code this error maps to (A.11): failure `1`, usage `2`.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            CliError::Usage { .. } => 2,
            _ => 1,
        }
    }
}

/// The HM-55 A4 xcodeproj frontier refusal's mapping (`HBR-0935`): split
/// out of [`CliError::diagnostic`] so the big match stays under the line
/// budget.
fn project_frontier_diagnostic(detail: &str) -> Diagnostic {
    plain(
        codes::PROJECT_FRONTIER_INVALID,
        format!("the project root carries no usable project frontier: {detail}"),
        "place a Package.swift or an .xcodeproj at the selected project root; \
         Package.swift wins when both are present, and a root carrying several \
         .xcodeproj bundles must select one with --project",
        detail.to_owned(),
    )
}

/// The HM-125 refusal's mapping (`HBR-0934`): split out of the big
/// match so it stays under the line budget.
fn hm125_diagnostic(error: &CliError) -> Diagnostic {
    let CliError::UnstableDisabled { feature, surface } = error else {
        unreachable!("hm125_diagnostic names the unstable refusal only")
    };
    plain(
        codes::UNSTABLE_DISABLED,
        format!("the unstable feature {feature:?} is not enabled, which {surface} needs"),
        "run `hobereau unstable list` for the registered features and their \
         description; enable the gate with --unstable <feature> (repeatable) or the \
         [unstable] features table in hobereau.toml",
        format!("{feature} at {surface}"),
    )
}

/// The HM-116 refusals' mapping (HBR-0923..0930): split out of
/// [`CliError::diagnostic`] so the big match stays under the line budget.
fn hm116_diagnostic(error: &CliError) -> Diagnostic {
    match error {
        CliError::HelpTopicUnknown { topic } => plain(
            codes::HELP_TOPIC_UNKNOWN,
            format!("help topic {topic} is not one of the registered topics"),
            "run `hobereau help topics` for the topic list; `hobereau help <subcommand>` \
    renders the subcommand's own help",
            topic.clone(),
        ),
        CliError::ConfigKeyUnknown { key } => plain(
            codes::CONFIG_KEY_UNKNOWN,
            format!("config key {key} is not a writable config key"),
            "run `hobereau config list` for the writable keys; `config set` writes the \
    user layer only, the manifest and the HBR_* env keep their precedence",
            key.clone(),
        ),
        CliError::ConfigValueInvalid { key, detail } => plain(
            codes::CONFIG_VALUE_INVALID,
            format!("config value for {key} is invalid: {detail}"),
            "check the value against the key's schema in the layered configuration; \
    `config get <key>` shows the effective value and the layer that won before \
    the write",
            detail.clone(),
        ),
        CliError::ConfigWriteFailed { detail } => plain(
            codes::CONFIG_WRITE_FAILED,
            format!("the user config cannot be written: {detail}"),
            "check the file's permissions at the reported path; the write rides the \
    atomic seam, so a failed write never truncates the existing user config",
            detail.clone(),
        ),
        CliError::ConfigEditorUnavailable { detail } => plain(
            codes::CONFIG_EDITOR_UNAVAILABLE,
            format!("no editor is available for config edit: {detail}"),
            "export EDITOR (or VISUAL) to the editor binary's name or path; `config edit` \
    spawns that editor over the user config file and saves through the atomic \
    seam",
            detail.clone(),
        ),
        CliError::UpgradeCheckFailed { detail } => plain(
            codes::UPGRADE_CHECK_FAILED,
            format!("the upgrade check failed: {detail}"),
            "check the network and retry; the upgrade check is the only networked surface \
    and never runs implicitly, so an offline host answers typed instead of \
    phoning home",
            detail.clone(),
        ),
        CliError::UpgradeApplyRefused { detail } => plain(
            codes::UPGRADE_APPLY_REFUSED,
            format!("the upgrade apply refused: {detail}"),
            "check the downloaded archive's layout and the reported reason; apply \
    replaces the running binary only after the archive extracts a `hobereau` \
    file and the replacement moves atomically",
            detail.clone(),
        ),
        CliError::DoctorFixFailed { check, detail } => plain(
            codes::DOCTOR_FIX_FAILED,
            format!("the doctor safe fix for {check} failed: {detail}"),
            "fix the reported cause by hand and rerun `hobereau doctor --fix`; the fix \
    pass reports every check it repaired and never touches a check without a \
    known safe fix",
            detail.clone(),
        ),
        _ => error.diagnostic(),
    }
}

/// Builds a CLI diagnostic with the origin/detail context convention.
fn plain(code: u16, message: String, remediation: &str, detail: String) -> Diagnostic {
    Diagnostic::new(Code::new(code), message, remediation)
        .with_context("origin", "hbr-cli")
        .with_context("detail", detail)
}

/// Convenience alias for `hbr-cli` results.
pub type CliResult<T> = Result<T, CliError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(CliError, &str); 19] = [
            (
                CliError::ManifestInvalid {
                    detail: "no [project]".to_owned(),
                },
                "HBR-0901",
            ),
            (
                CliError::Orchestration {
                    detail: "no sources".to_owned(),
                },
                "HBR-0902",
            ),
            (
                CliError::VerifyMirror {
                    detail: "copy failed".to_owned(),
                },
                "HBR-0903",
            ),
            (
                CliError::CleanFailed {
                    detail: "busy".to_owned(),
                },
                "HBR-0904",
            ),
            (
                CliError::Usage {
                    detail: "bad flag".to_owned(),
                },
                "HBR-0905",
            ),
            (
                CliError::CacheFailed {
                    detail: "store unreadable".to_owned(),
                },
                "HBR-0906",
            ),
            (
                CliError::WhyUnmatched {
                    query: "Nope".to_owned(),
                },
                "HBR-0907",
            ),
            (
                CliError::DiffUnreadable {
                    detail: "not mach-o".to_owned(),
                },
                "HBR-0908",
            ),
            (
                CliError::ExplainUnknownCode {
                    code: "HBR-9999".to_owned(),
                },
                "HBR-0909",
            ),
            (
                CliError::ShipResourceUnsupported {
                    path: "App/Base.lproj/Main.storyboard".to_owned(),
                    kind: "storyboard".to_owned(),
                    tool: "ibtool".to_owned(),
                    options: "remote execution".to_owned(),
                },
                "HBR-0912",
            ),
            (
                CliError::ShipMacOsProcess {
                    tool: "codesign".to_owned(),
                },
                "HBR-0913",
            ),
            (
                CliError::ShipSourceInvalid {
                    app: "HelloShip".to_owned(),
                    count: 0,
                },
                "HBR-0914",
            ),
            (
                CliError::ShipPreflightFailed {
                    ipa: "HelloShip.ipa".to_owned(),
                    count: 1,
                    evidence: "minimum-os-version: below the floor".to_owned(),
                },
                "HBR-0915",
            ),
            (
                CliError::PrefetchPlanInvalid {
                    path: "hobereau-plan.json".to_owned(),
                    detail: "the action a1 carries no key".to_owned(),
                },
                "HBR-0916",
            ),
            (
                CliError::TestStreamUnreadable {
                    target: "HelloAppTests".to_owned(),
                    detail: "an unknown stream version refuses typed".to_owned(),
                },
                "HBR-0917",
            ),
            (
                CliError::TestRunnerUnavailable {
                    detail: "1006: the tool cannot spawn".to_owned(),
                },
                "HBR-0919",
            ),
            (
                CliError::PreimageUnparsable {
                    action: "clang:lib".to_owned(),
                    detail: "argv[2] is not a lit".to_owned(),
                },
                "HBR-0921",
            ),
            (
                CliError::BuildUnrecorded {
                    build: "nope".to_owned(),
                },
                "HBR-0922",
            ),
            (
                CliError::BundleRefused {
                    detail: "versions.json: carries a registered secret".to_owned(),
                },
                "HBR-0932",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        let unsupported = CliError::ShipResourceUnsupported {
            path: "App/Base.lproj/Main.storyboard".to_owned(),
            kind: "storyboard".to_owned(),
            tool: "ibtool".to_owned(),
            options: "remote execution".to_owned(),
        };
        assert!(
            matches!(unsupported, CliError::ShipResourceUnsupported { .. }),
            "the ship refusal is its own variant"
        );
        assert_eq!(
            CliError::Failure(Diagnostic::new(
                Code::new(601),
                "source unreadable",
                "check the file"
            ))
            .diagnostic()
            .code()
            .to_string(),
            "HBR-0601",
            "foreign diagnostics keep their own registered code"
        );
        assert_eq!(
            CliError::Usage {
                detail: String::new()
            }
            .exit_code(),
            2
        );
        assert_eq!(
            CliError::Orchestration {
                detail: String::new()
            }
            .exit_code(),
            1
        );
    }
}
