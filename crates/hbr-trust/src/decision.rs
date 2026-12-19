//! The trust decision (HM-52 A1: "Script phases are denied by default
//! with a diagnostic naming the phase and the setting that enables it").
//!
//! [`decide_phase`] and [`decide_rule`] resolve one script record under a
//! [`TrustMode`]. A deny decision is the typed `HBR-2801`; a declared
//! decision carries the [`SandboxPolicy`] built from the record's
//! declared IO; a trusted decision consults the [`TrustStore`] by script
//! digest. The executor marks the record `trusted` only after a decision
//! allows it — the model's own gate
//! (`hbr_model::ScriptPhase::ensure_execution_allowed`, `HBR-0419`) keeps
//! failing until then.

use hbr_model::ScriptPhase;

use crate::error::{TrustError, TrustResult};
use crate::mode::TrustMode;
use crate::profile::SandboxPolicy;
use crate::trust_store::TrustStore;

/// The execution one script record reaches under the trust model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptExecution {
    /// Run as-is: trusted mode and the script digest is allowlisted
    /// (HM-52 A4). No sandbox, no cache policy change — trusted scripts
    /// opt out of both deliberately.
    Trusted,
    /// Run sandboxed with this policy (HM-52 A2/A3): the generated
    /// profile allows exactly the declared IO and denies the network.
    Declared(SandboxPolicy),
}

/// Renders the record name a diagnostic carries: the phase name when one
/// exists, the honest unnamed form otherwise.
#[must_use]
pub fn phase_label(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("the shell script phase {name:?}"),
        None => "an unnamed shell script phase".to_owned(),
    }
}

/// Resolves one shell-script phase under `mode` (HM-52 A1).
///
/// # Errors
///
/// [`TrustError::ScriptDenied`] (`HBR-2801`) under
/// [`TrustMode::Deny`] — naming the phase and the `scripts.mode` setting
/// — and for an unlisted digest under [`TrustMode::Trusted`].
/// [`TrustError::ProfileRefused`] (`HBR-2806`) when the phase's declared
/// IO cannot become a sandbox policy (absolute or escaping paths,
/// `.xcfilelist` members whose expansion is not phase-1 scope).
pub fn decide_phase(
    phase: &ScriptPhase,
    mode: TrustMode,
    store: Option<&TrustStore>,
) -> TrustResult<ScriptExecution> {
    let label = phase_label(phase.name.as_deref());
    match mode {
        TrustMode::Deny => Err(TrustError::ScriptDenied {
            phase: label,
            setting: "scripts.mode".to_owned(),
        }),
        TrustMode::Trusted => {
            let digest = TrustStore::script_digest(&phase.shell_script);
            match store {
                Some(store) if store.is_trusted(&digest) => Ok(ScriptExecution::Trusted),
                _ => Err(TrustError::ScriptDenied {
                    phase: label,
                    setting: format!(
                        "scripts.mode (digest {} is not allowlisted)",
                        digest.to_hex()
                    ),
                }),
            }
        }
        TrustMode::Declared => {
            refuse_file_lists(
                &label,
                phase.input_file_lists.as_deref(),
                phase.output_file_lists.as_deref(),
            )?;
            let policy = SandboxPolicy::from_declared(&phase.input_paths, &phase.output_paths)?;
            Ok(ScriptExecution::Declared(policy))
        }
    }
}

/// Resolves one build rule under `mode` (the `ScriptRule` gate mirrors
/// the phase gate; rules carry `script: Option<String>` and build-rule
/// IO, and never carry `.xcfilelist` members).
///
/// # Errors
///
/// [`TrustError::ScriptDenied`] (`HBR-2801`) under [`TrustMode::Deny`]
/// and for an unlisted or absent script under [`TrustMode::Trusted`];
/// [`TrustError::ProfileRefused`] (`HBR-2806`) for non-hermetic declared
/// IO.
pub fn decide_rule(
    rule: &hbr_model::ScriptRule,
    mode: TrustMode,
    store: Option<&TrustStore>,
) -> TrustResult<ScriptExecution> {
    let label = match &rule.name {
        Some(name) => format!("the build rule {name:?}"),
        None => "an unnamed build rule".to_owned(),
    };
    match mode {
        TrustMode::Deny => Err(TrustError::ScriptDenied {
            phase: label,
            setting: "scripts.mode".to_owned(),
        }),
        TrustMode::Trusted => {
            let Some(script) = rule.script.as_deref() else {
                return Err(TrustError::ScriptDenied {
                    phase: label,
                    setting: "scripts.mode (the rule carries no script body)".to_owned(),
                });
            };
            let digest = TrustStore::script_digest(script);
            match store {
                Some(store) if store.is_trusted(&digest) => Ok(ScriptExecution::Trusted),
                _ => Err(TrustError::ScriptDenied {
                    phase: label,
                    setting: format!(
                        "scripts.mode (digest {} is not allowlisted)",
                        digest.to_hex()
                    ),
                }),
            }
        }
        TrustMode::Declared => {
            refuse_file_lists(&label, None, None)?;
            let policy = SandboxPolicy::from_declared(&rule.input_files, &rule.output_files)?;
            Ok(ScriptExecution::Declared(policy))
        }
    }
}

/// `.xcfilelist` members name their paths in a separate file; expanding
/// them is not phase-1 scope. Refuse with the typed code and the
/// workaround (P2) — never silently drop the file lists.
fn refuse_file_lists(
    label: &str,
    input_file_lists: Option<&str>,
    output_file_lists: Option<&str>,
) -> TrustResult<()> {
    if input_file_lists.is_some() || output_file_lists.is_some() {
        return Err(TrustError::ProfileRefused {
            detail: format!(
                "{label} declares .xcfilelist members; expand them into explicit \
                 inputPaths/outputPaths or use trusted mode"
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(name: &str, script: &str) -> ScriptPhase {
        ScriptPhase {
            name: Some(name.to_owned()),
            shell_script: script.to_owned(),
            input_paths: vec!["Sources/in.txt".to_owned()],
            output_paths: vec!["build/out.txt".to_owned()],
            input_file_lists: None,
            output_file_lists: None,
            run_only_for_deployment_postprocessing: false,
            always_out_of_date: false,
            trusted: false,
        }
    }

    #[test]
    fn deny_is_the_default_and_names_the_setting() {
        let error = decide_phase(&phase("Gen", "echo hi"), TrustMode::Deny, None)
            .expect_err("deny refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2801");
        let diagnostic = error.diagnostic();
        let message = diagnostic.message().to_owned();
        assert!(
            message.contains("the shell script phase \"Gen\""),
            "names the phase: {message}"
        );
        assert!(
            message.contains("scripts.mode"),
            "names the setting: {message}"
        );
        let unnamed = ScriptPhase {
            name: None,
            ..phase("Gen", "echo hi")
        };
        let error = decide_phase(&unnamed, TrustMode::Deny, None).expect_err("still refuses");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("an unnamed shell script phase"),
            "the unnamed form is honest: {message}",
            message = error.diagnostic().message()
        );
    }

    #[test]
    fn declared_carries_the_policy_from_the_declared_io() {
        let execution = decide_phase(&phase("Gen", "echo hi"), TrustMode::Declared, None)
            .expect("declared allows");
        let ScriptExecution::Declared(policy) = execution else {
            panic!("expected Declared, got {execution:?}")
        };
        assert_eq!(policy.reads(), ["Sources/in.txt"]);
        assert_eq!(policy.writes(), ["build/out.txt"]);
    }

    #[test]
    fn file_lists_are_refused_in_declared_mode() {
        let mut listed = phase("Gen", "echo hi");
        listed.input_file_lists = Some("Inputs.xcfilelist".to_owned());
        let error =
            decide_phase(&listed, TrustMode::Declared, None).expect_err("file lists refuse");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2806");
    }

    #[test]
    fn trusted_mode_consults_the_digest_allowlist() {
        let script = "echo hi";
        let mut store = TrustStore::new();
        store.trust(&TrustStore::script_digest(script), "session");
        assert_eq!(
            decide_phase(&phase("Gen", script), TrustMode::Trusted, Some(&store)),
            Ok(ScriptExecution::Trusted)
        );
        let error = decide_phase(&phase("Gen", script), TrustMode::Trusted, None)
            .expect_err("unlisted refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2801");
    }
}
