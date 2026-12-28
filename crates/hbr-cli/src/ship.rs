//! The HM-102 Linux ship path: the limits registry for unsupported
//! resources, the census that applies it, and the composed pipeline
//! "sources to a signed, validated IPA with no Mac in the loop".
//!
//! The limits registry ([`SHIP_LIMITS`]) is the scope's "limits registry
//! for unsupported resources": every resource kind whose compile needs a
//! closed Apple tool that exists only on macOS, the tool's real registry
//! name (the `hbr-resources` constants — never a second spelling), and
//! what a Linux host can do about it. The resource kinds a native engine
//! compiles are not registry rows: [`census`] resolves them through the
//! REAL `hbr_resources::ResourceRuleSet::rule_for` seam, so the census and
//! the compile can never disagree about which engine owns a file.
//!
//! The FENCE holds in the registry's data: storyboards and Metal carry
//! `Remote` only — no native option is ever named for them. Asset
//! catalogs are `Remote` too: the HM-74 spike closed the native .car
//! writer as NO-GO (`docs/adr/0032-native-car-writer-no-go.md`), so the
//! native-engine option is withdrawn and remote execution is the only
//! honest answer for every macOS-only kind.
//!
//! Plan pins (quoted verbatim from `milestones/HM-102.md`):
//!
//! > **A3** "An unsupported resource on a Linux host yields a typed
//! > diagnostic naming the remote-execution or native-engine option."
//!
//! > **A2** "The Linux pipeline from sources to a validated, signed IPA
//! > runs with zero macOS processes when the app has no unsupported
//! > resources (T4)."
//!
//! The pipeline ([`run_linux_ship`]) composes the REAL stage seams —
//! `hbr-sdk`'s cross-compile, `hbr-resources`' native engines,
//! `hbr-bundle`'s flat assembly, `hbr-sign`'s flat re-seal, `hbr-dist`'s
//! IPA writer, preflight and `UploadBackend` — behind a tool-seam ledger
//! (`ShipToolGuard`) that refuses every macOS-only process before the
//! inner driver can spawn it: a run that reaches its IPA has spawned
//! none, by construction.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hbr_bundle::{
    BundleIdentity, BundlePlan, PlatformBundlePolicy, PlistEntry, parse_info_plist_xml,
};
use hbr_diag::{Code, Diagnostic};
use hbr_dist::{
    DeliveryState, IpaLayout, PreflightFinding, PreflightInput, PreflightReport, PreflightSeverity,
    UploadBackend, UploadSpec, preflight, write_ipa,
};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_model::{Destination, Environment, Platform, Product};
use hbr_resources::{
    ACTOOL_TOOL, Engine, IBTOOL_TOOL, MAPC_TOOL, METAL_TOOL, MOMC_TOOL, NativeEngine,
    ResourceOutputPlan, ResourceRule, ResourceRuleSet, compile_resources,
};
use hbr_sdk::compile::{AppleTarget, CrossCompileReport, CrossCompileRequest};
use hbr_sign::{ResealReport, reseal_flat};
use serde_json::{Value, json};

use crate::error::{CliError, CliResult};

/// What a Linux host can do with a resource kind its tool cannot
/// compile here. One posture remains: the HM-74 spike closed the
/// native .car writer NO-GO (`docs/adr/0032-native-car-writer-no-go.md`),
/// withdrawing the tracked native-engine option, so every macOS-only
/// kind routes through remote execution on a macOS worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxPosture {
    /// Only remote execution on a macOS worker compiles it (the
    /// `hbr-remote` `RemoteRunner` decorates the tool seam, HM-99).
    Remote,
}

impl LinuxPosture {
    /// The option the A3 diagnostic names for this posture.
    #[must_use]
    pub const fn options(self) -> &'static str {
        match self {
            Self::Remote => "remote execution",
        }
    }
}

/// One row of the limits registry: a resource kind, the file or
/// directory suffixes that identify it, the closed macOS tool its compile
/// delegates to and the Linux posture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShipLimit {
    /// The kind name the diagnostic carries (`asset catalog`).
    pub kind: &'static str,
    /// The matched suffixes (a file or a bundle directory).
    pub suffixes: &'static [&'static str],
    /// The macOS-only tool (the `hbr-resources` registry name).
    pub tool: &'static str,
    /// What a Linux host can do.
    pub posture: LinuxPosture,
}

/// The Linux ship limits registry, in kind-name order. The tool names
/// are the real `hbr-resources` constants: a rename upstream moves the
/// census with it.
pub const SHIP_LIMITS: &[ShipLimit] = &[
    ShipLimit {
        kind: "asset catalog",
        suffixes: &[".xcassets"],
        tool: ACTOOL_TOOL,
        // ADR-0032 (the HM-74 spike) closed the native .car writer
        // NO-GO: remote execution is the only honest option here.
        posture: LinuxPosture::Remote,
    },
    ShipLimit {
        kind: "Core Data model",
        suffixes: &[".xcdatamodeld", ".xcdatamodel"],
        tool: MOMC_TOOL,
        posture: LinuxPosture::Remote,
    },
    ShipLimit {
        kind: "mapping model",
        suffixes: &[".xcmappingmodel"],
        tool: MAPC_TOOL,
        posture: LinuxPosture::Remote,
    },
    ShipLimit {
        kind: "Metal shader",
        suffixes: &[".metal"],
        tool: METAL_TOOL,
        posture: LinuxPosture::Remote,
    },
    ShipLimit {
        kind: "storyboard or xib",
        suffixes: &[".storyboard", ".xib"],
        tool: IBTOOL_TOOL,
        posture: LinuxPosture::Remote,
    },
];

/// The limits registry row a path matches (by the last component's
/// suffix), if any.
#[must_use]
pub fn limit_for(path: &str) -> Option<&'static ShipLimit> {
    let name = path.rsplit('/').next().unwrap_or(path);
    SHIP_LIMITS.iter().find(|limit| {
        limit
            .suffixes
            .iter()
            .any(|suffix| name.len() >= suffix.len() && name.ends_with(suffix))
    })
}

/// The native rule registry the census and the ship pipeline compile
/// through: one rule per native engine, the same shape the `hbr-resources`
/// pins declare. Built once; the data is static and validated at build.
fn native_rules() -> &'static ResourceRuleSet {
    static RULES: OnceLock<ResourceRuleSet> = OnceLock::new();
    RULES.get_or_init(|| {
        ResourceRuleSet::new(
            [
                (".plist", NativeEngine::Plist, true),
                (".strings", NativeEngine::Strings, true),
                (".stringsdict", NativeEngine::Stringsdict, true),
                (".xcstrings", NativeEngine::Catalog, true),
                (".xcprivacy", NativeEngine::Privacy, false),
            ]
            .map(|(suffix, engine, binary)| {
                ResourceRule::new(
                    suffix,
                    Engine::Native(engine),
                    vec![ResourceOutputPlan {
                        output: if binary { "compiled" } else { "validated" }.to_owned(),
                        binary,
                    }],
                )
            })
            .into_iter()
            .map(|rule| rule.expect("a static native rule validates"))
            .collect(),
        )
        .expect("the static native rule registry validates")
    })
}

/// The trees the census never enters: build outputs, VCS state and
/// package-manager scratch are not app resources.
const SKIPPED_TREES: &[&str] = &[
    ".build",
    ".git",
    ".hobereau",
    "DerivedData",
    "build",
    "target",
];

/// A resource a Linux host compiles natively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SupportedResource {
    /// The repo-relative resource path.
    pub path: String,
    /// The native engine that compiles it (`catalog`).
    pub engine: String,
}

/// A resource a Linux host cannot compile: the limits registry row its
/// path matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedResource {
    /// The repo-relative resource root (a bundle directory names the
    /// directory; its nested files never repeat).
    pub path: String,
    /// The kind the registry names.
    pub kind: &'static str,
    /// The macOS-only tool the kind delegates to.
    pub tool: &'static str,
    /// The Linux posture.
    pub posture: LinuxPosture,
}

impl UnsupportedResource {
    /// The option the A3 diagnostic names for this resource.
    #[must_use]
    pub const fn options(&self) -> &'static str {
        self.posture.options()
    }

    /// The typed refusal this resource raises.
    #[must_use]
    pub fn to_error(&self) -> CliError {
        CliError::ShipResourceUnsupported {
            path: self.path.clone(),
            kind: self.kind.to_owned(),
            tool: self.tool.to_owned(),
            options: self.options().to_owned(),
        }
    }
}

/// The census of one source tree: what a Linux host compiles natively
/// and what it cannot. Both lists are sorted by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipCensus {
    /// The natively compiled resources.
    pub supported: Vec<SupportedResource>,
    /// The resources the limits registry matched.
    pub unsupported: Vec<UnsupportedResource>,
}

impl ShipCensus {
    /// Whether the tree ships from a Linux host with native engines only.
    #[must_use]
    pub fn ship_ready(&self) -> bool {
        self.unsupported.is_empty()
    }

    /// The `linux-ship-census-v1` document (sorted, no host state).
    #[must_use]
    pub fn to_json(&self) -> Value {
        let code = format!("HBR-{:04}", crate::error::codes::SHIP_RESOURCE_UNSUPPORTED);
        json!({
            "schema": "linux-ship-census-v1",
            "ship_ready": self.ship_ready(),
            "supported": self
                .supported
                .iter()
                .map(|resource| json!({ "path": resource.path, "engine": resource.engine }))
                .collect::<Vec<_>>(),
            "unsupported": self
                .unsupported
                .iter()
                .map(|resource| json!({
                    "path": resource.path,
                    "kind": resource.kind,
                    "tool": resource.tool,
                    "options": resource.options(),
                    "code": code,
                }))
                .collect::<Vec<_>>(),
        })
    }

    /// The A3 refusal: the sorted-first unsupported resource as the typed
    /// diagnostic.
    ///
    /// # Errors
    ///
    /// [`CliError::ShipResourceUnsupported`] (`HBR-0912`) when any
    /// unsupported resource was censused.
    pub fn check(&self) -> CliResult<()> {
        match self.unsupported.first() {
            Some(resource) => Err(resource.to_error()),
            None => Ok(()),
        }
    }
}

/// Whether `path` sits under a skipped top-level tree.
fn skipped(path: &str) -> bool {
    path.split('/')
        .next()
        .is_some_and(|top| SKIPPED_TREES.contains(&top))
}

/// Whether `path` is nested under the resource root `parent`.
fn nested(path: &str, parent: &str) -> bool {
    path.strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Censuses the tree at `root`: every file the native registry matches is
/// a supported resource; every file or directory the limits registry
/// matches is unsupported, counted once at its root. An `Info.plist` is a
/// bundle descriptor the pipeline merges into the synthesized plist,
/// never a compiled resource.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the tree cannot be
/// walked.
pub fn census(root: &Path) -> CliResult<ShipCensus> {
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| CliError::Orchestration {
        detail: format!("the tree {} cannot be walked: {error}", root.display()),
    })?;
    let rules = native_rules();
    let mut census = ShipCensus::default();
    for token in tokens {
        let path = token.as_str();
        if skipped(path)
            || census
                .unsupported
                .iter()
                .any(|seen| nested(path, &seen.path))
        {
            continue;
        }
        if let Some(limit) = limit_for(path) {
            census.unsupported.push(UnsupportedResource {
                path: path.to_owned(),
                kind: limit.kind,
                tool: limit.tool,
                posture: limit.posture,
            });
            continue;
        }
        let is_dir =
            std::fs::metadata(root.join(token.as_path())).is_ok_and(|metadata| metadata.is_dir());
        if is_dir
            || path.rsplit('/').next() == Some("Info.plist")
            || path.rsplit('/').next() == Some("PkgInfo")
        {
            continue;
        }
        if let Some(rule) = rules.rule_for(path)
            && let Engine::Native(engine) = &rule.engine
        {
            census.supported.push(SupportedResource {
                path: path.to_owned(),
                engine: engine.name().to_owned(),
            });
        }
    }
    Ok(census)
}

/// Censuses the tree and refuses it typed when any unsupported resource
/// ships in it — the gate the pipeline runs before any tool does.
///
/// # Errors
///
/// [`CliError::ShipResourceUnsupported`] (`HBR-0912`) for the
/// sorted-first unsupported resource; [`CliError::Orchestration`] when
/// the tree cannot be walked.
pub fn require_ship_ready(root: &Path) -> CliResult<ShipCensus> {
    let census = census(root)?;
    census.check()?;
    Ok(census)
}

// ===== The composed pipeline (A2) =====

/// The `linux-ship-report-v1` document schema.
pub const SHIP_REPORT_SCHEMA: &str = "linux-ship-report-v1";

/// The macOS-only processes the Linux ship path never spawns: the closed
/// Apple resource tools (the limits registry's rows), the macOS
/// signer / archiver / packager family and Apple's upload transport.
/// Every invocation through the tool seam is checked against this list
/// BEFORE the inner driver spawns it.
const MACOS_ONLY_TOOLS: &[&str] = &[
    "actool",
    "codesign",
    "hdiutil",
    "ibtool",
    "installer",
    "iTMSTransporter",
    "mapc",
    "metal",
    "momc",
    "pkgutil",
    "stapler",
    "xcodebuild",
    "xcrun",
];

/// The tool name of an argv: `argv[0]`'s last path component
/// (`/usr/bin/codesign` → `codesign`); empty for an empty argv.
fn tool_name(argv: &[String]) -> &str {
    argv.first()
        .map_or("", |first| first.rsplit('/').next().unwrap_or_default())
}

/// The zero-macOS-process ledger: the decorator the pipeline wraps
/// around the caller's tool seam. Every invocation is recorded; a
/// macOS-only tool is refused (`HBR-0913`) before the inner driver is
/// consulted, so a report can only exist for a run that spawned none.
struct ShipToolGuard<'a> {
    /// The caller's real seam (the `FakeDriver` in T2, the `RealDriver`
    /// in T4).
    inner: &'a dyn ToolDriver,
    /// The ledger: the tool name of every invocation, in call order.
    tools: Mutex<Vec<String>>,
    /// The macOS-only tool the ledger refused, when it refused one.
    refused: Mutex<Option<String>>,
}

impl<'a> ShipToolGuard<'a> {
    fn new(inner: &'a dyn ToolDriver) -> Self {
        Self {
            inner,
            tools: Mutex::new(Vec::new()),
            refused: Mutex::new(None),
        }
    }

    /// The ledger: the tool name of every invocation, in call order.
    fn tools(&self) -> Vec<String> {
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The macOS-only tool the ledger refused, when it refused one.
    fn refused(&self) -> Option<String> {
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl ToolDriver for ShipToolGuard<'_> {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let tool = tool_name(&req.argv);
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tool.to_owned());
        if let Some(macos) = MACOS_ONLY_TOOLS.iter().find(|name| **name == tool) {
            *self.refused.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((*macos).to_owned());
            return Err(Diagnostic::new(
                Code::new(crate::error::codes::SHIP_MACOS_PROCESS),
                format!(
                    "the Linux ship path invoked {macos}, a macOS-only process; the \
                     zero-macOS-process contract refuses it"
                ),
                "the ship path never spawns macOS tools: the re-seal (hbr-sign) and the \
                 archive (hbr-dist) run in process; route a closed resource tool through \
                 remote execution on a macOS worker (HM-99)",
            ));
        }
        self.inner.run(req)
    }
}

/// The inputs of one Linux ship run. Every field is a build input (never
/// read from the host): the caller supplies the probed `swift_version`
/// and the imported SDK root, exactly as the cross-compile lane does.
pub struct LinuxShipRequest<'a> {
    /// The repo root: the app's directory and its resources live under
    /// it, and the census walks it.
    pub root: &'a Path,
    /// The app's source directory under the root (`HelloShip`): exactly
    /// one Swift source and its resources.
    pub app: &'a str,
    /// The product name — the executable's name and the bundle's stem.
    pub name: &'a str,
    /// `CFBundleIdentifier` and the sealed `CodeDirectory` identity.
    pub bundle_identifier: &'a str,
    /// `CFBundleShortVersionString`.
    pub version: &'a str,
    /// `CFBundleVersion`.
    pub build: &'a str,
    /// `MinimumOSVersion` — the iOS deployment minimum.
    pub min_os: &'a str,
    /// The imported SDK root (`hobereau sdk import` produced it).
    pub sdk_root: &'a Path,
    /// The user-supplied Darwin Swift resource root (a toolchain's
    /// `usr/lib/swift` or an SE-0387 Swift SDK's Swift resources) the
    /// plan passes as `-resource-dir`; `None` on a macOS host, where the
    /// toolchain default carries the platform support files.
    pub swift_resource_dir: Option<&'a Path>,
    /// The probe's `swift --version` first line (ADR-0031's matrix input).
    pub swift_version: &'a str,
    /// The scratch root: the staging tree, the resources compile and the
    /// final `<name>.ipa` land under it.
    pub work_dir: &'a Path,
    /// The `--as-of` instant the preflight's date-dependent rules honor
    /// (`YYYY-MM-DD`).
    pub as_of: &'a str,
    /// The upload backend; `None` stops the run at the validated, signed
    /// IPA (uploading is an outward action — it rides only an explicit
    /// backend).
    pub upload: Option<Arc<dyn UploadBackend>>,
}

/// What one upload through the `UploadBackend` trait produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadOutcome {
    /// The backend variant that drove it (`asc-api`).
    pub backend: String,
    /// The reservation id the start created.
    pub upload_id: String,
    /// The delivery state the status poll reported.
    pub state: DeliveryState,
    /// How many bytes rode the chunks (the whole IPA).
    pub bytes: u64,
}

/// What one Linux ship run produced, for the caller and the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxShipReport {
    /// The census the A3 gate ran first.
    pub census: ShipCensus,
    /// The imported SDK's version the matrix gated on.
    pub sdk_version: String,
    /// The cross-compile: the executed argv and the executable's digest.
    pub compile: CrossCompileReport,
    /// The assembled, re-sealed flat bundle.
    pub app_dir: PathBuf,
    /// The IPA the run wrote (`<work_dir>/<name>.ipa`).
    pub ipa_path: PathBuf,
    /// The IPA's sorted zip entry names.
    pub ipa_layout: IpaLayout,
    /// The IPA file's BLAKE3 hex digest.
    pub ipa_digest: String,
    /// The re-seal: identity, blob and `CodeResources` digests.
    pub seal: ResealReport,
    /// The shipped executable's pre-signature digest (HM-102 A1): the
    /// value the T4 comparison job checks against the macOS host's.
    pub pre_signature_digest: String,
    /// The preflight report over the IPA (no error-severity finding rides
    /// a successful run).
    pub preflight: PreflightReport,
    /// The upload outcome, when a backend rode the request.
    pub upload: Option<UploadOutcome>,
    /// The ledger: every tool the run invoked, in call order.
    pub tools: Vec<String>,
    /// How many of them were macOS-only processes (always `0` here — the
    /// ledger refuses the run otherwise).
    pub macos_processes: usize,
}

impl LinuxShipReport {
    /// The `linux-ship-report-v1` document: the stage reports beside the
    /// ledger (no host state beyond the work paths).
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "schema": SHIP_REPORT_SCHEMA,
            "target": AppleTarget::IosDevice.triple(),
            "sdk_version": self.sdk_version,
            "compile": self.compile.to_json(),
            "app_dir": self.app_dir.display().to_string(),
            "ipa": {
                "path": self.ipa_path.display().to_string(),
                "digest": self.ipa_digest,
                "entries": self.ipa_layout.entries,
            },
            "seal": {
                "identifier": self.seal.identifier,
                "blob_sha256": self.seal.blob_sha256,
                "code_resources_sha256": self.seal.code_resources_sha256,
                "code_slots": self.seal.code_slots,
                "special_slots": self.seal.special_slots,
                "pre_signature_digest": self.pre_signature_digest,
                "mechanism": match self.seal.mechanism {
                    hbr_sign::SealMechanism::Appended => "appended",
                    hbr_sign::SealMechanism::ReAppended => "re-appended",
                    hbr_sign::SealMechanism::Patched { .. } => "patched",
                },
            },
            "preflight": {
                "as_of": self.preflight.as_of,
                "rules_evaluated": self.preflight.rules_evaluated,
                "rules_skipped": self.preflight.rules_skipped,
                "findings": self
                    .preflight
                    .findings
                    .iter()
                    .map(|finding| json!({
                        "rule_id": finding.rule_id,
                        "severity": finding.severity.name(),
                        "evidence": finding.evidence,
                        "remediation": finding.remediation,
                    }))
                    .collect::<Vec<_>>(),
            },
            "upload": self.upload.as_ref().map(|outcome| json!({
                "backend": outcome.backend,
                "upload_id": outcome.upload_id,
                "state": format!("{:?}", outcome.state),
                "bytes": outcome.bytes,
            })),
            "tools": self.tools,
            "macos_processes": self.macos_processes,
        })
    }
}

/// Runs the Linux ship path end to end: sources → cross-compile → native
/// resources → flat bundle → re-seal → IPA → preflight (→ upload, when a
/// backend rides the request). The A3 gate runs first, every tool
/// invocation rides the ledger, and a successful report means a
/// validated, signed IPA produced with zero macOS processes.
///
/// # Errors
///
/// [`CliError::ShipResourceUnsupported`] (`HBR-0912`) for an unsupported
/// resource; [`CliError::ShipSourceInvalid`] (`HBR-0914`) when the app
/// does not carry exactly one Swift source; [`CliError::ShipMacOsProcess`]
/// (`HBR-0913`) when the ledger refused a macOS-only tool;
/// [`CliError::ShipPreflightFailed`] (`HBR-0915`) for an error-severity
/// preflight finding; [`CliError::Orchestration`] (`HBR-0902`) for an
/// unreadable tree; [`CliError::Failure`] carrying a stage crate's own
/// registered diagnostic.
pub fn run_linux_ship(
    request: &LinuxShipRequest<'_>,
    driver: &dyn ToolDriver,
) -> CliResult<LinuxShipReport> {
    // A3 first: no tool runs over a tree carrying an unsupported resource.
    let census = require_ship_ready(request.root)?;
    let app_dir = request.root.join(request.app);
    let sources = swift_sources(&app_dir)?;
    if sources.len() != 1 {
        return Err(CliError::ShipSourceInvalid {
            app: request.app.to_owned(),
            count: sources.len(),
        });
    }
    let guard = ShipToolGuard::new(driver);
    let result = ship(request, census, &sources[0], &guard);
    // The ledger outranks a wrapped refusal: a stage folds the driver's
    // diagnostic into its own error, so the macOS process surfaces typed
    // from here.
    if let Some(tool) = guard.refused() {
        return Err(CliError::ShipMacOsProcess { tool });
    }
    result
}

/// The Swift sources of the app directory, sorted.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the directory cannot be
/// walked.
fn swift_sources(app_dir: &Path) -> CliResult<Vec<PathBuf>> {
    let tokens = hbr_fs::walk_sorted(app_dir).map_err(|error| CliError::Orchestration {
        detail: format!(
            "the app directory {} cannot be walked: {error}",
            app_dir.display()
        ),
    })?;
    Ok(tokens
        .into_iter()
        .filter(|token| {
            Path::new(token.as_str())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("swift"))
        })
        .map(|token| app_dir.join(token.as_path()))
        .collect())
}

/// A stage crate's registered diagnostic, unchanged.
fn foreign(diagnostic: Diagnostic) -> CliError {
    CliError::Failure(diagnostic)
}

/// An I/O failure of a path the pipeline prepares.
fn unreadable(what: &str, path: &Path, error: &std::io::Error) -> CliError {
    CliError::Orchestration {
        detail: format!("{what} {} cannot be prepared: {error}", path.display()),
    }
}

/// The pipeline proper, over the censused tree and the one source.
fn ship(
    request: &LinuxShipRequest<'_>,
    census: ShipCensus,
    source: &Path,
    guard: &ShipToolGuard<'_>,
) -> CliResult<LinuxShipReport> {
    let stage = request.work_dir.join("stage");
    std::fs::create_dir_all(&stage)
        .map_err(|error| unreadable("the staging root", &stage, &error))?;

    // Cross-compile: ADR-0031's matrix gates the (swift, sdk) pair before
    // any tool runs; the one invocation rides the ledger.
    let sdk_version =
        hbr_sdk::sdk_version(request.sdk_root).ok_or_else(|| CliError::Orchestration {
            detail: format!(
                "the SDK root {} carries no readable SDKSettings.plist version",
                request.sdk_root.display()
            ),
        })?;
    let output = stage.join(request.name);
    let cross = CrossCompileRequest {
        source,
        sdk_root: request.sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: request.swift_resource_dir,
    };
    let cross_plan = hbr_sdk::compile::plan(&cross, request.swift_version, &sdk_version)
        .map_err(|error| foreign(error.diagnostic()))?;
    let compile = hbr_sdk::run_cross_compile(&cross_plan, guard, &stage, &output)
        .map_err(|error| foreign(error.diagnostic()))?;

    // Native resources: exactly what the census supported, compiled by the
    // real engines, staged at their bundle paths.
    let resources_out = request.work_dir.join("resources");
    let inputs: Vec<String> = census
        .supported
        .iter()
        .map(|resource| resource.path.clone())
        .collect();
    let compiled = compile_resources(native_rules(), request.root, &inputs, &resources_out)
        .map_err(|error| foreign(error.diagnostic()))?;
    let resources = stage_resources(
        request.root,
        &resources_out,
        &compiled.files,
        &census,
        &stage,
    )?;

    // The flat iOS bundle, assembled over the staging root.
    let entries = app_entries(request, &sdk_version)?;
    let bundle_plan = BundlePlan::from_entries(
        request.name,
        Product::Application,
        "ios",
        request.min_os,
        request.name,
        resources,
        entries,
    )
    .map_err(|error| foreign(error.diagnostic()))?;
    let assembled = hbr_bundle::assemble(&bundle_plan, &stage, &hbr_fs::FileCopy::new())
        .map_err(|error| foreign(error.diagnostic()))?;

    // The pre-signature digest (A1) is the binary BEFORE the seal: the
    // seal resizes `__LINKEDIT` and an lld-produced image's unaligned
    // `vmsize` does not round-trip through `strip_signature`, so digests
    // taken after the seal would not be the image the seal covers.
    let pre_signature_digest =
        hbr_dist::identity::pre_signature_digest_of_file(&assembled.app_dir.join(request.name))
            .map_err(|error| foreign(error.diagnostic()))?;

    // Signed: the flat re-seal, in process (no codesign).
    let seal = reseal_flat(&assembled.app_dir).map_err(|error| foreign(error.diagnostic()))?;

    // Archived: the deterministic IPA, then digested.
    let ipa_path = request.work_dir.join(format!("{}.ipa", request.name));
    let ipa_layout =
        write_ipa(&ipa_path, &assembled.app_dir).map_err(|error| foreign(error.diagnostic()))?;
    let ipa_digest = hbr_fs::Digest::of_file(&ipa_path)
        .map_err(|error| foreign(error.diagnostic()))?
        .to_hex();

    // Validated: the preflight over the stored IPA; an error-severity
    // finding means the store refuses the artifact, so the run fails.
    let preflight = preflight(&PreflightInput {
        path: ipa_path.clone(),
        as_of: request.as_of.to_owned(),
    })
    .map_err(|error| foreign(error.diagnostic()))?;
    let errors: Vec<&PreflightFinding> = preflight
        .findings
        .iter()
        .filter(|finding| finding.severity == PreflightSeverity::Error)
        .collect();
    if !errors.is_empty() {
        return Err(CliError::ShipPreflightFailed {
            ipa: ipa_path.display().to_string(),
            count: errors.len(),
            evidence: errors
                .iter()
                .map(|finding| format!("{}: {}", finding.rule_id, finding.evidence))
                .collect::<Vec<_>>()
                .join("; "),
        });
    }

    // Uploaded, only when a backend rode the request.
    let upload = match &request.upload {
        Some(backend) => Some(upload_ipa(backend.as_ref(), &ipa_path)?),
        None => None,
    };

    let tools = guard.tools();
    Ok(LinuxShipReport {
        census,
        sdk_version,
        compile,
        app_dir: assembled.app_dir,
        ipa_path,
        ipa_layout,
        ipa_digest,
        seal,
        pre_signature_digest,
        preflight,
        upload,
        macos_processes: tools
            .iter()
            .filter(|tool| MACOS_ONLY_TOOLS.contains(&tool.as_str()))
            .count(),
        tools,
    })
}

/// Stages every compiled resource into the bundle at its bundle-root
/// path — the Xcode convention for group-organized resources (the
/// privacy manifest and the locale folders must sit at the bundle root
/// for the store and for `Bundle` lookups). A single-output rule ships
/// its compiled file under the source's own name; a `binary: false`
/// output is a validation report, so that resource ships raw. A
/// catalog rule ships its per-locale files under `<locale>.lproj/`. Two
/// resources that collide on a bundle path refuse.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) for a missing compile output,
/// a bundle-path collision or an I/O failure.
fn stage_resources(
    root: &Path,
    out_dir: &Path,
    files: &[String],
    census: &ShipCensus,
    stage: &Path,
) -> CliResult<Vec<String>> {
    let rules = native_rules();
    let mut staged: BTreeMap<String, String> = BTreeMap::new();
    for resource in &census.supported {
        let rule = rules
            .rule_for(&resource.path)
            .ok_or_else(|| CliError::Orchestration {
                detail: format!(
                    "no native rule matches the censused resource {}",
                    resource.path
                ),
            })?;
        let Engine::Native(engine) = &rule.engine else {
            return Err(CliError::Orchestration {
                detail: format!(
                    "the censused resource {} resolves to no native engine",
                    resource.path
                ),
            });
        };
        let name = resource
            .path
            .rsplit('/')
            .next()
            .unwrap_or(resource.path.as_str());
        let copies: Vec<(PathBuf, String)> = if matches!(engine, NativeEngine::Catalog) {
            // The catalog's per-locale layout lands under the input's
            // directory inside `out_dir`; only `.lproj` subdirectories
            // are its outputs (a sibling's `<name>.compiled` is not).
            let parent = match resource.path.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/"),
                None => String::new(),
            };
            files
                .iter()
                .filter(|file| file.starts_with(&parent))
                .filter_map(|file| {
                    let rest = &file[parent.len()..];
                    let (locale_dir, _) = rest.split_once('/')?;
                    Path::new(locale_dir)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lproj"))
                        .then(|| (out_dir.join(file), rest.to_owned()))
                })
                .collect()
        } else {
            let plan = rule
                .outputs
                .first()
                .ok_or_else(|| CliError::Orchestration {
                    detail: format!("the rule for {} declares no output", resource.path),
                })?;
            let compiled = format!("{}.{}", resource.path, plan.output);
            if !files.contains(&compiled) {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the compile of {} declared no {compiled:?} output",
                        resource.path
                    ),
                });
            }
            // A `binary: false` output is a validation report: the
            // resource itself ships raw.
            let from = if plan.binary {
                out_dir.join(&compiled)
            } else {
                root.join(&resource.path)
            };
            vec![(from, name.to_owned())]
        };
        for (from, bundle_path) in copies {
            if let Some(previous) = staged.insert(bundle_path.clone(), resource.path.clone()) {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the resources {previous} and {} collide at the bundle path {bundle_path}",
                        resource.path
                    ),
                });
            }
            let to = stage.join(&bundle_path);
            let parent = to.parent().unwrap_or(stage);
            std::fs::create_dir_all(parent)
                .map_err(|error| unreadable("the staging root", parent, &error))?;
            std::fs::copy(&from, &to)
                .map_err(|error| unreadable("the staged resource", &to, &error))?;
        }
    }
    Ok(staged.into_keys().collect())
}

/// The app's `Info.plist` entries: the app's own file first (when it
/// carries one), then the generated keys over it — the same precedence
/// as `hbr-bundle`'s merged synthesis (`INFOPLIST_FILE` < generated).
/// The per-destination keys ride the real platform policy; the `DT*`
/// keys carry only SDK-derived values (never the host).
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the file is unreadable;
/// [`CliError::Failure`] with `hbr-bundle`'s plist diagnostic.
fn app_entries(
    request: &LinuxShipRequest<'_>,
    sdk_version: &str,
) -> CliResult<BTreeMap<String, PlistEntry>> {
    let mut entries = BTreeMap::new();
    let info = request.root.join(request.app).join("Info.plist");
    if info.is_file() {
        let bytes = std::fs::read(&info)
            .map_err(|error| unreadable("the app Info.plist", &info, &error))?;
        entries = parse_info_plist_xml(&bytes).map_err(|error| foreign(error.diagnostic()))?;
    }
    for (key, value) in [
        ("CFBundleExecutable", request.name),
        ("CFBundleIdentifier", request.bundle_identifier),
        ("CFBundleName", request.name),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", request.version),
        ("CFBundleVersion", request.build),
    ] {
        entries.insert(key.to_owned(), PlistEntry::String(value.to_owned()));
    }
    let policy = PlatformBundlePolicy::new(
        Destination {
            platform: Platform::Ios,
            environment: Environment::Device,
            generic: true,
        },
        request.min_os,
        None,
    )
    .map_err(|error| foreign(error.diagnostic()))?;
    entries.extend(policy.plist_entries());
    entries.insert(
        "DTMinimumOSVersion".to_owned(),
        PlistEntry::String(request.min_os.to_owned()),
    );
    let identity = BundleIdentity {
        platform_name: "iphoneos".to_owned(),
        platform_build: String::new(),
        sdk_name: format!("iphoneos{sdk_version}"),
        sdk_build: String::new(),
        xcode_build: String::new(),
        compiler: String::new(),
    };
    entries.extend(identity.dt_entries());
    Ok(entries)
}

/// Drives the upload through the `UploadBackend` trait: start → resume
/// (the pending chunks) → commit → the status poll.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the IPA is unreadable;
/// [`CliError::Failure`] with `hbr-dist`'s own upload diagnostic.
fn upload_ipa(backend: &dyn UploadBackend, ipa_path: &Path) -> CliResult<UploadOutcome> {
    let bytes = std::fs::read(ipa_path).map_err(|error| unreadable("the ipa", ipa_path, &error))?;
    let file_name = ipa_path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| CliError::Orchestration {
            detail: format!("the ipa path {} carries no file name", ipa_path.display()),
        })?
        .to_owned();
    let spec = UploadSpec {
        file_name,
        platform: "IOS".to_owned(),
        bytes: bytes.clone(),
        asset_path: ipa_path.to_path_buf(),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut session = backend
        .start(now, &spec)
        .map_err(|error| foreign(error.diagnostic()))?;
    backend
        .resume(&mut session, &bytes)
        .map_err(|error| foreign(error.diagnostic()))?;
    let record = backend
        .commit(now, &session, &bytes)
        .map_err(|error| foreign(error.diagnostic()))?;
    let state = record.state;
    let states = backend
        .status(now, &session.upload_id)
        .map_err(|error| foreign(error.diagnostic()))?;
    let state = states
        .iter()
        .find(|file| file.id == record.id)
        .map_or(state, |file| file.state);
    Ok(UploadOutcome {
        backend: backend.kind().as_str().to_owned(),
        upload_id: session.upload_id,
        state,
        bytes: bytes.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_fixtures::FakeDriver;

    #[test]
    fn the_ledger_refuses_a_macos_only_tool_before_the_inner_driver_spawns_it() {
        let inner = FakeDriver::new(Vec::new());
        let guard = ShipToolGuard::new(&inner);
        let request = ToolRequest::new(
            &["/usr/bin/codesign", "--force", "--sign", "HelloShip.app"],
            ".",
            "macos-attempt",
        );
        let error = guard
            .run(&request)
            .expect_err("the ledger refuses a macOS-only tool");
        assert_eq!(error.code().to_string(), "HBR-0913");
        assert!(error.message().contains("codesign"), "{}", error.message());
        assert!(
            inner.invocations().is_empty(),
            "the inner driver never saw the macOS tool"
        );
        assert_eq!(guard.tools(), vec!["codesign"], "the attempt is ledgered");
        assert_eq!(guard.refused().as_deref(), Some("codesign"));
    }

    #[test]
    fn the_ledger_forwards_and_records_the_linux_toolchain() {
        let inner = FakeDriver::new(Vec::new());
        let guard = ShipToolGuard::new(&inner);
        let request = ToolRequest::new(&["swiftc", "-version"], ".", "swift");
        let _ = guard.run(&request);
        assert_eq!(guard.tools(), vec!["swiftc"]);
        assert_eq!(guard.refused(), None);
        assert_eq!(inner.invocations().len(), 1, "the inner driver ran it");
        assert_eq!(tool_name(&[]), "");
        assert_eq!(
            tool_name(&["/opt/swift/usr/bin/swiftc".to_owned()]),
            "swiftc"
        );
    }

    #[test]
    fn the_registry_names_every_closed_tool_the_limits_row_cites() {
        for tool in [ACTOOL_TOOL, IBTOOL_TOOL, MAPC_TOOL, METAL_TOOL, MOMC_TOOL] {
            assert!(MACOS_ONLY_TOOLS.contains(&tool), "{tool}");
        }
    }

    #[test]
    fn the_registry_matches_the_last_component_only() {
        for limit in SHIP_LIMITS {
            assert!(!limit.suffixes.is_empty(), "{limit:?}");
            for suffix in limit.suffixes {
                assert_eq!(limit_for(&format!("App/{suffix}")), Some(limit));
                assert_eq!(
                    limit_for(&format!("App/deep/{suffix}")),
                    Some(limit),
                    "the suffix matches at any depth"
                );
            }
        }
        // A suffix never matches a path component that is not the last
        // one: the file inside a matched bundle directory is not a
        // second match (the census counts the directory once).
        assert_eq!(limit_for("App/Assets.xcassets/Contents.json"), None);
        assert_eq!(limit_for("App/main.swift"), None);
        assert_eq!(limit_for("App/en.lproj/Localizable.strings"), None);
        assert_eq!(limit_for("App/PrivacyInfo.xcprivacy"), None);
    }

    #[test]
    fn the_fence_holds_in_the_registry_data() {
        let storyboard = SHIP_LIMITS
            .iter()
            .find(|limit| limit.kind == "storyboard or xib")
            .expect("the storyboard row");
        let metal = SHIP_LIMITS
            .iter()
            .find(|limit| limit.kind == "Metal shader")
            .expect("the Metal row");
        assert_eq!(storyboard.posture, LinuxPosture::Remote);
        assert_eq!(metal.posture, LinuxPosture::Remote);
        assert!(!storyboard.posture.options().contains("native"));
        assert!(!metal.posture.options().contains("native"));
    }

    #[test]
    fn skipped_and_nested_paths_classify() {
        assert!(skipped("build/HelloShip.app/main"));
        assert!(skipped(".hobereau/state.json"));
        assert!(!skipped("HelloShip/main.swift"));
        assert!(nested("A.xcassets/Contents.json", "A.xcassets"));
        assert!(!nested("A.xcassets-other", "A.xcassets"));
    }
}
