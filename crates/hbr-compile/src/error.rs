//! The `hbr-compile` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0601`…`HBR-0613`, docs/ARCHITECTURE.md A.10; the swiftc factory
//! is HM-25).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0601`: a compile input (source or header) could not be read.
    pub const SOURCE_UNREADABLE: u16 = 601;
    /// `HBR-0602`: a tool-emitted dependency file is not a GCC-style `.d`.
    pub const DEPFILE_INVALID: u16 = 602;
    /// `HBR-0603`: a dependency path is outside the worktree root.
    pub const DEP_PATH_OUTSIDE: u16 = 603;
    /// `HBR-0604`: the scan-dependencies output does not match the schema.
    pub const SCAN_OUTPUT_INVALID: u16 = 604;
    /// `HBR-0605`: the module scan graph has a dependency cycle (A2).
    pub const SCAN_CYCLE: u16 = 605;
    /// `HBR-0606`: the compile tool invocation reported failure.
    pub const TOOL_FAILED: u16 = 606;
    /// `HBR-0607`: the compile output is missing or unreadable.
    pub const OUTPUT_INVALID: u16 = 607;
    /// `HBR-0608`: the compile action key could not be built.
    pub const KEY_INVALID: u16 = 608;
    /// `HBR-0609`: the source file type is unsupported (fail closed).
    pub const SOURCE_UNSUPPORTED: u16 = 609;
    /// `HBR-0610`: a build setting failed to expand before argv synthesis.
    pub const SETTING_UNRESOLVED: u16 = 610;
    /// `HBR-0611`: a tool-emitted diagnostic parsed from stderr with its
    /// span (HM-24; produced by the parser, not an error variant).
    pub const TOOL_DIAGNOSTIC: u16 = 611;
    /// `HBR-0612`: a swift build setting carries a value outside its
    /// documented set (HM-25; fail closed before argv synthesis).
    pub const SWIFT_SETTING_INVALID: u16 = 612;
    /// `HBR-0613`: a module product bundle is not a well-formed encoding
    /// v1 payload (HM-25; a lying or poisoned payload never decodes).
    pub const MODULE_PRODUCT_INVALID: u16 = 613;
}

/// Errors raised by `hbr-compile` while planning and running compile
/// actions. Every variant maps to a registered HBR code via
/// [`CompileError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CompileError {
    /// A compile input (source or header) could not be read for digesting.
    #[error("compile input could not be read: {path}")]
    SourceUnreadable {
        /// The offending path.
        path: String,
        /// The underlying problem.
        detail: String,
    },
    /// A tool-emitted dependency file is not a GCC-style `.d` rule.
    #[error("dependency file is invalid: {detail}")]
    DepfileInvalid {
        /// What is wrong with the file.
        detail: String,
    },
    /// A dependency path is outside the worktree root, so it cannot become
    /// a hermetic `@repo` token (§5.1).
    #[error("dependency path is outside the worktree root: {path}")]
    DepPathOutside {
        /// The offending path.
        path: String,
    },
    /// The scan-dependencies output does not match the documented schema.
    #[error("scan-dependencies output is invalid: {detail}")]
    ScanOutputInvalid {
        /// The missing or mis-shaped field.
        detail: String,
    },
    /// The module scan graph has a dependency cycle (A2: HBR diagnostic).
    #[error("module scan graph has a dependency cycle: {cycle}")]
    ScanCycle {
        /// The rendered cycle path, e.g. `app -> util -> core -> app`.
        cycle: String,
    },
    /// The compile tool invocation reported failure.
    #[error("compile tool invocation failed: {detail}")]
    ToolFailed {
        /// The tool, exit code and captured stderr.
        detail: String,
    },
    /// The compile output is missing or unreadable after a successful run.
    #[error("compile output is missing or unreadable: {path}")]
    OutputInvalid {
        /// The offending output path.
        path: String,
        /// The underlying problem.
        detail: String,
    },
    /// The compile action key could not be built (§5.2 preimage rules).
    #[error("compile action key could not be built: {detail}")]
    KeyInvalid {
        /// The underlying key-building problem.
        detail: String,
    },
    /// The source file type is outside the phase-1 compile set (§1
    /// non-goals: reject with a typed diagnostic, never silently skip).
    #[error("source file type is unsupported: {path}")]
    SourceUnsupported {
        /// The offending path.
        path: String,
    },
    /// A build setting failed to expand before argv synthesis (HM-24; the
    /// typed `hbr-model` expansion failure surfaces its detail).
    #[error("build setting failed to expand: {setting}")]
    SettingUnresolved {
        /// The setting name that failed.
        setting: String,
        /// The underlying expansion problem.
        detail: String,
    },
    /// A swift build setting carries a value outside its documented set
    /// (HM-25; fail closed before argv synthesis — never silently skip).
    #[error("swift build setting carries an unknown value: {setting}={value}")]
    SwiftSettingInvalid {
        /// The setting name that failed validation.
        setting: String,
        /// The offending value.
        value: String,
    },
    /// A module product bundle is not a well-formed encoding v1 payload
    /// (HM-25; the CAS payload of a module compile never decodes partially).
    #[error("module product bundle is invalid: {detail}")]
    ModuleProductInvalid {
        /// What is wrong with the payload.
        detail: String,
    },
}

impl CompileError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0601` unreadable input, `HBR-0602` invalid dep file, `HBR-0603`
    /// dep path outside the root, `HBR-0604` invalid scan output, `HBR-0605`
    /// scan cycle, `HBR-0606` tool failure, `HBR-0607` missing output,
    /// `HBR-0608` key failure, `HBR-0609` unsupported source type,
    /// `HBR-0610` unresolved setting, `HBR-0612` invalid swift setting,
    /// `HBR-0613` invalid module product bundle.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            CompileError::SourceUnreadable { path, detail } => (
                codes::SOURCE_UNREADABLE,
                format!("compile input could not be read: {path}"),
                "check that the source or header file exists and is readable; digests come from \
                 the StatCache at plan time",
                format!("{path}: {detail}"),
            ),
            CompileError::DepfileInvalid { detail } => (
                codes::DEPFILE_INVALID,
                format!("dependency file is invalid: {detail}"),
                "the tool's -MD -MF output must be a GCC-style .d rule; rebuild the action to \
                 regenerate it",
                detail.clone(),
            ),
            CompileError::DepPathOutside { path } => (
                codes::DEP_PATH_OUTSIDE,
                format!("dependency path is outside the worktree root: {path}"),
                "compile with repo-relative or root-internal absolute paths; dependencies \
                 outside the worktree root cannot become @repo tokens (§5.1)",
                path.clone(),
            ),
            CompileError::ScanOutputInvalid { detail } => (
                codes::SCAN_OUTPUT_INVALID,
                format!("scan-dependencies output is invalid: {detail}"),
                "the swift-frontend -frontend -scan-dependencies JSON must carry a modules \
                 array with name, sourceFiles and dependsOn; regenerate it with a current \
                 swift toolchain",
                detail.clone(),
            ),
            CompileError::ScanCycle { cycle } => (
                codes::SCAN_CYCLE,
                format!("module scan graph has a dependency cycle: {cycle}"),
                "break the module cycle reported in the detail context; the explicit-module \
                 build requires a DAG (HM-09 A2)",
                cycle.clone(),
            ),
            CompileError::ToolFailed { detail } => (
                codes::TOOL_FAILED,
                format!("compile tool invocation failed: {detail}"),
                "check the captured stderr and the compile argv; the tool must exit 0 for the \
                 action to produce output",
                detail.clone(),
            ),
            CompileError::OutputInvalid { path, detail } => (
                codes::OUTPUT_INVALID,
                format!("compile output is missing or unreadable: {path}"),
                "the compile argv must -o the declared output path; check the tool script and \
                 the output-file-map layout",
                format!("{path}: {detail}"),
            ),
            CompileError::KeyInvalid { detail } => (
                codes::KEY_INVALID,
                format!("compile action key could not be built: {detail}"),
                "build keys through hbr_cas::KeyInput; absolute paths outside the worktree \
                 root cannot be keyed (§5.2)",
                detail.clone(),
            ),
            CompileError::SourceUnsupported { path } => (
                codes::SOURCE_UNSUPPORTED,
                format!("source file type is unsupported: {path}"),
                "phase 1 compiles .swift via swiftc and .c/.cc/.cpp/.m/.mm via clang; other \
                 file types are rejected with this diagnostic, never silently skipped (§1 \
                 non-goals)",
                path.clone(),
            ),
            CompileError::SettingUnresolved { setting, detail } => (
                codes::SETTING_UNRESOLVED,
                format!("build setting failed to expand: {setting}"),
                "fix the macro reference in the setting; the settings stack must expand before \
                 argv synthesis (HM-19)",
                format!("{setting}: {detail}"),
            ),
            CompileError::SwiftSettingInvalid { setting, value } => (
                codes::SWIFT_SETTING_INVALID,
                format!("swift build setting carries an unknown value: {setting}={value}"),
                "set the swift setting to a documented value (swift-version 4/4.2/5/6; \
                 strict-concurrency minimal/targeted/complete; optimization -Onone/-O/-Osize/\
                 -Ounchecked; compilation mode wholemodule/incremental/singlefile) — unknown \
                 values are rejected, never silently skipped (§1 non-goals; HM-25)",
                format!("{setting}={value}"),
            ),
            CompileError::ModuleProductInvalid { detail } => (
                codes::MODULE_PRODUCT_INVALID,
                format!("module product bundle is invalid: {detail}"),
                "the CAS payload of a module compile is the encoding v1 bundle (entry count, \
                 then sorted path/content pairs); re-run the action to regenerate it and \
                 investigate the cache for poisoning (HM-25)",
                detail.clone(),
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-compile")
            .with_context("detail", detail)
    }
}

/// Convenience alias for `hbr-compile` results.
pub type CompileResult<T> = Result<T, CompileError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                CompileError::SourceUnreadable {
                    path: "src/a.c".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0601",
            ),
            (
                CompileError::DepfileInvalid {
                    detail: "no rule".to_owned(),
                },
                "HBR-0602",
            ),
            (
                CompileError::DepPathOutside {
                    path: "/etc/passwd".to_owned(),
                },
                "HBR-0603",
            ),
            (
                CompileError::ScanOutputInvalid {
                    detail: "no modules".to_owned(),
                },
                "HBR-0604",
            ),
            (
                CompileError::ScanCycle {
                    cycle: "a -> b -> a".to_owned(),
                },
                "HBR-0605",
            ),
            (
                CompileError::ToolFailed {
                    detail: "clang exited 1".to_owned(),
                },
                "HBR-0606",
            ),
            (
                CompileError::OutputInvalid {
                    path: "build/a.o".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0607",
            ),
            (
                CompileError::KeyInvalid {
                    detail: "absolute path".to_owned(),
                },
                "HBR-0608",
            ),
            (
                CompileError::SourceUnsupported {
                    path: "r.storyboard".to_owned(),
                },
                "HBR-0609",
            ),
            (
                CompileError::SettingUnresolved {
                    setting: "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                    detail: "cycle".to_owned(),
                },
                "HBR-0610",
            ),
            (
                CompileError::SwiftSettingInvalid {
                    setting: "SWIFT_VERSION".to_owned(),
                    value: "3.0".to_owned(),
                },
                "HBR-0612",
            ),
            (
                CompileError::ModuleProductInvalid {
                    detail: "truncated".to_owned(),
                },
                "HBR-0613",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
    }
}
