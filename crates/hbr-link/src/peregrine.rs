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

/// The resident-daemon mode (HM-59 scope: `-resident`,
/// `-incremental`, `-incremental-verify`): when `resident` is set the link
/// consults the `pgrd` resident daemon via [`crate::PgrdClient`] before the
/// one-shot ladder; `incremental` requests a warm tile relink; `incremental_verify`
/// double-checks the warm image against a cold link (the verify mode A2
/// names). The session journals a `Fallback` reason and falls back to the
/// one-shot `PeregrineLinker` then `Ld64Linker` when the daemon refuses
/// (A1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PgrdMode {
    /// `-resident`: consult the `pgrd` resident daemon.
    pub resident: bool,
    /// `-incremental`: request a warm tile relink (`tiles` on the wire).
    pub incremental: bool,
    /// `-incremental-verify`: verify the warm image against a cold link.
    pub incremental_verify: bool,
}

/// The pgr-specific link options (HM-27 scope): the content-addressed
/// cache lane under `<cache>/pgr-cache`, the strict verifier gate, the
/// machine-readable outputs (`--time-json`, `--trace`), the optional
/// `pgr-verify --strict` probe face, the `peregrine.lock` pin, and the
/// HM-59 resident-daemon mode. Every path is repo-relative — the argv
/// stays root-independent (HM-26 A3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PgrLinkOptions {
    /// `-cache <dir>`: the peregrine cache lane (content-addressed
    /// parsed-object images); `None` leaves the lane off.
    pub cache_dir: Option<PathBuf>,
    /// `-verify`: run the strict verifier on the produced bytes before
    /// writing them (the output is never created when the gate fails).
    pub verify_gate: bool,
    /// `--time-json`: the per-pass wall report. The REAL flag is bare
    /// and the report rides STDOUT as one compact JSON line (the
    /// recorded-truth stamp: peregrine
    /// `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, pgr-driver
    /// `opts.rs` `time_json: bool` + `lib.rs` `println!` of
    /// `render_json()`), parsed into [`crate::time_json::LinkPhase`]
    /// rows and journalled as `link_phase` events (A4).
    pub time_json: bool,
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
    /// The HM-59 resident-daemon mode (`-resident`, `-incremental`,
    /// `-incremental-verify`): consult the `pgrd` resident daemon before
    /// the one-shot ladder.
    pub resident: PgrdMode,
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
    /// version string (`pgr (Peregrine) 1.2.3` → `1.2.3`).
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

    /// Parses the machine-readable outputs a successful link produced:
    /// the `--time-json` report off the tool's STDOUT (the recorded
    /// shape: the bare flag prints the JSON line before the human
    /// summary), the `--trace` timeline and the `-dependency_info`
    /// record (A4/A5). Any unreadable output fails the link closed —
    /// machine-readable output that cannot be decoded is never silently
    /// skipped.
    fn collect_artifacts(
        &self,
        req: &LinkRequest,
        stdout: &[u8],
        output: &mut LinkOutput,
    ) -> Result<(), Diagnostic> {
        if self.options.time_json {
            let line = crate::time_json::time_json_line(stdout).ok_or_else(|| {
                LinkError::TimeJsonInvalid {
                    detail: "the pgr stdout carries no time-report line".to_owned(),
                }
                .diagnostic()
            })?;
            output.time_report = Some(parse_time_json(&line).map_err(|e| e.diagnostic())?);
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

/// HM-59 A4: the doctor pin-drift check. Loads the `peregrine.lock` pin
/// and, when the probed `pgr` version (the release token off the doctor
/// note's `pgr (Peregrine) <release>` version line) mismatches the pinned
/// tag, returns the `HBR-0712` drift diagnostic with the fix; `None` when
/// there is no pin, the note is unparseable, or the pin matches.
///
/// # Errors
///
/// Returns `None` (never an error): an unreadable pin or an unparseable
/// version line is not a doctor failure — the check simply does not fire.
#[must_use]
pub fn peregrine_pin_drift_check(root: &Path, probed_version_line: &str) -> Option<Diagnostic> {
    let pin = PeregrinePin::load(root).ok().flatten()?;
    let probed = parse_pgr_version(probed_version_line).ok()?;
    if pin.matches(&probed) {
        None
    } else {
        Some(
            LinkError::PeregrinePinDrift {
                detail: format!("pin {}, probed {}", pin.version, probed),
            }
            .diagnostic(),
        )
    }
}

/// Parses the release token off the `--version` stdout, conformed to the
/// RECORDED banner (the recorded-truth stamp: peregrine
/// `60f1138bced2a1e8a5e8719f1513ced013d85cc5`): `version_line()` renders
/// `pgr (Peregrine) <release>` (pgr-driver `lib.rs::version_line`), so
/// the token after the parenthesized tool name is the release
/// (`pgr (Peregrine) 0.22.0` → `0.22.0`). Anything else refuses typed.
fn parse_pgr_version(stdout: &str) -> Result<String, Diagnostic> {
    let rest = stdout
        .trim()
        .strip_prefix("pgr ")
        .ok_or_else(|| LinkError::ProbeFailed {
            detail: format!("unparseable pgr --version output: {stdout:?}"),
        })
        .map_err(|error| error.diagnostic())?;
    let mut tokens = rest.split_whitespace();
    let name = tokens.next().unwrap_or_default();
    if name != "(Peregrine)" {
        return Err(LinkError::ProbeFailed {
            detail: format!(
                "pgr --version output does not carry the recorded banner shape: {stdout:?}"
            ),
        }
        .diagnostic());
    }
    let token = tokens.next().unwrap_or_default();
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
        let (mut output, response) =
            run_with_argv(&self.pgr_path, &argv, req, &self.root, &*self.driver)?;
        self.collect_artifacts(req, &response.stdout, &mut output)?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HM-27 A1: "Explicit backend=peregrine never falls back to ld64;
    /// probe failure fails closed with remediation." The version read
    /// that gates the probe must parse the RECORDED banner (the
    /// recorded-truth stamp: peregrine
    /// 60f1138bced2a1e8a5e8719f1513ced013d85cc5, `pgr --version` = `pgr
    /// (Peregrine) 0.22.0`, binary sha256
    /// 9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06):
    /// the banner's second token is the parenthesized tool name, not the
    /// release.
    #[test]
    fn version_parsing_reads_the_recorded_banner() {
        let version = parse_pgr_version("pgr (Peregrine) 0.22.0\n").expect("parses");
        assert_eq!(version, "0.22.0");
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
