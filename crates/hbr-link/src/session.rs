//! The backend policy and the journaled link session
//! (docs/ARCHITECTURE.md §5.5): `auto` prefers a green peregrine probe and
//! falls back to ld64 with an explicit reason event; explicit
//! `backend = "peregrine"` fails closed (A1); every link journals its
//! backend and its A.6 link key (HM-26 A2); `verify` double-links and
//! compares digests (A3); and the HM-27 machine outputs — the
//! `--time-json` phase rows and notes (A4), the `--trace` spans and the
//! decoded `-dependency_info` record (A5) — are journalled as extension
//! events after a successful peregrine run.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use hbr_cas::ActionKey;
use hbr_diag::Diagnostic;
use hbr_events::{Event, EventSink, Journal};
use hbr_fixtures::FixtureSet;
use serde_json::Value;

use crate::error::LinkError;
use crate::key::{LinkKeyConfig, link_key};
use crate::ld64::Ld64Linker;
use crate::linker::{LinkOutput, Linker, LinkerId};
use crate::peregrine::PeregrineLinker;
use crate::request::LinkRequest;

/// The `[link].backend` configuration values (§7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendConfig {
    /// Peregrine when its probe is green, ld64 with a journaled fallback
    /// otherwise (§5.5 policy).
    Auto,
    /// Peregrine only: probe failure fails closed, never a fallback (A1).
    Peregrine,
    /// Apple ld64 only.
    Ld64,
}

impl FromStr for BackendConfig {
    type Err = LinkError;

    /// Parses the §7 backend names.
    ///
    /// # Errors
    ///
    /// [`LinkError::RequestInvalid`] (`HBR-0701`) for names outside
    /// `auto | peregrine | ld64`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(BackendConfig::Auto),
            "peregrine" => Ok(BackendConfig::Peregrine),
            "ld64" => Ok(BackendConfig::Ld64),
            other => Err(LinkError::RequestInvalid {
                detail: format!("{other:?} is not one of auto | peregrine | ld64"),
            }),
        }
    }
}

impl BackendConfig {
    /// The canonical §7 name (`auto | peregrine | ld64`), the key's
    /// `backend` setting and the journal's backend evidence.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            BackendConfig::Auto => "auto",
            BackendConfig::Peregrine => "peregrine",
            BackendConfig::Ld64 => "ld64",
        }
    }
}

/// One journaled linking context: both linkers, the hbr-events journal
/// (ADR-0007) and the A.6 key identity inputs (HM-26). The policy (§5.5)
/// lives in [`LinkSession::link`].
pub struct LinkSession<'a> {
    /// The Apple ld64 backend.
    pub ld64: Ld64Linker,
    /// The peregrine backend, when a `pgr` binary was located.
    pub peregrine: Option<PeregrineLinker>,
    /// The journal sink for this build (the build id rides on the
    /// journal's envelope, not on the session).
    pub journal: &'a Journal,
    /// The link key identity inputs (HM-26 A2): root, fingerprints and
    /// the configured backend. Every journalled `action_start`/`action_end`
    /// event carries the key computed from these.
    pub key_config: LinkKeyConfig,
}

impl LinkSession<'_> {
    /// The action id a link event is about: `link:<output file name>`.
    fn action_id(output: &Path) -> String {
        output.file_name().map_or_else(
            || "link".to_owned(),
            |name| format!("link:{}", name.to_string_lossy()),
        )
    }

    /// The `link_backend` extension event carrying the chosen backend (A2
    /// evidence; the typed start/end events have no backend field, and
    /// unknown kinds are preserved by the tolerant reader, HM-11 A2).
    fn journal_backend(&self, backend: &str, phase: &str, output: &Path) {
        self.journal.emit(Event::Extension {
            kind: "link_backend".to_owned(),
            fields: BTreeMap::from([
                ("action_id".to_owned(), Value::from(Self::action_id(output))),
                ("backend".to_owned(), Value::from(backend)),
                ("phase".to_owned(), Value::from(phase)),
            ]),
        });
    }

    /// Emits the typed start event (carrying the HM-26 A2 key) plus the
    /// backend evidence. Journal emits never fail; io failures are
    /// observational (`HBR-1102`) and never change the link verdict.
    fn journal_start(&self, backend: &str, key: &ActionKey, output: &Path) {
        self.journal.emit(Event::ActionStart {
            action_id: Self::action_id(output),
            domain: "link".to_owned(),
            key: key.to_string(),
            deps: Vec::new(),
        });
        self.journal_backend(backend, "start", output);
    }

    /// Emits the typed end event (carrying the HM-26 A2 key) plus the
    /// backend evidence (A2).
    fn journal_end(&self, backend: &str, key: &ActionKey, output: &Path) {
        self.journal.emit(Event::ActionEnd {
            action_id: Self::action_id(output),
            domain: "link".to_owned(),
            key: key.to_string(),
            dur_ms: 0,
        });
        self.journal_backend(backend, "end", output);
    }

    /// Emits the typed fallback event with the explicit reason (A2).
    fn journal_fallback(&self, backend: &str, reason: &str, output: &Path) {
        self.journal.emit(Event::Fallback {
            action_id: Self::action_id(output),
            backend: backend.to_owned(),
            reason: reason.to_owned(),
        });
    }

    /// Emits the HM-27 machine-output events for a successful peregrine
    /// link: one `link_phase` event per `--time-json` row plus one
    /// `link_phase_note` event per recorded note (A4), one
    /// `link_trace_span` event per `--trace` complete event, and one
    /// `link_dependency_info` event carrying the decoded record (A5 —
    /// the discovered-input feed the two-level graph key consumes).
    fn journal_artifacts(&self, output: &LinkOutput) {
        let action_id = Self::action_id(&output.path);
        if let Some(report) = &output.time_report {
            for phase in &report.rows {
                self.journal.emit(Event::Extension {
                    kind: "link_phase".to_owned(),
                    fields: BTreeMap::from([
                        ("action_id".to_owned(), Value::from(action_id.clone())),
                        ("phase".to_owned(), Value::from(phase.phase.clone())),
                        ("detail".to_owned(), Value::from(phase.detail.clone())),
                        ("wall_us".to_owned(), Value::from(phase.wall_us)),
                        ("permille".to_owned(), Value::from(phase.permille)),
                    ]),
                });
            }
            for note in &report.notes {
                self.journal.emit(Event::Extension {
                    kind: "link_phase_note".to_owned(),
                    fields: BTreeMap::from([
                        ("action_id".to_owned(), Value::from(action_id.clone())),
                        ("note".to_owned(), Value::from(note.clone())),
                    ]),
                });
            }
        }
        for span in &output.trace_spans {
            self.journal.emit(Event::Extension {
                kind: "link_trace_span".to_owned(),
                fields: BTreeMap::from([
                    ("action_id".to_owned(), Value::from(action_id.clone())),
                    ("name".to_owned(), Value::from(span.name.clone())),
                    ("ts_us".to_owned(), Value::from(span.ts_us)),
                    ("dur_us".to_owned(), Value::from(span.dur_us)),
                    ("tid".to_owned(), Value::from(span.tid)),
                ]),
            });
        }
        if let Some(dep_info) = &output.dependency_info {
            self.journal.emit(Event::Extension {
                kind: "link_dependency_info".to_owned(),
                fields: BTreeMap::from([
                    ("action_id".to_owned(), Value::from(action_id)),
                    (
                        "linker_version".to_owned(),
                        Value::from(dep_info.linker_version.clone()),
                    ),
                    (
                        "inputs".to_owned(),
                        Value::Array(dep_info.inputs.iter().cloned().map(Value::from).collect()),
                    ),
                    (
                        "outputs".to_owned(),
                        Value::Array(dep_info.outputs.iter().cloned().map(Value::from).collect()),
                    ),
                ]),
            });
        }
    }

    /// Emits the typed diagnostic event with its HBR code.
    fn journal_diagnostic(&self, code: &str, message: &str, output: &Path) {
        self.journal.emit(Event::Diagnostic {
            action_id: Self::action_id(output),
            code: code.to_owned(),
            message: message.to_owned(),
        });
    }

    /// The HM-49 capability gate (A4): the autolink scan + decision for
    /// a backend that could refuse the entries (ld64 honors them —
    /// verified against ld64's `Options.cpp`, the source the flag
    /// spellings cite — so its links pay no scan), and the
    /// mergeable-libraries refusal for every backend. The scan reads the
    /// request's real object bytes under the key config's root.
    fn gate_capabilities(&self, req: &LinkRequest, linker: LinkerId) -> Result<(), Diagnostic> {
        if !crate::autolink::honors_autolink(linker) {
            let entries = crate::autolink::scan_autolink_entries(&self.key_config.root, req)
                .map_err(|e| e.diagnostic())?;
            crate::autolink::autolink_decision(&entries, linker).map_err(|e| e.diagnostic())?;
        }
        crate::autolink::mergeable_decision(req, linker).map_err(|e| e.diagnostic())
    }

    /// The journaled capability gate: a red gate journals its diagnostic
    /// and fails with it (the fail-closed face, HM-49 A4).
    fn gate_or_journal(&self, linker: LinkerId, req: &LinkRequest) -> Result<(), Diagnostic> {
        if let Err(diagnostic) = self.gate_capabilities(req, linker) {
            self.journal_diagnostic(
                &diagnostic.code().to_string(),
                diagnostic.message(),
                &req.output,
            );
            return Err(diagnostic);
        }
        Ok(())
    }

    /// Computes the request's A.6 link key (HM-26 A2) or fails closed:
    /// a link whose key cannot be built must not run ungoverned. The
    /// failure is journalled.
    fn link_key_or_fail(&self, req: &LinkRequest) -> Result<ActionKey, Diagnostic> {
        match link_key(req, &self.key_config) {
            Ok(key) => Ok(key),
            Err(error) => {
                let diagnostic = error.diagnostic();
                self.journal_diagnostic(
                    &diagnostic.code().to_string(),
                    diagnostic.message(),
                    &req.output,
                );
                Err(diagnostic)
            }
        }
    }

    /// Runs `linker` with the backend and the A.6 key journalled on
    /// start and end (A2: "every link journals backend", HM-26: the key)
    /// and the HM-27 machine outputs journalled after a successful run.
    fn run(
        &self,
        backend: &str,
        linker: &dyn Linker,
        req: &LinkRequest,
        key: &ActionKey,
    ) -> Result<LinkOutput, Diagnostic> {
        self.journal_start(backend, key, &req.output);
        match linker.link(req) {
            Ok(output) => {
                self.journal_artifacts(&output);
                self.journal_end(backend, key, &req.output);
                Ok(output)
            }
            Err(diagnostic) => {
                self.journal_diagnostic(
                    &diagnostic.code().to_string(),
                    diagnostic.message(),
                    &req.output,
                );
                Err(diagnostic)
            }
        }
    }

    /// Links `req` under the §5.5 backend policy.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code: `HBR-0701` for an
    /// invalid request, `HBR-0709` when the key cannot be built (fail
    /// closed, HM-26), `HBR-0703` when a forced peregrine probe fails
    /// (A1, fail closed), `HBR-0705`/`HBR-0706` for tool/output failures.
    pub fn link(
        &self,
        config: BackendConfig,
        req: &LinkRequest,
        fx: &FixtureSet,
    ) -> Result<LinkOutput, Diagnostic> {
        req.validate().map_err(|e| e.diagnostic())?;
        match config {
            BackendConfig::Ld64 => {
                let key = self.link_key_or_fail(req)?;
                self.gate_or_journal(LinkerId::Ld64, req)?;
                self.run(LinkerId::Ld64.as_str(), &self.ld64, req, &key)
            }
            BackendConfig::Auto => {
                let key = self.link_key_or_fail(req)?;
                let Some(peregrine) = &self.peregrine else {
                    // No pgr located: ld64 without a fallback event — there
                    // was never a peregrine candidate to fall back from.
                    self.gate_or_journal(LinkerId::Ld64, req)?;
                    return self.run(LinkerId::Ld64.as_str(), &self.ld64, req, &key);
                };
                if let Err(probe_error) = peregrine.probe(fx) {
                    // Fallback carries an explicit reason event (A2).
                    self.journal_fallback(
                        LinkerId::Ld64.as_str(),
                        probe_error.message(),
                        &req.output,
                    );
                    return self.run(LinkerId::Ld64.as_str(), &self.ld64, req, &key);
                }
                // Green probe: peregrine is the chosen backend — when it
                // carries the capabilities the request needs (HM-49 A4).
                match self.gate_capabilities(req, LinkerId::Peregrine) {
                    Ok(()) => self.run(LinkerId::Peregrine.as_str(), peregrine, req, &key),
                    Err(capability) => {
                        // The probed peregrine lacks a capability the
                        // request needs: fallback with the explicit
                        // reason (A2), and re-gate — a request no backend
                        // can run (mergeable libraries) refuses typed
                        // here, never silently linked unmerged.
                        self.journal_fallback(
                            LinkerId::Ld64.as_str(),
                            capability.message(),
                            &req.output,
                        );
                        self.gate_or_journal(LinkerId::Ld64, req)?;
                        self.run(LinkerId::Ld64.as_str(), &self.ld64, req, &key)
                    }
                }
            }
            BackendConfig::Peregrine => {
                let key = self.link_key_or_fail(req)?;
                let Some(peregrine) = &self.peregrine else {
                    return Err(LinkError::ProbeFailed {
                        detail: "no peregrine binary was located".to_owned(),
                    }
                    .diagnostic());
                };
                // A1: probe failure fails closed, NEVER falls back.
                if let Err(probe_error) = peregrine.probe(fx) {
                    self.journal_diagnostic(
                        &probe_error.code().to_string(),
                        probe_error.message(),
                        &req.output,
                    );
                    return Err(probe_error);
                }
                // The capability gate (HM-49 A4): a green probe does not
                // make the backend able to run THIS request — the
                // autolink and mergeable refusals fail closed.
                self.gate_or_journal(LinkerId::Peregrine, req)?;
                self.run(LinkerId::Peregrine.as_str(), peregrine, req, &key)
            }
        }
    }
}

/// The `verify` mode (§5.5, A3): double-links into the two requests'
/// distinct output paths and compares digests. Equal digests set
/// `byte_identity = Some(true)`; a mismatch is an `HBR-0707` error.
///
/// # Errors
///
/// The underlying link diagnostics, or [`LinkError::VerifyMismatch`]
/// (`HBR-0707`) when the two outputs differ.
pub fn verify_identity(
    session: &LinkSession<'_>,
    config: BackendConfig,
    first: &LinkRequest,
    second: &LinkRequest,
    fx: &FixtureSet,
) -> Result<LinkOutput, Diagnostic> {
    let a = session.link(config, first, fx)?;
    let b = session.link(config, second, fx)?;
    if a.digest == b.digest {
        Ok(LinkOutput {
            path: a.path.clone(),
            digest: a.digest.clone(),
            byte_identity: Some(true),
            dur_ms: a.dur_ms.saturating_add(b.dur_ms),
            time_report: a.time_report.clone(),
            trace_spans: a.trace_spans.clone(),
            dependency_info: a.dependency_info.clone(),
        })
    } else {
        Err(LinkError::VerifyMismatch {
            detail: format!(
                "{} ({}) vs {} ({})",
                a.path.display(),
                a.digest,
                b.path.display(),
                b.digest
            ),
        }
        .diagnostic())
    }
}
