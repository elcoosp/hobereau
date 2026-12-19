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
    /// `HBR-2908`: a YAML construct outside the supported subset (the
    /// HM-113 yamlish refusal).
    pub const YAMLISH_UNSUPPORTED: u16 = 2908;
    /// `HBR-2909`: a manifest key outside the lowered `XcodeGen` subset.
    pub const KEY_UNSUPPORTED: u16 = 2909;
    /// `HBR-2910`: an `XcodeGen` target the importer cannot map.
    pub const TARGET_INVALID: u16 = 2910;
    /// `HBR-2911`: a Carthage xcframework that does not read as one.
    pub const CARTHAGE_FRAMEWORK_INVALID: u16 = 2911;
    /// `HBR-2912`: a Tuist manifest detected at the import root.
    pub const TUIST_DETECTED: u16 = 2912;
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
    /// The trust model refused a script phase the import could not lower
    /// (HM-113 A1: an unknown `CocoaPods` variant under the default deny
    /// mode). The code is the trust model's own (`HBR-2801`) and rides
    /// through unchanged — the import never mints a substitute refusal.
    #[error("{}", .diagnostic.message())]
    ScriptDenied {
        /// The trust decision's typed diagnostic.
        diagnostic: Diagnostic,
    },
    /// A YAML construct outside the supported subset refused (HM-113
    /// A3, `HBR-2908`): anchors, aliases, tags, block scalars, document
    /// separators and tab indentation name themselves.
    #[error("project.yml carries a YAML construct outside the supported subset: {detail}")]
    YamlishUnsupported {
        /// The construct and line the subset refused.
        detail: String,
    },
    /// A manifest key outside the lowered `XcodeGen` subset refused
    /// (HM-113 A3, `HBR-2909`): the importer lowers a documented subset
    /// and never silently drops the rest.
    #[error("project.yml key {key} is outside the lowered XcodeGen subset")]
    KeyUnsupported {
        /// The offending key (the dotted path for nested tables).
        key: String,
    },
    /// An `XcodeGen` target the importer cannot map refused (HM-113 A3,
    /// `HBR-2910`): an unknown `type`, a non-sequence `sources`, ….
    #[error("XcodeGen target cannot lower: {detail}")]
    TargetInvalid {
        /// What refuses and why.
        detail: String,
    },
    /// A platform outside the phase-1 macOS model refused (`HBR-2902`,
    /// the registry's own code the swiftpm import already uses).
    #[error("platform {platform} is outside the phase-1 macOS platform model")]
    PlatformUnsupported {
        /// The platform string the manifest named.
        platform: String,
    },
    /// A Carthage xcframework does not read as one (HM-113 A4,
    /// `HBR-2911`): a missing or malformed `Info.plist`, an unreadable
    /// directory.
    #[error("Carthage xcframework cannot lower: {detail}")]
    CarthageXcframeworkInvalid {
        /// What refuses and why.
        detail: String,
    },
    /// A Tuist manifest was detected at the import root (HM-113 A4's
    /// guidance leg, `HBR-2912`): hobereau imports the GENERATED
    /// project, never the Tuist manifest.
    #[error("Tuist manifest {path} detected; import the project tuist generates")]
    TuistDetected {
        /// The detected manifest path, repo-relative.
        path: String,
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
            Self::Parser { diagnostic } | Self::ScriptDenied { diagnostic } => diagnostic.clone(),
            Self::YamlishUnsupported { detail } => Diagnostic::new(
                Code::new(codes::YAMLISH_UNSUPPORTED),
                format!(
                    "project.yml carries a YAML construct outside the supported subset: \
                         {detail}"
                ),
                "rewrite the construct with plain block mappings and sequences; anchors, \
                 aliases, tags, block scalars, document separators and tab indentation are \
                 refused",
            ),
            Self::KeyUnsupported { key } => Diagnostic::new(
                Code::new(codes::KEY_UNSUPPORTED),
                format!("project.yml key {key} is outside the lowered XcodeGen subset"),
                "drop the key or lower it manually; the lowered set is name, options, \
                 settings and targets with their documented members",
            ),
            Self::TargetInvalid { detail } => Diagnostic::new(
                Code::new(codes::TARGET_INVALID),
                format!("XcodeGen target cannot lower: {detail}"),
                "map the target to one of the supported types or import the generated \
                 project instead of the manifest",
            ),
            Self::PlatformUnsupported { platform } => Diagnostic::new(
                Code::new(2902),
                format!("platform {platform} is outside the phase-1 macOS platform model"),
                "target macos only until HM-66 expands the platform model to the iOS family",
            ),
            Self::CarthageXcframeworkInvalid { detail } => Diagnostic::new(
                Code::new(codes::CARTHAGE_FRAMEWORK_INVALID),
                format!("Carthage xcframework cannot lower: {detail}"),
                "rebuild the framework with carthage build or drop it from the import",
            ),
            Self::TuistDetected { path } => Diagnostic::new(
                Code::new(codes::TUIST_DETECTED),
                format!("Tuist manifest {path} detected; import the project tuist generates"),
                "run tuist generate and point hobereau at the generated .xcodeproj; \
                 hobereau does not read the Tuist manifest",
            ),
        }
    }
}
