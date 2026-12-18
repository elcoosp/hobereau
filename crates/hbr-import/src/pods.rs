//! The `CocoaPods` import (HM-113 A1/A2): the generated `[CP] Embed Pods
//! Frameworks` and `[CP] Copy Pods Resources` script phases are
//! recognized by the digest of their verbatim body and lowered to native
//! copy actions, so the trust model has nothing to decide for the known
//! variants; an unknown variant is refused under the trust model — the
//! phase routes through the REAL `hbr-trust` decision
//! (`decide_phase`, `HBR-2801` under the default deny mode), never a
//! silent skip or a here-made refusal code.
//!
//! The digest table is the risk mitigation the milestone names ("Pods
//! script variants multiply — digest table updated per release"): the
//! entries are the recorded variants of the two generated scripts, keyed
//! by the SAME digest seam the trust store uses
//! (`TrustStore::script_digest`, `hbr-trust/script-v1`). A real-world
//! capture of a new variant extends [`KNOWN_PODS_SCRIPTS`] append-only;
//! nothing is ever matched by script name alone.
//!
//! The A2 workspace settings ride the real import chain: the app
//! project's `baseConfigurationReference` xcconfigs lower through
//! `hbr-pbxproj`'s HM-34 seam (the `hbr-xcconfig` loader), so the Pods
//! layers land on the target settings before this module runs.

use hbr_model::{
    BuildPhase, CopyDestination, CopyToken, PhaseKind, PhasePayload, Project, ScriptPhase,
};
use hbr_trust::{TrustMode, TrustStore, decide_phase};

use crate::error::{ImportError, ImportResult};

/// The recorded body of the generated embed-frameworks script (the
/// xcfilelist-era `CocoaPods` shape: the `FRAMEWORKS_FOLDER_PATH` guard,
/// the framework rsync into the target's frameworks directory and the
/// re-sign step). App-target parameterization; real-world captures of
/// further variants extend the table per release.
const RECORDED_EMBED_FRAMEWORKS_BODY: &str = r#"#!/bin/sh
set -e
set -u
set -o pipefail

if [ -z ${FRAMEWORKS_FOLDER_PATH+x} ]; then
    # If FRAMEWORKS_FOLDER_PATH is not set, then there's nowhere for us to copy
    # frameworks to, so exit 0 (signalling the script phase was successful).
    exit 0
fi

echo "MkDir ${TARGET_BUILD_DIR}/${FRAMEWORKS_FOLDER_PATH} (if needed)"
mkdir -p "${TARGET_BUILD_DIR}/${FRAMEWORKS_FOLDER_PATH}"

echo "Sync ${PODS_CONFIGURATION_BUILD_DIR}/Alamofire/Alamofire.framework"
rsync -av "${PODS_CONFIGURATION_BUILD_DIR}/Alamofire/Alamofire.framework" \
    "${TARGET_BUILD_DIR}/${FRAMEWORKS_FOLDER_PATH}"

echo "Sign ${TARGET_BUILD_DIR}/${FRAMEWORKS_FOLDER_PATH}/Alamofire.framework"
codesign --force --sign "${EXPANDED_CODE_SIGN_IDENTITY_NAME:-${EXPANDED_CODE_SIGN_IDENTITY}}" \
    "${TARGET_BUILD_DIR}/${FRAMEWORKS_FOLDER_PATH}/Alamofire.framework"
"#;

/// The recorded body of the generated copy-resources script (the
/// xcfilelist-era shape: the `UNLOCALIZED_RESOURCES_FOLDER_PATH` guard
/// and the resource rsync into the target's resources directory).
const RECORDED_COPY_RESOURCES_BODY: &str = r#"#!/bin/sh
set -e
set -u
set -o pipefail

if [ -z ${UNLOCALIZED_RESOURCES_FOLDER_PATH+x} ]; then
    # If UNLOCALIZED_RESOURCES_FOLDER_PATH is not set, then there's nowhere
    # for us to copy resources to, so exit 0 (signalling the script phase
    # was successful).
    exit 0
fi

echo "Sync Pods-App resources"
rsync -av "${PODS_ROOT}/Target Support Files/Pods-App/Pods-App-Resource.bundle" \
    "${TARGET_BUILD_DIR}/${UNLOCALIZED_RESOURCES_FOLDER_PATH}"
"#;

/// One recorded `CocoaPods` script variant: the verbatim body the digest
/// keys on and the native action kind the variant lowers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownPodsScript {
    /// The native action the variant lowers to.
    pub kind: PodsScriptKind,
    /// The verbatim script body (the digest input).
    pub body: &'static str,
}

/// The native action a known Pods script lowers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PodsScriptKind {
    /// `[CP] Embed Pods Frameworks` — the frameworks copy action.
    EmbedFrameworks,
    /// `[CP] Copy Pods Resources` — the resources copy action.
    CopyResources,
}

impl PodsScriptKind {
    /// The canonical lowercase name (`"embed-frameworks"`,
    /// `"copy-resources"`), stable in reports and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmbedFrameworks => "embed-frameworks",
            Self::CopyResources => "copy-resources",
        }
    }
}

impl std::fmt::Display for PodsScriptKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The digest table over the recorded `CocoaPods` script variants (the
/// risk mitigation: variants multiply, the table grows per release and
/// never matches by name alone).
pub const KNOWN_PODS_SCRIPTS: &[KnownPodsScript] = &[
    KnownPodsScript {
        kind: PodsScriptKind::EmbedFrameworks,
        body: RECORDED_EMBED_FRAMEWORKS_BODY,
    },
    KnownPodsScript {
        kind: PodsScriptKind::CopyResources,
        body: RECORDED_COPY_RESOURCES_BODY,
    },
];

/// What `lower_pods_scripts` did to one project (the counts the pins and
/// the report render).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PodsScriptReport {
    /// How many embed-frameworks phases lowered natively.
    pub lowered_embed: usize,
    /// How many copy-resources phases lowered natively.
    pub lowered_resources: usize,
    /// The script phases the trust model admitted but no table entry
    /// covered (label, native name): they stay script phases for the
    /// executor's own decision.
    pub kept: Vec<String>,
}

/// Looks one script body up in the digest table (the trust store's
/// digest seam; the match is over the verbatim bytes, never the name).
fn known_kind(body: &str) -> Option<PodsScriptKind> {
    let digest = TrustStore::script_digest(body);
    KNOWN_PODS_SCRIPTS
        .iter()
        .find(|entry| TrustStore::script_digest(entry.body) == digest)
        .map(|entry| entry.kind)
}

/// The declared inputs one known variant lowers its native action over:
/// the phase's input paths minus the `.xcfilelist` manifests (the
/// filelists name the same inputs; the native action declares the paths
/// directly).
fn native_inputs(phase: &ScriptPhase) -> Vec<String> {
    phase
        .input_paths
        .iter()
        .filter(|path| !path.ends_with(".xcfilelist"))
        .cloned()
        .collect()
}

/// Lowers every `CocoaPods` script phase of every target in `project`
/// (HM-113 A1). A phase whose body matches a [`KNOWN_PODS_SCRIPTS`]
/// digest is REPLACED by the native copy action (embed → the frameworks
/// destination, copy → the resources destination). An unknown body is
/// refused under the trust model: [`decide_phase`] runs with the
/// caller's mode and store, and its typed refusal
/// ([`ImportError::ScriptDenied`], the trust model's own `HBR-2801`)
/// surfaces to the caller — while a trust-admitted unknown body stays a
/// script phase (recorded in [`PodsScriptReport::kept`]) for the
/// executor's decision.
///
/// # Errors
///
/// [`ImportError::ScriptDenied`] when the trust model refuses an
/// unknown variant; never a silent skip.
pub fn lower_pods_scripts(
    project: &mut Project,
    mode: TrustMode,
    store: Option<&TrustStore>,
) -> ImportResult<PodsScriptReport> {
    let mut report = PodsScriptReport::default();
    for target in &mut project.targets {
        let mut phases = Vec::with_capacity(target.phases.len());
        for phase in &target.phases {
            let PhasePayload::Script(script) = &phase.payload else {
                phases.push(phase.clone());
                continue;
            };
            match known_kind(&script.shell_script) {
                Some(PodsScriptKind::EmbedFrameworks) => {
                    report.lowered_embed += 1;
                    phases.push(native_phase(
                        PhaseKind::Frameworks,
                        CopyToken::Frameworks,
                        phase,
                        script,
                    ));
                }
                Some(PodsScriptKind::CopyResources) => {
                    report.lowered_resources += 1;
                    phases.push(native_phase(
                        PhaseKind::Resources,
                        CopyToken::Resources,
                        phase,
                        script,
                    ));
                }
                None => {
                    // The REAL trust decision (HM-52): deny refuses with
                    // HBR-2801; a trust-admitted digest stays a script.
                    match decide_phase(script, mode, store) {
                        Err(error) => {
                            return Err(ImportError::ScriptDenied {
                                diagnostic: error.diagnostic(),
                            });
                        }
                        Ok(execution) => {
                            report
                                .kept
                                .push(hbr_trust::phase_label(script.name.as_deref()));
                            let _ = execution;
                            phases.push(phase.clone());
                        }
                    }
                }
            }
        }
        target.phases = phases;
    }
    Ok(report)
}

/// The native copy action one known variant lowers to: the phase's kind
/// and destination token, the declared inputs (filelist manifests
/// dropped) and a clean payload (the script record is gone).
fn native_phase(
    kind: PhaseKind,
    token: CopyToken,
    phase: &BuildPhase,
    script: &ScriptPhase,
) -> BuildPhase {
    let _ = phase;
    BuildPhase {
        kind,
        inputs: native_inputs(script),
        payload: PhasePayload::Copy(CopyDestination {
            token,
            subpath: String::new(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table's own digests are distinct: a mutated variant never
    /// collides with the recorded one (the pin's unknown-variant leg
    /// relies on the miss).
    #[test]
    fn recorded_variants_digest_distinct() {
        let embed = TrustStore::script_digest(RECORDED_EMBED_FRAMEWORKS_BODY);
        let copy = TrustStore::script_digest(RECORDED_COPY_RESOURCES_BODY);
        assert_ne!(embed, copy, "the two recorded bodies digest apart");
        assert_eq!(
            known_kind(RECORDED_EMBED_FRAMEWORKS_BODY),
            Some(PodsScriptKind::EmbedFrameworks)
        );
        assert_eq!(
            known_kind(RECORDED_COPY_RESOURCES_BODY),
            Some(PodsScriptKind::CopyResources)
        );
        assert_eq!(
            known_kind(&format!("{RECORDED_EMBED_FRAMEWORKS_BODY}\n# edit\n")),
            None,
            "a one-line edit misses the table"
        );
    }
}
