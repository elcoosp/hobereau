//! The [`PeregrineLinker`] (docs/ARCHITECTURE.md §5.5, A.9): peregrine's
//! `pgr` CLI subprocess, located via `[link].peregrine` config → `HBR_PGR`
//! → `PATH`, driven with the ld64-shaped argv plus the peregrine tail
//! (`-cache`, `-verify`, `--time-json`, `--trace`, HM-27), probed through
//! version → fixture link → object-crate parse with the optional
//! `pgr-verify --strict` face and the `peregrine.lock` pin, and consumed
//! through its machine-readable outputs (§2 firewall: CLI only, no daemon
//! protocol, no `pgr-*` crate deps).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_exec::ToolDriver;
use hbr_fixtures::FixtureSet;

use crate::dep_info::decode_dependency_info;
use crate::error::LinkError;
use crate::gaps::{GAP_MIN_VERSION, gap_hit};
use crate::linker::{LinkOutput, Linker, LinkerCaps, LinkerId, probe_fixture_link, run_with_argv};
use crate::pin::PeregrinePin;
use crate::request::LinkRequest;
use crate::time_json::{parse_time_json, parse_trace_json};

/// The peregrine release the integration consumes (A.1: "peregrine is
/// already v0.22"; A.9 contract v2). A probed pgr below this minimum is
/// an upstream-gap refusal (`HBR-0714`), never a silent attempt.
pub const MIN_CONTRACT_VERSION: &str = "0.22.0";

/// The pgr-specific link options (HM-27 scope): the content-addressed
/// cache lane under `<cache>/pgr-cache`, the strict verifier gate, the
/// machine-readable outputs (`--time-json`, `--trace`), the optional
/// `pgr-verify --strict` probe face and the `peregrine.lock` pin. Every
/// path is repo-relative — the argv stays root-independent (HM-26 A3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PgrLinkOptions {
    /// `-cache <dir>`: the peregrine cache lane (content-addressed
    /// parsed-object images); `None` leaves the lane off.
    pub cache_dir: Option<PathBuf>,
    /// `-verify`: run the strict verifier on the produced bytes before
    /// writing them (the output is never created when the gate fails).
    pub verify_gate: bool,
    /// `--time-json <path>`: the per-pass wall report, parsed into
    /// [`crate::time_json::LinkPhase`] rows and journalled as `link_phase`
    /// events (A4).
    pub time_json: Option<PathBuf>,
    /// `--trace <path>`: the Chrome-trace timeline, parsed into
    /// [`crate::time_json::TraceSpan`]s and journalled as
    /// `link_trace_span` events.
    pub trace: Option<PathBuf>,
    /// Probe the `pgr-verify --strict` face after the fixture link: a
    /// missing verifier or a failing strict run fails the probe closed.
    pub strict_probe: bool,
    /// The `peregrine.lock` pin: a probed version that drifts from the
    /// pin is typed (`HBR-0712`) — forced-peregrine fails closed, `auto`
    /// falls back with the drift as its reason.
    pub pin: Option<PeregrinePin>,
}

/// The peregrine `pgr` subprocess driver.
pub struct PeregrineLinker {
    pgr_path: PathBuf,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
    options: PgrLinkOptions,
}

impl PeregrineLinker {
    /// Builds the linker over an explicit `pgr` path with default
    /// (empty) options.
    #[must_use]
    pub fn new(pgr_path: PathBuf, root: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        PeregrineLinker {
            pgr_path,
            root,
            driver,
            options: PgrLinkOptions::default(),
        }
    }

    /// Builds the linker over an explicit `pgr` path with the HM-27
    /// options.
    #[must_use]
    pub fn with_options(
        pgr_path: PathBuf,
        root: PathBuf,
        driver: Arc<dyn ToolDriver>,
        options: PgrLinkOptions,
    ) -> Self {
        PeregrineLinker {
            pgr_path,
            root,
            driver,
            options,
        }
    }

    /// Locates `pgr` per §5.5: the explicit `[link].peregrine` config path
    /// first, then the `HBR_PGR` env var, then a scan of the constructed
    /// `PATH`. A located binary is verified to exist; nothing is spawned.
    ///
    /// # Errors
    ///
    /// [`LinkError::LinkerMissing`] (`HBR-0704`) when no candidate exists.
    pub fn locate(
        explicit: Option<&Path>,
        env: &BTreeMap<String, String>,
        driver: Arc<dyn ToolDriver>,
        root: PathBuf,
    ) -> Result<Self, LinkError> {
        if let Some(path) = explicit {
            if path.exists() {
                return Ok(PeregrineLinker::new(path.to_path_buf(), root, driver));
            }
            return Err(LinkError::LinkerMissing {
                detail: format!("configured pgr is missing: {}", path.display()),
            });
        }
        if let Some(from_env) = env.get("HBR_PGR") {
            let path = PathBuf::from(from_env);
            if path.exists() {
                return Ok(PeregrineLinker::new(path, root, driver));
            }
            return Err(LinkError::LinkerMissing {
                detail: format!("HBR_PGR points at a missing binary: {from_env}"),
            });
        }
        if let Some(path) = env.get("PATH").and_then(|path| scan_path(path)) {
            return Ok(PeregrineLinker::new(path, root, driver));
        }
        Err(LinkError::LinkerMissing {
            detail: "no [link].peregrine config, no HBR_PGR and no pgr on PATH".to_owned(),
        })
    }

    /// The `pgr` path this linker drives.
    #[must_use]
    pub fn pgr_path(&self) -> &PathBuf {
        &self.pgr_path
    }

    /// The options this linker drives `pgr` with.
    #[must_use]
    pub fn options(&self) -> &PgrLinkOptions {
        &self.options
    }

    /// Reads the version off `pgr --version` and checks it against the
    /// `peregrine.lock` pin and the contract minimum. Returns the probed
    /// version string (`pgr 1.2.3 (peregrine)` → `1.2.3`).
    fn version_gate(&self) -> Result<String, Diagnostic> {
        let argv = [self.pgr_path.display().to_string(), "--version".to_owned()];
        let response = crate::linker::run_tool(&argv, &self.root, &*self.driver)?;
        if response.exit != 0 {
            return Err(LinkError::ProbeFailed {
                detail: format!(
                    "{} version probe exited {}: {}",
                    self.pgr_path.display(),
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            }
            .diagnostic());
        }
        let version = parse_pgr_version(&String::from_utf8_lossy(&response.stdout))?;
        if let Some(pin) = &self.options.pin
            && !pin.matches(&version)
        {
            return Err(LinkError::PeregrinePinDrift {
                detail: format!("pin {}, probed {}", pin.version, version),
            }
            .diagnostic());
        }
        if version_tuple(&version) < version_tuple(MIN_CONTRACT_VERSION) {
            return Err(gap_hit(
                GAP_MIN_VERSION,
                format!(
                    "probed pgr {version} is below the contract minimum {MIN_CONTRACT_VERSION}"
                ),
            )
            .diagnostic());
        }
        Ok(version)
    }

    /// The optional `pgr-verify --strict` face: the verifier sibling
    /// driven against the fixture-link output; a missing verifier or a
    /// failing strict run fails the probe closed (`HBR-0703`).
    fn strict_gate(&self, fixture_output: &str) -> Result<(), Diagnostic> {
        let verifier = self.pgr_path.with_file_name("pgr-verify");
        if !verifier.exists() {
            return Err(LinkError::ProbeFailed {
                detail: format!(
                    "the strict probe gate is set but pgr-verify is missing beside pgr: {}",
                    verifier.display()
                ),
            }
            .diagnostic());
        }
        let argv = [
            verifier.display().to_string(),
            "--strict".to_owned(),
            fixture_output.to_owned(),
        ];
        let response = crate::linker::run_tool(&argv, &self.root, &*self.driver)?;
        if response.exit != 0 {
            return Err(LinkError::ProbeFailed {
                detail: format!(
                    "pgr-verify --strict exited {}: {}",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            }
            .diagnostic());
        }
        Ok(())
    }

    /// Parses the machine-readable outputs a successful link left
    /// behind: the `--time-json` report, the `--trace` timeline and the
    /// `-dependency_info` record (A4/A5). Any unreadable output fails
    /// the link closed — machine-readable output that cannot be decoded
    /// is never silently skipped.
    fn collect_artifacts(
        &self,
        req: &LinkRequest,
        output: &mut LinkOutput,
    ) -> Result<(), Diagnostic> {
        if let Some(time_json) = &self.options.time_json {
            let bytes = std::fs::read(self.root.join(time_json)).map_err(|error| {
                LinkError::TimeJsonInvalid {
                    detail: format!("{}: {error}", time_json.display()),
                }
                .diagnostic()
            })?;
            output.time_report = Some(parse_time_json(&bytes).map_err(|e| e.diagnostic())?);
        }
        if let Some(trace) = &self.options.trace {
            let bytes = std::fs::read(self.root.join(trace)).map_err(|error| {
                LinkError::TraceInvalid {
                    detail: format!("{}: {error}", trace.display()),
                }
                .diagnostic()
            })?;
            output.trace_spans = parse_trace_json(&bytes).map_err(|e| e.diagnostic())?;
        }
        if let Some(dependency_info) = &req.dependency_info {
            let bytes = std::fs::read(self.root.join(dependency_info)).map_err(|error| {
                LinkError::DependencyInfoInvalid {
                    detail: format!("{}: {error}", dependency_info.display()),
                }
                .diagnostic()
            })?;
            output.dependency_info =
                Some(decode_dependency_info(&bytes).map_err(|e| e.diagnostic())?);
        }
        Ok(())
    }
}

/// Parses `pgr <version> …` off the `--version` stdout.
fn parse_pgr_version(stdout: &str) -> Result<String, Diagnostic> {
    let rest = stdout
        .trim()
        .strip_prefix("pgr ")
        .ok_or_else(|| LinkError::ProbeFailed {
            detail: format!("unparseable pgr --version output: {stdout:?}"),
        })
        .map_err(|error| error.diagnostic())?;
    let token = rest.split_whitespace().next().unwrap_or_default();
    if token.is_empty() {
        return Err(LinkError::ProbeFailed {
            detail: format!("pgr --version output carries no version: {stdout:?}"),
        }
        .diagnostic());
    }
    Ok(token.to_owned())
}

/// The numeric version tuple for the contract-minimum comparison: every
/// dot-separated part reads its leading digits (absent → `0`).
fn version_tuple(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

/// Scans a `PATH` string for the first directory containing an executable
/// `pgr` entry.
fn scan_path(path_var: &str) -> Option<PathBuf> {
    for dir in path_var.split(':') {
        if dir.is_empty() {
            continue;
        }
        let candidate = Path::new(dir).join("pgr");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

impl Linker for PeregrineLinker {
    fn id(&self) -> LinkerId {
        LinkerId::Peregrine
    }

    fn probe(&self, fx: &FixtureSet) -> Result<LinkerCaps, Diagnostic> {
        // 1-2. The version read, gated by the pin and the contract
        // minimum (pin drift `HBR-0712`, upstream gap `HBR-0714`).
        let version = self.version_gate()?;
        // 3. The fixture link + `object`-crate parse (the shared probe).
        let fixture_output = probe_fixture_link(
            LinkerId::Peregrine,
            &self.pgr_path,
            &self.root,
            &*self.driver,
            fx,
        )?;
        // 4. The optional `pgr-verify --strict` face (HM-27 scope).
        if self.options.strict_probe {
            self.strict_gate(&fixture_output)?;
        }
        Ok(LinkerCaps {
            linker: LinkerId::Peregrine,
            version,
        })
    }

    fn link(&self, req: &LinkRequest) -> Result<LinkOutput, Diagnostic> {
        req.validate().map_err(|error| error.diagnostic())?;
        let argv = crate::request::build_pgr_argv(&self.pgr_path, req, &self.options)
            .map_err(|error| error.diagnostic())?;
        let mut output = run_with_argv(&self.pgr_path, &argv, req, &self.root, &*self.driver)?;
        self.collect_artifacts(req, &mut output)?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_reads_the_token() {
        let version = parse_pgr_version("pgr 1.2.3 (peregrine)\n").expect("parses");
        assert_eq!(version, "1.2.3");
        let error = parse_pgr_version("ld64-64.2").expect_err("refused");
        assert_eq!(error.code().to_string(), "HBR-0703");
    }

    #[test]
    fn version_tuples_compare_numerically() {
        assert!(version_tuple("0.21.0") < version_tuple(MIN_CONTRACT_VERSION));
        assert!(version_tuple("0.22.0") >= version_tuple(MIN_CONTRACT_VERSION));
        assert!(version_tuple("1.0") >= version_tuple(MIN_CONTRACT_VERSION));
        assert!(version_tuple("x") < version_tuple(MIN_CONTRACT_VERSION));
    }
}
