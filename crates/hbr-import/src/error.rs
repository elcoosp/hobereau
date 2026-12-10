//! The `hbr-import` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2905`/`HBR-2906`, the append-only registry's `hbr-import` block,
//! HM-54). Parser diagnostics ride through unchanged in
//! [`ImportError::Parser`] — the registry code is the owning importer's
//! (A.10 convention: the code is theirs, P5: nothing downstream sees
//! importer types).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-2905`: no detectable project input at the analysis root.
    pub const NO_PROJECT: u16 = 2905;
    /// `HBR-2906`: a detected project input is unreadable at the
    /// import-analysis layer (I/O, not parsing).
    pub const INPUT_UNREADABLE: u16 = 2906;
}

/// Errors raised by `hbr-import` while detecting inputs and analyzing
/// them. Every variant maps to a registered HBR code via
/// [`ImportError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// No `SwiftPM` package, Xcode project or workspace was found at the
    /// analysis root (`HBR-2905`).
    #[error("no SwiftPM package, Xcode project or workspace found at {root}")]
    NoProject {
        /// The analysis root as the caller passed it.
        root: String,
    },
    /// A detected project input could not be read (`HBR-2906`): the file
    /// exists at detection time but vanished, or the filesystem refused
    /// the read. Parse failures are [`ImportError::Parser`], not this.
    #[error("project input unreadable during import analysis: {detail}")]
    InputUnreadable {
        /// What the filesystem refused.
        detail: String,
    },
    /// An importer rejected its input: the diagnostics code is the
    /// owning importer's (`hbr-swiftpm` 05xx, `hbr-pbxproj` 04xx/30xx) and
    /// rides through unchanged (A.10: the registry code is theirs).
    #[error("{}", .diagnostic.message())]
    Parser {
        /// The importer's typed diagnostic.
        diagnostic: Diagnostic,
    },
}

/// The result type for the import-analysis surfaces.
pub type ImportResult<T> = Result<T, ImportError>;

impl ImportError {
    /// The registry diagnostic for this error (§8 convention: every error
    /// enum maps into the append-only registry).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::NoProject { root } => Diagnostic::new(
                Code::new(codes::NO_PROJECT),
                format!("no SwiftPM package, Xcode project or workspace found at {root}"),
                "run the command in a directory holding a Package.swift, an .xcodeproj or an \
                 .xcworkspace",
            ),
            Self::InputUnreadable { detail } => Diagnostic::new(
                Code::new(codes::INPUT_UNREADABLE),
                format!("project input unreadable during import analysis: {detail}"),
                "check that the detected project files exist and are readable; parser \
                 diagnostics carry the owning importer's code",
            ),
            Self::Parser { diagnostic } => diagnostic.clone(),
        }
    }
}
