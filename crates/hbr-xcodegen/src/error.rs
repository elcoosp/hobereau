//! The `hbr-xcodegen` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2501`..`HBR-2504` from HM-110; the codes are appended to the
//! registry's hbr-xcodegen block, never reused).

use hbr_diag::{Code, Diagnostic};

/// The crate's result alias.
pub type XcodegenResult<T> = Result<T, XcodegenError>;

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-2501`: the project model is not in the generateable shape.
    pub const SHAPE_REFUSED: u16 = 2501;
    /// `HBR-2502`: `generate --check` found drift.
    pub const CHECK_MISMATCH: u16 = 2502;
    /// `HBR-2503`: the pbxproj edit's anchor does not resolve.
    pub const EDIT_REFUSED: u16 = 2503;
    /// `HBR-2504`: two objects claim one deterministic object id.
    pub const IDENTITY_COLLISION: u16 = 2504;
}

/// Everything the generation and edit surface can refuse, mapped into
/// the registry's `HBR-25xx` block on [`XcodegenError::diagnostic`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum XcodegenError {
    /// The model carries something the synchronized-folder shape cannot
    /// represent: a file that is not on disk, a classification Xcode's
    /// synchronized folders do not make, a platform outside the phase-1
    /// macOS set, a build phase or dependency edge the shape carries no
    /// object for, a target that collides with the reserved external
    /// build target's name. The generator refuses instead of dropping
    /// anything silently.
    #[error("the project model is not in the generateable shape: {detail}")]
    ShapeRefused {
        /// The refusing detail (names the target, file or field).
        detail: String,
    },
    /// `generate --check` regenerated the project and the bytes differ
    /// from what the on-disk project carries.
    #[error("generate --check found drift: {detail}")]
    CheckMismatch {
        /// The drifted file names (relative to the root).
        detail: String,
    },
    /// The lossless edit could not locate its anchor: the named target
    /// (or the project's configuration list) is absent, or a
    /// configuration carries no `buildSettings` dictionary to splice.
    #[error("the pbxproj edit refused: {detail}")]
    EditRefused {
        /// The missing-anchor detail.
        detail: String,
    },
    /// Two distinct semantic identities hash to one object id. The ids
    /// are BLAKE3 digests of `isa|identity`, so this names a generator
    /// bug, never a user error.
    #[error("two objects claim one deterministic object id: {detail}")]
    IdentityCollision {
        /// The colliding id and both identities.
        detail: String,
    },
}

impl XcodegenError {
    /// Maps the error into the registry's diagnostic block: code, message
    /// and a remediation that starts with a lowercase verb and never
    /// contains an absolute path (C.3).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            XcodegenError::ShapeRefused { detail } => (
                codes::SHAPE_REFUSED,
                format!("the project model is not in the generateable shape: {detail}"),
                "check that every target file exists under the repo root and classifies \
                 the way Xcode's synchronized folders classify, and that the model \
                 carries no phase, dependency edge or platform the synchronized shape \
                 cannot represent; the report names every normalization that was applied",
            ),
            XcodegenError::CheckMismatch { detail } => (
                codes::CHECK_MISMATCH,
                format!("generate --check found drift: {detail}"),
                "re-run `hobereau generate` to rewrite the project from the current \
                 model, or inspect the named file before regenerating; Xcode rewrites \
                 generated projects on open and regeneration is the documented recovery",
            ),
            XcodegenError::EditRefused { detail } => (
                codes::EDIT_REFUSED,
                format!("the pbxproj edit refused: {detail}"),
                "check the named anchor exists in the document and carries a \
                 buildSettings dictionary; the editor splices only through anchors the \
                 lossless CST locates and never inserts a target or configuration list \
                 that is not there",
            ),
            XcodegenError::IdentityCollision { detail } => (
                codes::IDENTITY_COLLISION,
                format!("two objects claim one deterministic object id: {detail}"),
                "rename one of the colliding objects; the ids are BLAKE3 digests of \
                 each object's semantic identity, so a collision between distinct \
                 identities names a generator bug to report",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_carry_the_registry_codes_and_contract() {
        let error = XcodegenError::ShapeRefused {
            detail: "target App carries a dependency edge".to_owned(),
        };
        let diagnostic = error.diagnostic();
        assert_eq!(
            diagnostic.message(),
            "the project model is not in the generateable shape: target App carries a \
             dependency edge"
        );
        // The remediation starts with a lowercase verb (C.3) and the
        // message carries no remediation text.
        assert!(diagnostic.remediation().starts_with("check"));
    }
}
