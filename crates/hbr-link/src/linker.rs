//! The [`Linker`] trait and its shared types (docs/ARCHITECTURE.md §5.5),
//! plus the probe/link machinery both linkers share.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hbr_diag::Diagnostic;
use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use hbr_fixtures::FixtureSet;

use crate::dep_info::DependencyInfo;
use crate::error::LinkError;
use crate::request::{LinkInput, LinkRequest, build_ld64_argv};
use crate::time_json::{TimeReport, TraceSpan};
use hbr_fs::PathToken;

/// Which linker a session talks to (§5.5: `"ld64" | "peregrine"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkerId {
    /// Apple's classic linker, driven by its real path.
    Ld64,
    /// The peregrine `pgr` subprocess (§2 firewall: CLI only).
    Peregrine,
}

impl std::fmt::Display for LinkerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl LinkerId {
    /// The canonical name used in journal `backend` fields (§9).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            LinkerId::Ld64 => "ld64",
            LinkerId::Peregrine => "peregrine",
        }
    }
}

/// The §5.5 probe result: the linker's identity plus its reported version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkerCaps {
    /// Which linker was probed.
    pub linker: LinkerId,
    /// The version the linker reported: the parsed release token for
    /// peregrine (`pgr (Peregrine) 0.22.0` → `0.22.0` — the value the
    /// `peregrine.lock` pin and the contract-minimum gate consume,
    /// HM-27), the raw `-V` stdout for ld64.
    pub version: String,
}

/// One link result (§5.5): the output path, its BLAKE3 digest and the
/// `verify`-mode byte-identity verdict. The HM-27 machine-readable
/// artifacts (phases, trace spans, the decoded dependency-info record)
/// ride the peregrine backend's results and default to empty for every
/// other backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkOutput {
    /// The linked output path.
    pub path: PathBuf,
    /// The BLAKE3 hex digest of the output bytes.
    pub digest: String,
    /// `verify` mode: `Some(true)` when a double link produced identical
    /// digests; `None` for plain links (§5.5).
    pub byte_identity: Option<bool>,
    /// Observed duration of the link, milliseconds.
    pub dur_ms: u64,
    /// HM-27 A4: the parsed `--time-json` report (phase rows + recorded
    /// notes; the session journals the rows as `link_phase` events and
    /// the notes as `link_phase_note` events; `None` elsewhere).
    pub time_report: Option<TimeReport>,
    /// HM-27: the `--trace` complete events parsed into spans (the
    /// session journals them as `link_trace_span` events; empty
    /// elsewhere).
    pub trace_spans: Vec<TraceSpan>,
    /// HM-27 A5: the decoded `-dependency_info` record (the session
    /// journals it as a `link_dependency_info` event; `None` when the
    /// request carries no dependency-info path).
    pub dependency_info: Option<DependencyInfo>,
}

/// The §5.5 linker seam. Every implementation drives its tool through the
/// [`ToolDriver`] seam (§5.4) — no direct process spawns outside
/// hbr-toolchain's `RealDriver` and hbr-fs' reflink helper.
pub trait Linker: Send + Sync {
    /// The linker identity.
    fn id(&self) -> LinkerId;
    /// Probes the linker: version read + fixture link + `object`-crate
    /// parse of the result (§5.5).
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code (`HBR-0703`/`HBR-0706`).
    fn probe(&self, fx: &FixtureSet) -> Result<LinkerCaps, Diagnostic>;
    /// Links one request.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code.
    fn link(&self, req: &LinkRequest) -> Result<LinkOutput, Diagnostic>;
}

/// The §6-scrubbed env every linker invocation sees (`TMPDIR` redirected
/// under the build scratch, §7).
pub(crate) fn scrubbed_env(scratch: &Path) -> BTreeMap<String, String> {
    EnvPolicy::from_env(&BTreeMap::new(), scratch).scrub()
}

/// Runs one tool invocation through the §5.4 seam. Driver rejections
/// surface unchanged; the caller maps non-zero exits onto its own codes.
pub(crate) fn run_tool(
    argv: &[String],
    root: &Path,
    driver: &dyn ToolDriver,
) -> Result<hbr_toolchain::ToolResponse, Diagnostic> {
    let request = ToolRequest {
        argv: argv.to_vec(),
        env: scrubbed_env(&root.join("build/tmp")),
        cwd: root.to_path_buf(),
        tag: "link".to_owned(),
        ..ToolRequest::default()
    };
    driver.run(&request)
}

/// Parses `bytes` with the `object` crate (§5.5: probe = "…+ `object`-crate
/// parse of the result"), rejecting non-Mach-O and non-arm64 outputs.
pub(crate) fn parse_macho(bytes: &[u8]) -> Result<(), LinkError> {
    // Phase 1 builds 64-bit arm64 Mach-Os only (§1); the `object` crate
    // (read-only, §3) parses the fixture-link output through the
    // `Object` trait's architecture accessor.
    use object::read::Object;
    let macho =
        object::read::macho::MachOFile64::<object::LittleEndian>::parse(bytes).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("not a parseable Mach-O: {e}"),
            }
        })?;
    if macho.architecture() != object::Architecture::Aarch64 {
        return Err(LinkError::OutputInvalid {
            detail: format!(
                "wrong architecture: {:?} (phase 1 is arm64)",
                macho.architecture()
            ),
        });
    }
    Ok(())
}

/// The shared probe: version read → fixture link → object-crate parse
/// (§5.5). The fixture rides `build/probe/<linker-id>/` under the worktree
/// root so the argv stays root-internal and tokenizable.
pub(crate) fn probe_linker(
    linker_id: LinkerId,
    tool: &Path,
    version_argv: &[String],
    root: &Path,
    driver: &dyn ToolDriver,
    fx: &FixtureSet,
) -> Result<LinkerCaps, Diagnostic> {
    // 1. The version read.
    let response = run_tool(version_argv, root, driver)?;
    if response.exit != 0 {
        return Err(LinkError::ProbeFailed {
            detail: format!(
                "{} version probe exited {}: {}",
                tool.display(),
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        }
        .diagnostic());
    }
    let version = String::from_utf8_lossy(&response.stdout).trim().to_owned();

    // 2-3. The fixture link and the object-crate parse.
    probe_fixture_link(linker_id, tool, root, driver, fx)?;

    Ok(LinkerCaps {
        linker: linker_id,
        version,
    })
}

/// The probe's fixture half: a fixture link through the same typed
/// request surface a real link uses, then the `object`-crate parse of
/// the result (§5.5). Returns the fixture output path (repo-relative)
/// so the caller can drive further faces (the HM-27
/// `pgr-verify --strict` gate) against it.
pub(crate) fn probe_fixture_link(
    linker_id: LinkerId,
    tool: &Path,
    root: &Path,
    driver: &dyn ToolDriver,
    fx: &FixtureSet,
) -> Result<String, Diagnostic> {
    let probe_rel = format!("build/probe/{linker_id}");
    let fixture_rel = format!("{probe_rel}/fixture.o");
    std::fs::create_dir_all(root.join(&probe_rel)).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", root.join(&probe_rel).display()),
        }
        .diagnostic()
    })?;
    std::fs::write(root.join(&fixture_rel), &fx.object).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", root.join(&fixture_rel).display()),
        }
        .diagnostic()
    })?;
    // The probe's libSystem stub (the recorded REAL v4 tbd shape the
    // real linkers parse) rides the probe dir, and the request carries
    // the repo-relative search path over it — the `-l System` reference
    // resolves on a bare host (the drift repair: the probe's fixture
    // link previously relied on host SDK defaults that do not exist on
    // Linux, so the real-pgr lane could never probe through).
    let stub_rel = format!("{probe_rel}/libSystem.tbd");
    std::fs::write(root.join(&stub_rel), hbr_fixtures::probe_libsystem_tbd()).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", root.join(&stub_rel).display()),
        }
        .diagnostic()
    })?;
    let request = LinkRequest {
        output_kind: crate::request::OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new(&fixture_rel).map_err(|e| e.diagnostic())?,
            digest: blake3::hash(&fx.object).to_hex().to_string(),
        }],
        libraries: vec![crate::request::LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: vec![crate::request::SearchPath {
            kind: crate::request::SearchPathKind::Library,
            token: PathToken::new(&probe_rel).map_err(|e| e.diagnostic())?,
        }],
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from(format!("{probe_rel}/linked.out")),
        flags: crate::request::LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    };
    link_request(tool, &request, root, driver)?;

    // The object-crate parse of the result.
    let bytes = std::fs::read(root.join(&request.output)).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", root.join(&request.output).display()),
        }
        .diagnostic()
    })?;
    parse_macho(&bytes).map_err(|e| e.diagnostic())?;
    Ok(request.output.display().to_string())
}

/// The shared link: validate → ld64-shaped argv (root-independent, HM-26
/// A3) → tool → digest (§5.5 `LinkOutput`).
pub(crate) fn link_request(
    tool: &Path,
    req: &LinkRequest,
    root: &Path,
    driver: &dyn ToolDriver,
) -> Result<LinkOutput, Diagnostic> {
    let argv = build_ld64_argv(tool, req).map_err(|e| e.diagnostic())?;
    let (output, _response) = run_with_argv(tool, &argv, req, root, driver)?;
    Ok(output)
}

/// The shared run half: a validated request against a synthesized argv
/// through the tool driver, the output bytes digested (§5.5
/// `LinkOutput`; the HM-27 artifact fields default to empty — the
/// peregrine backend fills them after the run). The tool response rides
/// beside the output: the peregrine backend reads the machine-readable
/// STDOUT faces off it (the recorded `--time-json` line).
pub(crate) fn run_with_argv(
    tool: &Path,
    argv: &[String],
    req: &LinkRequest,
    root: &Path,
    driver: &dyn ToolDriver,
) -> Result<(LinkOutput, hbr_toolchain::ToolResponse), Diagnostic> {
    req.validate().map_err(|e| e.diagnostic())?;
    let started = Instant::now();
    let response = run_tool(argv, root, driver)?;
    if response.exit != 0 {
        return Err(LinkError::ToolFailed {
            detail: format!(
                "{} exited {}: {}",
                tool.display(),
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        }
        .diagnostic());
    }
    let bytes = std::fs::read(root.join(&req.output)).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", root.join(&req.output).display()),
        }
        .diagnostic()
    })?;
    let dur_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok((
        LinkOutput {
            path: req.output.clone(),
            digest: blake3::hash(&bytes).to_hex().to_string(),
            byte_identity: None,
            dur_ms,
            time_report: None,
            trace_spans: Vec::new(),
            dependency_info: None,
        },
        response,
    ))
}
