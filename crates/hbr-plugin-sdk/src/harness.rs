//! The conformance harness (HM-112 A4: "Reference plugins pass
//! conformance tests through the SDK harness").
//!
//! [`conformance`] drives one plugin binary through the protocol's
//! contract, check by check, through the caller's [`ToolDriver`] (the
//! sanctioned spawn seam — the harness never builds a private `Command`
//! site):
//!
//! - `binary-present` — the executable hashes (BLAKE3).
//! - `hello-ok` — the `initialize` exchange answers a well-formed
//!   result.
//! - `protocol-version-match` — the plugin speaks
//!   [`hbr_plugin::PROTOCOL_VERSION`] (the A3 negotiation rule).
//! - `capabilities-declared` — the reply's capability words parse and
//!   cover the spec's declared capabilities.
//! - `perform-roundtrip-<action>` — one spawn per declared action: the
//!   reply returns every declared output path with content, and nothing
//!   undeclared.
//!
//! The harness is infallible: every failure lands in its check's detail
//! (the honest bytes), never a panic — a plugin that speaks garbage is
//! exactly the input the harness exists for.

use std::path::{Path, PathBuf};

use hbr_exec::ToolDriver;
use hbr_fs::Digest;
use hbr_plugin::manifest::PluginDeclaration;
use hbr_plugin::protocol::PROTOCOL_VERSION;
use hbr_plugin::{Capability, PluginActionSpec, PluginError, PluginHost};

/// The plugin under test: the binary, the author-declared capabilities
/// and the actions to round-trip.
#[derive(Clone, Debug)]
pub struct HarnessSpec {
    /// The plugin's name (diagnostics only).
    pub plugin: String,
    /// The plugin binary's path.
    pub binary: PathBuf,
    /// The capabilities the author claims the plugin provides.
    pub capabilities: Vec<Capability>,
    /// The actions the conformance run round-trips.
    pub actions: Vec<PluginActionSpec>,
}

/// One conformance check's outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// The check's name (`hello-ok`, `perform-roundtrip-lint-swift`, …).
    pub name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// What the check observed (the honest bytes on failure).
    pub detail: String,
}

/// The full conformance verdict: every check and the overall pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConformanceReport {
    /// The checks, in run order.
    pub checks: Vec<Check>,
    /// `true` when every check passed.
    pub passed: bool,
}

impl ConformanceReport {
    /// The human-readable rendering (`PASS`/`FAIL` per line).
    #[must_use]
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for check in &self.checks {
            let verdict = if check.passed { "PASS" } else { "FAIL" };
            let _ = writeln!(out, "{verdict} {}: {}", check.name, check.detail);
        }
        out.push_str(if self.passed {
            "conformance: PASS\n"
        } else {
            "conformance: FAIL\n"
        });
        out
    }
}

/// Runs the conformance suite for `spec` under `root` (the worktree the
/// declared input/output paths resolve against; declared input files
/// are hashed when present, else they ride the empty digest). Every
/// spawn goes through `driver`.
#[must_use]
pub fn conformance(spec: &HarnessSpec, driver: &dyn ToolDriver, root: &Path) -> ConformanceReport {
    let mut checks = Vec::new();

    // binary-present: the plugin hashes.
    let digest = match Digest::of_file(&spec.binary) {
        Ok(digest) => {
            checks.push(Check {
                name: "binary-present".to_owned(),
                passed: true,
                detail: digest.to_hex(),
            });
            digest.to_hex()
        }
        Err(error) => {
            checks.push(Check {
                name: "binary-present".to_owned(),
                passed: false,
                detail: error.to_string(),
            });
            return finish(checks);
        }
    };

    // The host under test: the declaration pins the binary's own digest
    // (the harness tests the protocol, not the pin — the pin is the
    // user-side trust decision the host enforces).
    let declaration = PluginDeclaration {
        name: spec.plugin.clone(),
        url: spec.binary.display().to_string(),
        digest,
        capabilities: spec.capabilities.clone(),
        actions: spec.actions.clone(),
    };
    let Ok(host) = PluginHost::new(declaration, root) else {
        checks.push(Check {
            name: "host-builds".to_owned(),
            passed: false,
            detail: "the host refused the harness spec".to_owned(),
        });
        return finish(checks);
    };

    // hello-ok: the initialize exchange answers a well-formed result.
    let handshake = match host.handshake(driver) {
        Ok(handshake) => {
            checks.push(Check {
                name: "hello-ok".to_owned(),
                passed: true,
                detail: format!(
                    "plugin version {}",
                    handshake
                        .plugin_version
                        .as_deref()
                        .unwrap_or("(unreported)")
                ),
            });
            handshake
        }
        Err(error) => {
            checks.push(failed("hello-ok", &error));
            return finish(checks);
        }
    };

    // protocol-version-match: the negotiation rule (HM-112 A3).
    checks.push(Check {
        name: "protocol-version-match".to_owned(),
        passed: handshake.protocol_version == PROTOCOL_VERSION,
        detail: format!(
            "plugin speaks {} , host speaks {PROTOCOL_VERSION}",
            handshake.protocol_version
        ),
    });

    // capabilities-declared: the reply's words parse and cover the
    // spec's claims.
    let mut words = Vec::new();
    let mut parses = true;
    for word in &handshake.capabilities {
        match Capability::parse(word) {
            Ok(capability) => words.push(capability),
            Err(_) => parses = false,
        }
    }
    let covers = spec
        .capabilities
        .iter()
        .all(|claimed| words.contains(claimed));
    checks.push(Check {
        name: "capabilities-declared".to_owned(),
        passed: parses && covers,
        detail: format!(
            "reply {:?} covers claims {:?} (well-formed: {parses})",
            handshake.capabilities,
            spec.capabilities
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>()
        ),
    });

    // perform-roundtrip-<action>: one spawn per declared action.
    for action in &spec.actions {
        let mut inputs = Vec::with_capacity(action.inputs.len());
        for input in &action.inputs {
            let digest =
                Digest::of_file(&root.join(input)).unwrap_or_else(|_| Digest::of_bytes(&[]));
            inputs.push((input.clone(), digest.to_hex()));
        }
        match host.perform(driver, action, &inputs) {
            Ok(outcome) => {
                let returned = outcome
                    .outputs
                    .iter()
                    .map(|output| output.path.as_str())
                    .collect::<Vec<_>>();
                let complete = action
                    .outputs
                    .iter()
                    .all(|declared| returned.contains(&declared.as_str()));
                checks.push(Check {
                    name: format!("perform-roundtrip-{}", action.name),
                    passed: complete,
                    detail: format!(
                        "declared {:?}, returned {returned:?} (complete: {complete})",
                        action.outputs
                    ),
                });
            }
            Err(error) => checks.push(failed(
                &format!("perform-roundtrip-{}", action.name),
                &error,
            )),
        }
    }

    finish(checks)
}

/// One failed check from a typed plugin error.
fn failed(name: &str, error: &PluginError) -> Check {
    Check {
        name: name.to_owned(),
        passed: false,
        detail: error.to_string(),
    }
}

/// Wraps the verdict from the checks collected so far.
fn finish(checks: Vec<Check>) -> ConformanceReport {
    let passed = checks.iter().all(|check| check.passed);
    ConformanceReport { checks, passed }
}
