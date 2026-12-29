//! The settings-to-flags catalog (HM-45): the data-driven table mapping
//! build settings onto compiler argv, with loud handling of anything
//! unmapped.
//!
//! The catalog is ONE table ([`FLAGS_TABLE`]): every row names a build
//! setting, the [`CompilerFamily`] it applies to and the [`FlagRule`] that
//! maps its value. The REAL argv syntheses ([`crate::swift_compile_argv`]
//! and [`crate::clang_compile_argv`]) lower their settings through this
//! module — the table is the mapping, not a mirror of one. Values outside
//! a setting's documented set fail closed with `HBR-0620` (§1 non-goals:
//! never silently skip); settings known to affect compilation but not yet
//! mapped ([`KNOWN_UNMAPPED`], plus warning-family settings outside the
//! table) produce the not-supported notice `HBR-0621` naming the setting
//! (A2), never a silent drop.
//!
//! LTO is a decision, not a flag: `LLVM_LTO` parses into
//! [`LtoDecision`], and the peregrine link backend refuses it with
//! `HBR-0622` citing the upstream gap — peregrine rejects LTO today
//! (HM-45 scope; the gap register rides `hbr-link`, ADR-0013). Sanitizer
//! builds plan runtime-library embed actions ([`Sanitizer`],
//! [`sanitizer_runtime_path`], [`crate::SanitizerEmbedAction`]): the
//! runtime dylib resolves deterministically through the toolchain's clang
//! resource directory (`usr/lib/clang/<ver>/lib/darwin`, the newest
//! version wins) and the planned action embeds it beside the product
//! (A4).
//!
//! FENCE (HM-45): no test execution (HM-91); the flags table carries no
//! link or bundle settings (the link stage owns `OTHER_LDFLAGS` shapes).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{CompileError, CompileResult};

/// The compiler families the catalog maps settings for. One setting can
/// carry rows for both families (the family's synthesis consumes only its
/// own rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompilerFamily {
    /// The swiftc synthesis.
    Swift,
    /// The clang synthesis (C, C++, Objective-C and Objective-C++).
    Clang,
}

/// The link backend the plan selected (`[link].backend`, §7). The
/// catalog's LTO decision consumes it; the compile side refuses LTO for
/// backends that lack support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBackend {
    /// §5.5 policy: peregrine when its probe is green, ld64 otherwise.
    /// The compile side cannot see the probe outcome, so LTO under
    /// `auto` refuses (fail closed — a silent ld64 fallback would link a
    /// non-LTO binary, and a peregrine link would fail closed later with
    /// no remediation context).
    Auto,
    /// Apple ld64 (supports LTO through libLTO).
    Ld64,
    /// Peregrine only (§5.5 A1: probe failure fails closed, never a
    /// fallback).
    Peregrine,
}

impl LinkBackend {
    /// The canonical §7 name (`auto | peregrine | ld64`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            LinkBackend::Auto => "auto",
            LinkBackend::Ld64 => "ld64",
            LinkBackend::Peregrine => "peregrine",
        }
    }
}

/// One sanitizer (`ENABLE_*_SANITIZER` settings). The compile argv rides
/// `-fsanitize=` (clang) / `-sanitize=` (swiftc); the product needs the
/// matching compiler-rt runtime library embedded beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sanitizer {
    /// `AddressSanitizer` (`ENABLE_ADDRESS_SANITIZER`).
    Address,
    /// `ThreadSanitizer` (`ENABLE_THREAD_SANITIZER`).
    Thread,
    /// `UndefinedBehaviorSanitizer`
    /// (`ENABLE_UNDEFINED_BEHAVIOR_SANITIZER`).
    Undefined,
}

impl Sanitizer {
    /// The sanitizer name inside the tool flag (`-fsanitize=<flag>`).
    #[must_use]
    pub const fn flag(self) -> &'static str {
        match self {
            Sanitizer::Address => "address",
            Sanitizer::Thread => "thread",
            Sanitizer::Undefined => "undefined",
        }
    }

    /// The compiler-rt runtime dylib the product embeds (macOS names).
    #[must_use]
    pub const fn runtime_library(self) -> &'static str {
        match self {
            Sanitizer::Address => "libclang_rt.asan_osx_dynamic.dylib",
            Sanitizer::Thread => "libclang_rt.tsan_osx_dynamic.dylib",
            Sanitizer::Undefined => "libclang_rt.ubsan_osx_dynamic.dylib",
        }
    }

    /// The `ENABLE_*_SANITIZER` setting that requests this sanitizer.
    #[must_use]
    pub const fn setting(self) -> &'static str {
        match self {
            Sanitizer::Address => "ENABLE_ADDRESS_SANITIZER",
            Sanitizer::Thread => "ENABLE_THREAD_SANITIZER",
            Sanitizer::Undefined => "ENABLE_UNDEFINED_BEHAVIOR_SANITIZER",
        }
    }
}

/// The mapping rule one table row applies to its setting's value. The
/// rules are the single source of the value→argv mapping: both syntheses
/// dispatch over them, and every rule's accepted value set is the
/// documented Xcode set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagRule {
    /// Optimization level: `SWIFT_OPTIMIZATION_LEVEL`
    /// (`-Onone|-O|-Osize|-Ounchecked`) and `GCC_OPTIMIZATION_LEVEL`
    /// (`0|1|2|3|s` → `-O<level>`).
    Optimization,
    /// Driver mode policy (swift): `SWIFT_COMPILATION_MODE`
    /// (`wholemodule` → `-wmo`, `incremental` → `-enable-batch-mode`,
    /// `singlefile` → no flag); absent, the optimization level derives it
    /// (HM-25 scope).
    CompilationMode,
    /// Language mode (swift): `SWIFT_VERSION` normalized to the
    /// documented `-swift-version` values (HM-25).
    LanguageMode,
    /// Strict concurrency (swift): `SWIFT_STRICT_CONCURRENCY`
    /// (`minimal|targeted|complete`); absent, language mode 6 defaults
    /// `complete` (HM-25).
    StrictConcurrency,
    /// Debug symbols (clang): `GCC_GENERATE_DEBUGGING_SYMBOLS=YES` → `-g`.
    DebugSymbols,
    /// Debug information format (both): `DEBUG_INFORMATION_FORMAT`
    /// (`dwarf|dwarf-with-dsym` → `-g`, swift `none` → `-gnone`, clang
    /// `none` → no flag; the dSYM itself is a later phase's product).
    DebugInfoFormat,
    /// Testability (swift): `ENABLE_TESTABILITY=YES` → `-enable-testing`.
    Testability,
    /// Active compilation conditions (swift):
    /// `SWIFT_ACTIVE_COMPILATION_CONDITIONS` → one `-D<condition>` per
    /// token.
    ActiveConditions,
    /// One warning family (clang): the row's setting maps to the warning
    /// flag carried by the rule through Xcode's warning-level encoding
    /// (case-insensitive) — `NO` → `-Wno-<flag>`, `YES`/`YES_WARNING` →
    /// `-W<flag>`, `YES_ERROR` → `-Werror=<flag>`, `YES_AGGRESSIVE` →
    /// `-W<flag>-aggressive`.
    Warning(&'static str),
    /// Warnings as errors (clang): `GCC_TREAT_WARNINGS_AS_ERRORS=YES` →
    /// `-Werror`.
    WarningsAsErrors,
    /// Code coverage (both): `ENABLE_CODE_COVERAGE=YES` → clang
    /// `-fprofile-instr-generate -fcoverage-mapping`, swift
    /// `-profile-generate -profile-coverage-mapping`.
    Coverage,
    /// Sanitizers (both): the `ENABLE_*_SANITIZER=YES` settings → the
    /// per-sanitizer flags, in [`Sanitizer`] order.
    Sanitizers,
    /// LTO (clang argv side): `LLVM_LTO` (`YES` → `-flto`, `YES_THIN` →
    /// `-flto=thin`) — only the ld64 backend proceeds; the decision API
    /// ([`lto_decision`]) is the refusal seam.
    Lto,
    /// Objective-C ARC (clang): `CLANG_ENABLE_OBJC_ARC=YES` →
    /// `-fobjc-arc`.
    ObjcArc,
    /// C++ standard library (clang): `CLANG_CXX_LIBRARY=libc++` →
    /// `-stdlib=libc++`.
    CxxLibrary,
    /// Clang modules (clang): `CLANG_ENABLE_MODULES=YES` → `-fmodules`
    /// (HM-24; the explicit-module build is HM-42's separate seam).
    Modules,
    /// Index store (swift): `COMPILER_INDEX_STORE_ENABLE=YES` →
    /// `-index-store-path` (HM-25; the path rides the module's build
    /// directory).
    IndexStore,
    /// C language standard (clang, C family only): `C_LANGUAGE_STANDARD`
    /// → `-std=<standard>`.
    CStandard,
    /// C++ language standard (clang, C++ family only):
    /// `CLANG_CXX_LANGUAGE_STANDARD` → `-std=<standard>`.
    CxxStandard,
}

/// One flags-table row: a build setting, the family it applies to and the
/// rule mapping its value. The table is the catalog of record (A1); the
/// syntheses iterate it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagEntry {
    /// The build setting name (`GCC_OPTIMIZATION_LEVEL`).
    pub setting: &'static str,
    /// The compiler family the row feeds.
    pub family: CompilerFamily,
    /// The mapping rule.
    pub rule: FlagRule,
}

/// The flags table, in row order (the order the catalog block emits argv).
/// Every row has an Xcode-oracle fixture pin (`tests/hm45_pins.rs`); the
/// table can only grow through a milestone and its fixture.
pub const FLAGS_TABLE: &[FlagEntry] = &[
    // -- swift family (the HM-25 mappings, cataloged here since HM-45) --
    FlagEntry {
        setting: "SWIFT_VERSION",
        family: CompilerFamily::Swift,
        rule: FlagRule::LanguageMode,
    },
    FlagEntry {
        setting: "SWIFT_STRICT_CONCURRENCY",
        family: CompilerFamily::Swift,
        rule: FlagRule::StrictConcurrency,
    },
    FlagEntry {
        setting: "SWIFT_OPTIMIZATION_LEVEL",
        family: CompilerFamily::Swift,
        rule: FlagRule::Optimization,
    },
    FlagEntry {
        setting: "SWIFT_COMPILATION_MODE",
        family: CompilerFamily::Swift,
        rule: FlagRule::CompilationMode,
    },
    FlagEntry {
        setting: "DEBUG_INFORMATION_FORMAT",
        family: CompilerFamily::Swift,
        rule: FlagRule::DebugInfoFormat,
    },
    FlagEntry {
        setting: "ENABLE_TESTABILITY",
        family: CompilerFamily::Swift,
        rule: FlagRule::Testability,
    },
    FlagEntry {
        setting: "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
        family: CompilerFamily::Swift,
        rule: FlagRule::ActiveConditions,
    },
    FlagEntry {
        setting: "ENABLE_CODE_COVERAGE",
        family: CompilerFamily::Swift,
        rule: FlagRule::Coverage,
    },
    FlagEntry {
        setting: "ENABLE_ADDRESS_SANITIZER",
        family: CompilerFamily::Swift,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "ENABLE_THREAD_SANITIZER",
        family: CompilerFamily::Swift,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "ENABLE_UNDEFINED_BEHAVIOR_SANITIZER",
        family: CompilerFamily::Swift,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "COMPILER_INDEX_STORE_ENABLE",
        family: CompilerFamily::Swift,
        rule: FlagRule::IndexStore,
    },
    // -- clang family --
    FlagEntry {
        setting: "C_LANGUAGE_STANDARD",
        family: CompilerFamily::Clang,
        rule: FlagRule::CStandard,
    },
    FlagEntry {
        setting: "CLANG_CXX_LANGUAGE_STANDARD",
        family: CompilerFamily::Clang,
        rule: FlagRule::CxxStandard,
    },
    FlagEntry {
        setting: "CLANG_ENABLE_MODULES",
        family: CompilerFamily::Clang,
        rule: FlagRule::Modules,
    },
    FlagEntry {
        setting: "GCC_OPTIMIZATION_LEVEL",
        family: CompilerFamily::Clang,
        rule: FlagRule::Optimization,
    },
    FlagEntry {
        setting: "GCC_GENERATE_DEBUGGING_SYMBOLS",
        family: CompilerFamily::Clang,
        rule: FlagRule::DebugSymbols,
    },
    FlagEntry {
        setting: "DEBUG_INFORMATION_FORMAT",
        family: CompilerFamily::Clang,
        rule: FlagRule::DebugInfoFormat,
    },
    FlagEntry {
        setting: "GCC_TREAT_WARNINGS_AS_ERRORS",
        family: CompilerFamily::Clang,
        rule: FlagRule::WarningsAsErrors,
    },
    FlagEntry {
        setting: "GCC_WARN_UNUSED_VARIABLE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("unused-variable"),
    },
    FlagEntry {
        setting: "GCC_WARN_UNUSED_VALUE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("unused-value"),
    },
    FlagEntry {
        setting: "GCC_WARN_UNUSED_FUNCTION",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("unused-function"),
    },
    FlagEntry {
        setting: "GCC_WARN_UNUSED_LABEL",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("unused-label"),
    },
    FlagEntry {
        setting: "GCC_WARN_ABOUT_MISSING_PROTOTYPES",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("missing-prototypes"),
    },
    FlagEntry {
        setting: "GCC_WARN_ABOUT_RETURN_TYPE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("return-type"),
    },
    FlagEntry {
        setting: "GCC_WARN_ABOUT_DEPRECATED_FUNCTIONS",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("deprecated-declarations"),
    },
    FlagEntry {
        setting: "GCC_WARN_ABOUT_MISSING_FIELD_INITIALIZERS",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("missing-field-initializers"),
    },
    FlagEntry {
        setting: "GCC_WARN_UNDECLARED_SELECTOR",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("undeclared-selector"),
    },
    FlagEntry {
        setting: "GCC_WARN_SIGN_COMPARE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("sign-compare"),
    },
    FlagEntry {
        setting: "GCC_WARN_64_TO_32_BIT_CONVERSION",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("shorten-64-to-32"),
    },
    FlagEntry {
        setting: "CLANG_WARN_BOOL_CONVERSION",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("bool-conversion"),
    },
    FlagEntry {
        setting: "CLANG_WARN_ENUM_CONVERSION",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("enum-conversion"),
    },
    FlagEntry {
        setting: "CLANG_WARN_INT_CONVERSION",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("int-conversion"),
    },
    FlagEntry {
        setting: "CLANG_WARN_UNREACHABLE_CODE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Warning("unreachable-code"),
    },
    FlagEntry {
        setting: "CLANG_ENABLE_OBJC_ARC",
        family: CompilerFamily::Clang,
        rule: FlagRule::ObjcArc,
    },
    FlagEntry {
        setting: "CLANG_CXX_LIBRARY",
        family: CompilerFamily::Clang,
        rule: FlagRule::CxxLibrary,
    },
    FlagEntry {
        setting: "ENABLE_CODE_COVERAGE",
        family: CompilerFamily::Clang,
        rule: FlagRule::Coverage,
    },
    FlagEntry {
        setting: "ENABLE_ADDRESS_SANITIZER",
        family: CompilerFamily::Clang,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "ENABLE_THREAD_SANITIZER",
        family: CompilerFamily::Clang,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "ENABLE_UNDEFINED_BEHAVIOR_SANITIZER",
        family: CompilerFamily::Clang,
        rule: FlagRule::Sanitizers,
    },
    FlagEntry {
        setting: "LLVM_LTO",
        family: CompilerFamily::Clang,
        rule: FlagRule::Lto,
    },
];

/// The settings known to affect compilation but not yet mapped (A2): real
/// Xcode build settings the synthesis refuses to guess at. A project that
/// defines one gets the not-supported notice naming it — never a silent
/// drop and never an invented flag.
pub const KNOWN_UNMAPPED: &[&str] = &[
    "GCC_DYNAMIC_NO_PIC",
    "GCC_UNROLL_LOOPS",
    "GCC_STRICT_ALIASING",
    "GCC_ENABLE_CPP_EXCEPTIONS",
    "GCC_ENABLE_CPP_RTTI",
    "GCC_SYMBOLS_PRIVATE_EXTERN",
    "GCC_INLINES_ARE_PRIVATE_EXTERN",
    "GCC_PREPROCESSOR_DEFINITIONS_NOT_USED_IN_PRECOMPS",
    "SWIFT_DISABLE_SAFETY_CHECKS",
];

/// The plumbing settings the syntheses map outside the catalog (defines,
/// search paths, verbatim flag groups, header emission, deployment): they
/// are path/list plumbing, not compile-behavior mappings, so the notice
/// scan never warns about them.
pub const PLUMBING_SETTINGS: &[&str] = &[
    "GCC_PREPROCESSOR_DEFINITIONS",
    "HEADER_SEARCH_PATHS",
    "FRAMEWORK_SEARCH_PATHS",
    "OTHER_CFLAGS",
    "OTHER_CPLUSPLUSFLAGS",
    "OTHER_SWIFT_FLAGS",
    "GCC_PREFIX_HEADER",
    "MACOSX_DEPLOYMENT_TARGET",
    "SWIFT_OBJC_INTERFACE_HEADER_NAME",
    "SWIFT_OBJC_BRIDGING_HEADER",
    "SWIFT_OBJC_INTEROP_MODE",
    "ENABLE_TESTING_SEARCH_PATHS",
    "SWIFTPM_RESOURCE_ACCESSOR_HEADER",
];

/// The not-supported notice (A2): a setting that affects compilation but
/// has no flags-table mapping. Warnings never fail the build; they ride
/// [`crate::TargetCompilePlan::notices`] and the doctor's
/// `--settings-coverage` report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingNotice {
    /// The unmapped setting name.
    pub setting: String,
}

impl SettingNotice {
    /// The registered not-supported diagnostic (`HBR-0621`).
    #[must_use]
    pub fn diagnostic(&self) -> hbr_diag::Diagnostic {
        hbr_diag::Diagnostic::new(
            hbr_diag::Code::new(crate::error::codes::SETTING_NOT_SUPPORTED),
            format!(
                "build setting affects compilation but has no mapping: {}",
                self.setting
            ),
            "move the setting's flags into OTHER_CFLAGS / OTHER_SWIFT_FLAGS, or drop it; \
             the flags table maps settings per the Xcode oracle and never guesses"
                .to_owned(),
        )
        .with_context("origin", "hbr-compile")
        .with_context("setting", self.setting.clone())
    }
}

/// Classifies one setting NAME: `Some` when the setting is known to affect
/// compilation but has no mapping (the A2 notice), `None` when it is
/// mapped, plumbing or not compile-affecting.
#[must_use]
pub fn classify_setting(setting: &str) -> Option<SettingNotice> {
    if FLAGS_TABLE.iter().any(|entry| entry.setting == setting)
        || PLUMBING_SETTINGS.contains(&setting)
    {
        return None;
    }
    if KNOWN_UNMAPPED.contains(&setting)
        || setting.starts_with("GCC_WARN_")
        || setting.starts_with("CLANG_WARN_")
    {
        return Some(SettingNotice {
            setting: setting.to_owned(),
        });
    }
    None
}

/// Scans the defined settings for the not-supported notices (A2): every
/// key the caller passes classifies through [`classify_setting`]. The
/// caller passes the defined keys (the stack's layer union); settings the
/// project never defines produce nothing.
#[must_use]
pub fn settings_notices(settings: &BTreeMap<String, String>) -> Vec<SettingNotice> {
    settings
        .keys()
        .filter_map(|name| classify_setting(name))
        .collect()
}

/// The LTO decision for one settings map and link backend (A3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LtoDecision {
    /// The backend supports LTO; the clang synthesis carries the flags.
    Proceed {
        /// The clang argv fragments (`-flto` / `-flto=thin`); empty when
        /// no LTO level was requested.
        clang_flags: Vec<String>,
    },
    /// The backend lacks LTO support: the typed refusal citing the
    /// upstream gap (peregrine rejects LTO today).
    Refuse {
        /// The refusing backend.
        backend: LinkBackend,
        /// The refusal detail naming the upstream gap.
        detail: String,
    },
}

/// The documented `LLVM_LTO` values and their clang flags.
fn lto_flags(value: &str) -> Option<&'static str> {
    match value {
        "YES" => Some("-flto"),
        "YES_THIN" => Some("-flto=thin"),
        _ => None,
    }
}

/// Decides LTO for one settings map and link backend (A3): `LLVM_LTO`
/// values outside `YES|YES_THIN|NO` fail closed with `HBR-0620`; a
/// requested LTO level under peregrine (or the `auto` policy, whose
/// backend the compile side cannot see) refuses with `HBR-0622` citing
/// the upstream gap.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] for an unknown `LLVM_LTO` value.
pub fn lto_decision(
    settings: &BTreeMap<String, String>,
    backend: LinkBackend,
) -> CompileResult<LtoDecision> {
    let Some(value) = settings.get("LLVM_LTO") else {
        return Ok(LtoDecision::Proceed {
            clang_flags: Vec::new(),
        });
    };
    if value == "NO" {
        return Ok(LtoDecision::Proceed {
            clang_flags: Vec::new(),
        });
    }
    let Some(flag) = lto_flags(value) else {
        return Err(CompileError::SettingValueInvalid {
            setting: "LLVM_LTO".to_owned(),
            value: value.clone(),
        });
    };
    if backend == LinkBackend::Ld64 {
        return Ok(LtoDecision::Proceed {
            clang_flags: vec![flag.to_owned()],
        });
    }
    Ok(LtoDecision::Refuse {
        backend,
        detail: format!(
            "the {} backend rejects LTO today (the peregrine upstream gap; \
             select link.backend = \"ld64\" to link with LTO)",
            backend.as_str()
        ),
    })
}

/// The sanitizers the settings request, in [`Sanitizer`] order. A setting
/// value outside `YES|NO` fails closed.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] for an unknown sanitizer setting
/// value.
pub fn sanitizers_requested(settings: &BTreeMap<String, String>) -> CompileResult<Vec<Sanitizer>> {
    let mut out = Vec::new();
    for sanitizer in [Sanitizer::Address, Sanitizer::Thread, Sanitizer::Undefined] {
        match settings.get(sanitizer.setting()) {
            Some(value) if value == "YES" => out.push(sanitizer),
            Some(value) if value == "NO" => {}
            Some(value) => {
                return Err(CompileError::SettingValueInvalid {
                    setting: sanitizer.setting().to_owned(),
                    value: value.clone(),
                });
            }
            None => {}
        }
    }
    Ok(out)
}

/// Resolves the clang resource directory of a toolchain layout:
/// `usr/lib/clang/<version>` with the lexically-greatest version winning
/// (deterministic; the toolchain ships one current resource tree per
/// Xcode).
///
/// # Errors
///
/// [`CompileError::SanitizerRuntimeUnresolved`] when the toolchain
/// carries no clang resource directory.
pub fn clang_resource_dir(toolchain_dir: &Path) -> CompileResult<PathBuf> {
    let roots = toolchain_dir.join("usr/lib/clang");
    let mut versions = Vec::new();
    let entries =
        std::fs::read_dir(&roots).map_err(|error| CompileError::SanitizerRuntimeUnresolved {
            detail: format!("the toolchain carries no clang resource dir: {error}"),
        })?;
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            versions.push(entry.file_name());
        }
    }
    versions.sort();
    let newest = versions
        .pop()
        .ok_or_else(|| CompileError::SanitizerRuntimeUnresolved {
            detail: "the toolchain's usr/lib/clang carries no version directory".to_owned(),
        })?;
    let version = newest.to_string_lossy().to_string();
    Ok(roots.join(version).join("lib/darwin"))
}

/// Resolves the sanitizer runtime dylib inside the toolchain's clang
/// resource directory (A4): the deterministic
/// `usr/lib/clang/<ver>/lib/darwin/<library>` path, newest version wins.
///
/// # Errors
///
/// [`CompileError::SanitizerRuntimeUnresolved`] when the resource
/// directory or the runtime library is missing.
pub fn sanitizer_runtime_path(
    toolchain_dir: &Path,
    sanitizer: Sanitizer,
) -> CompileResult<PathBuf> {
    let darwin = clang_resource_dir(toolchain_dir)?;
    let path = darwin.join(sanitizer.runtime_library());
    if !path.is_file() {
        return Err(CompileError::SanitizerRuntimeUnresolved {
            detail: format!(
                "{} is missing from the toolchain's clang resource dir",
                sanitizer.runtime_library()
            ),
        });
    }
    Ok(path)
}

/// Xcode's warning-level value encoding for the warning-family
/// `Enumeration` settings (`Clang.xcspec`: `Values` = `YES`, `NO`,
/// `YES_ERROR`, and the aggressive form `YES_AGGRESSIVE` where the spec
/// declares it; `YES_WARNING` is the documented warning alias). Xcode's
/// setting evaluation compares these values case-insensitively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WarningLevel {
    /// `NO` — suppress the warning.
    No,
    /// `YES` / `YES_WARNING` — enable the warning.
    Yes,
    /// `YES_ERROR` — promote the warning to an error.
    Error,
    /// `YES_AGGRESSIVE` — the spec's aggressive warning form.
    Aggressive,
}

/// The general xcodebuild warning-level value table: every spelling the
/// warning-family enumeration settings accept, compared
/// case-insensitively; unknown spellings fail closed.
fn warning_level(setting: &str, value: &str) -> CompileResult<WarningLevel> {
    match value.to_ascii_uppercase().as_str() {
        "NO" => Ok(WarningLevel::No),
        "YES" | "YES_WARNING" => Ok(WarningLevel::Yes),
        "YES_ERROR" => Ok(WarningLevel::Error),
        "YES_AGGRESSIVE" => Ok(WarningLevel::Aggressive),
        _ => Err(CompileError::SettingValueInvalid {
            setting: setting.to_owned(),
            value: value.to_owned(),
        }),
    }
}

/// Whether the Clang.xcspec warning row for `flag` declares the
/// `YES_ERROR` enum arm. Boolean warning settings accept only YES/NO.
fn warning_supports_error(flag: &str) -> bool {
    matches!(
        flag,
        "return-type"
            | "shorten-64-to-32"
            | "bool-conversion"
            | "enum-conversion"
            | "int-conversion"
    )
}

/// Whether the Clang.xcspec warning row for `flag` declares the
/// `YES_AGGRESSIVE` enum arm (only `CLANG_WARN_UNREACHABLE_CODE` does).
fn warning_supports_aggressive(flag: &str) -> bool {
    flag == "unreachable-code"
}

/// `YES`/`NO` flag validation: the two-state settings accept these two
/// spellings, compared case-insensitively like xcodebuild's setting
/// evaluation.
fn yes_no(setting: &str, value: &str) -> CompileResult<bool> {
    match value.to_ascii_uppercase().as_str() {
        "YES" => Ok(true),
        "NO" => Ok(false),
        _ => Err(CompileError::SettingValueInvalid {
            setting: setting.to_owned(),
            value: value.to_owned(),
        }),
    }
}

/// Emits one clang-family table row's argv fragments for the setting's
/// value. `language` is the clang `-x` language (the C++-family rules
/// branch on it); `backend` feeds the LTO row.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] for values outside the
/// documented set; [`CompileError::LtoBackendUnsupported`] when the
/// backend refuses the requested LTO level.
pub(crate) fn clang_row_argv(
    entry: &FlagEntry,
    value: &str,
    language: &str,
    backend: LinkBackend,
) -> CompileResult<Vec<String>> {
    // The swift-only rules never emit through the clang dispatch (the
    // syntheses iterate only their family's rows; the arms exist so the
    // rule dispatch stays total).
    if matches!(
        entry.rule,
        FlagRule::Testability
            | FlagRule::ActiveConditions
            | FlagRule::CompilationMode
            | FlagRule::LanguageMode
            | FlagRule::StrictConcurrency
            | FlagRule::IndexStore
    ) {
        return Ok(Vec::new());
    }
    match entry.rule {
        FlagRule::CStandard => {
            if matches!(language, "c" | "objective-c") {
                Ok(vec![format!("-std={value}")])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::CxxStandard => {
            if matches!(language, "c++" | "objective-c++") {
                Ok(vec![format!("-std={value}")])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::Modules => {
            if yes_no(entry.setting, value)? {
                Ok(vec!["-fmodules".to_owned()])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::Optimization => match value {
            "0" | "1" | "2" | "3" | "s" => Ok(vec![format!("-O{value}")]),
            other => Err(CompileError::SettingValueInvalid {
                setting: entry.setting.to_owned(),
                value: other.to_owned(),
            }),
        },
        FlagRule::DebugSymbols => {
            if yes_no(entry.setting, value)? {
                Ok(vec!["-g".to_owned()])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::DebugInfoFormat => match value {
            "dwarf" | "dwarf-with-dsym" => Ok(vec!["-g".to_owned()]),
            "none" => Ok(Vec::new()),
            other => Err(CompileError::SettingValueInvalid {
                setting: entry.setting.to_owned(),
                value: other.to_owned(),
            }),
        },
        FlagRule::Warning(flag) => match warning_level(entry.setting, value)? {
            WarningLevel::No => Ok(vec![format!("-Wno-{flag}")]),
            WarningLevel::Yes => Ok(vec![format!("-W{flag}")]),
            WarningLevel::Error if warning_supports_error(flag) => {
                Ok(vec![format!("-Werror={flag}")])
            }
            WarningLevel::Aggressive if warning_supports_aggressive(flag) => {
                Ok(vec![format!("-W{flag}-aggressive")])
            }
            WarningLevel::Error | WarningLevel::Aggressive => {
                Err(CompileError::SettingValueInvalid {
                    setting: entry.setting.to_owned(),
                    value: value.to_owned(),
                })
            }
        },
        FlagRule::WarningsAsErrors => {
            if yes_no(entry.setting, value)? {
                Ok(vec!["-Werror".to_owned()])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::ObjcArc => {
            if yes_no(entry.setting, value)? {
                Ok(vec!["-fobjc-arc".to_owned()])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::CxxLibrary => match value {
            "libc++" => Ok(vec!["-stdlib=libc++".to_owned()]),
            "libstdc++" => Ok(vec!["-stdlib=libstdc++".to_owned()]),
            other => Err(CompileError::SettingValueInvalid {
                setting: entry.setting.to_owned(),
                value: other.to_owned(),
            }),
        },
        FlagRule::Coverage | FlagRule::Sanitizers | FlagRule::Lto => {
            clang_policy_argv(entry, value, backend)
        }
        FlagRule::Testability
        | FlagRule::ActiveConditions
        | FlagRule::CompilationMode
        | FlagRule::LanguageMode
        | FlagRule::StrictConcurrency
        | FlagRule::IndexStore => Ok(Vec::new()),
    }
}

/// The clang policy rows (coverage, sanitizers, LTO): the multi-fragment
/// mappings the [`clang_row_argv`] dispatch delegates to.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] /
/// [`CompileError::LtoBackendUnsupported`] as for the parent dispatch.
fn clang_policy_argv(
    entry: &FlagEntry,
    value: &str,
    backend: LinkBackend,
) -> CompileResult<Vec<String>> {
    match entry.rule {
        FlagRule::Coverage => {
            if yes_no(entry.setting, value)? {
                Ok(vec![
                    "-fprofile-instr-generate".to_owned(),
                    "-fcoverage-mapping".to_owned(),
                ])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::Sanitizers => {
            let requested = sanitizers_requested_of(entry.setting, value)?;
            Ok(requested
                .into_iter()
                .map(|sanitizer| format!("-fsanitize={}", sanitizer.flag()))
                .collect())
        }
        FlagRule::Lto => match lto_decision(
            &BTreeMap::from([("LLVM_LTO".to_owned(), value.to_owned())]),
            backend,
        )? {
            LtoDecision::Proceed { clang_flags } => Ok(clang_flags),
            LtoDecision::Refuse { backend, detail } => Err(CompileError::LtoBackendUnsupported {
                backend: backend.as_str().to_owned(),
                detail,
            }),
        },
        _ => Ok(Vec::new()),
    }
}

/// The one-sanitizer `YES` validation for the row value (the three
/// sanitizer settings share the [`Sanitizers`] rule; each row sees its
/// own setting's value).
fn sanitizers_requested_of(setting: &str, value: &str) -> CompileResult<Vec<Sanitizer>> {
    let sanitizer = [Sanitizer::Address, Sanitizer::Thread, Sanitizer::Undefined]
        .into_iter()
        .find(|sanitizer| sanitizer.setting() == setting);
    let Some(sanitizer) = sanitizer else {
        return Ok(Vec::new());
    };
    match value {
        "YES" => Ok(vec![sanitizer]),
        "NO" => Ok(Vec::new()),
        other => Err(CompileError::SettingValueInvalid {
            setting: setting.to_owned(),
            value: other.to_owned(),
        }),
    }
}

/// Emits one swift-family table row's argv fragments. `module_name` feeds
/// the index-store path (the row emits the full flag + path pair). The
/// derived-default rows (language mode, strict concurrency, optimization,
/// compilation mode) emit nothing here — [`swift_catalog_flags`] emits
/// them directly, in their documented positions.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] for values outside the
/// documented set.
pub(crate) fn swift_row_argv(
    entry: &FlagEntry,
    value: &str,
    module_name: &str,
) -> CompileResult<Vec<String>> {
    match entry.rule {
        FlagRule::LanguageMode
        | FlagRule::StrictConcurrency
        | FlagRule::CompilationMode
        | FlagRule::Optimization => {
            // The four derived-default rules emit through
            // [`swift_catalog_flags`] (the mode-6 concurrency default and
            // the optimization-derived driver mode are cross-setting).
            Ok(Vec::new())
        }
        FlagRule::DebugInfoFormat => match value {
            "dwarf" | "dwarf-with-dsym" => Ok(vec!["-g".to_owned()]),
            "none" => Ok(vec!["-gnone".to_owned()]),
            other => Err(CompileError::SettingValueInvalid {
                setting: entry.setting.to_owned(),
                value: other.to_owned(),
            }),
        },
        FlagRule::Testability => {
            if yes_no(entry.setting, value)? {
                Ok(vec!["-enable-testing".to_owned()])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::ActiveConditions => Ok(crate::clang::words(Some(&value.to_owned()))
            .into_iter()
            .map(|condition| format!("-D{condition}"))
            .collect()),
        FlagRule::Coverage => {
            if yes_no(entry.setting, value)? {
                Ok(vec![
                    "-profile-generate".to_owned(),
                    "-profile-coverage-mapping".to_owned(),
                ])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::Sanitizers => {
            let requested = sanitizers_requested_of(entry.setting, value)?;
            Ok(requested
                .into_iter()
                .map(|sanitizer| format!("-sanitize={}", sanitizer.flag()))
                .collect())
        }
        FlagRule::IndexStore => {
            if yes_no(entry.setting, value)? {
                Ok(vec![
                    "-index-store-path".to_owned(),
                    format!("build/{module_name}/index/store"),
                ])
            } else {
                Ok(Vec::new())
            }
        }
        FlagRule::CStandard
        | FlagRule::CxxStandard
        | FlagRule::Modules
        | FlagRule::DebugSymbols
        | FlagRule::Warning(_)
        | FlagRule::WarningsAsErrors
        | FlagRule::ObjcArc
        | FlagRule::CxxLibrary
        | FlagRule::Lto => Ok(Vec::new()),
    }
}

/// The swift catalog block: the table-driven argv for the swift family's
/// settings — the derived defaults first (`-swift-version`,
/// `-strict-concurrency=` with the mode-6 default, the optimization level,
/// the optimization-derived driver mode), then the generic rows in table
/// order (debug information, testability, active conditions, coverage,
/// sanitizers, index store). The synthesis splices this block after the
/// module identity and before `-target`.
///
/// # Errors
///
/// [`CompileError::SwiftSettingInvalid`] /
/// [`CompileError::SettingValueInvalid`] for values outside the
/// documented sets.
pub(crate) fn swift_catalog_flags(
    settings: &BTreeMap<String, String>,
    module_name: &str,
) -> CompileResult<Vec<String>> {
    let mode = crate::swift::language_mode(settings)?;
    let mut argv = vec!["-swift-version".to_owned(), mode.clone()];
    let strict = crate::swift::strict_concurrency(settings, &mode)?;
    if let Some(level) = strict {
        argv.push(format!("-strict-concurrency={level}"));
    }
    let optimization = crate::swift::optimization(settings)?;
    if let Some(level) = optimization {
        argv.push(level.clone());
    }
    let driver = crate::swift::driver_mode(settings)?;
    if let Some(flag) = driver {
        argv.push(flag.to_owned());
    }
    // SwiftPM's debug build defines the `DEBUG` active compilation
    // condition (`swiftc ... -D DEBUG`); the resolved `CONFIGURATION`
    // supplies the same default at the compile stage unless the target's
    // conditions already name `DEBUG`.
    let debug_condition = settings
        .get("CONFIGURATION")
        .is_some_and(|configuration| configuration.eq_ignore_ascii_case("Debug"))
        && !conditions_contain(settings.get("SWIFT_ACTIVE_COMPILATION_CONDITIONS"), "DEBUG");
    for entry in FLAGS_TABLE
        .iter()
        .filter(|e| e.family == CompilerFamily::Swift)
    {
        let Some(value) = settings.get(entry.setting) else {
            continue;
        };
        argv.extend(swift_row_argv(entry, value, module_name)?);
        if entry.rule == FlagRule::ActiveConditions && debug_condition {
            argv.push("-DDEBUG".to_owned());
        }
    }
    if debug_condition && !settings.contains_key("SWIFT_ACTIVE_COMPILATION_CONDITIONS") {
        argv.push("-DDEBUG".to_owned());
    }
    Ok(argv)
}

/// `true` when the space-joined active-conditions value names `condition`
/// as an exact token (`DEBUG` matches, `DEBUG=1` does not).
fn conditions_contain(value: Option<&String>, condition: &str) -> bool {
    value.is_some_and(|value| value.split_whitespace().any(|token| token == condition))
}

/// The clang catalog block: the table-driven argv for the clang family's
/// settings, in table order. The synthesis splices this block after the
/// plumbing groups and before the user flag groups.
///
/// # Errors
///
/// [`CompileError::SettingValueInvalid`] /
/// [`CompileError::LtoBackendUnsupported`] for values outside the
/// documented sets or a refusing backend.
pub(crate) fn clang_catalog_flags(
    settings: &BTreeMap<String, String>,
    language: &str,
    backend: LinkBackend,
) -> CompileResult<Vec<String>> {
    let mut argv = Vec::new();
    for entry in FLAGS_TABLE
        .iter()
        .filter(|e| e.family == CompilerFamily::Clang)
    {
        let Some(value) = settings.get(entry.setting) else {
            continue;
        };
        let fragments = clang_row_argv(entry, value, language, backend)?;
        // Two rows can map onto the same fragment (`-g` from both
        // GCC_GENERATE_DEBUGGING_SYMBOLS and DEBUG_INFORMATION_FORMAT):
        // a row whose fragments are all already emitted adds nothing
        // (the flag would be redundant, not wrong).
        if !fragments.is_empty() && fragments.iter().all(|f| argv.contains(f)) {
            continue;
        }
        argv.extend(fragments);
    }
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_rows_are_unique_per_setting_and_family() {
        for (index, entry) in FLAGS_TABLE.iter().enumerate() {
            assert!(
                FLAGS_TABLE.iter().take(index).all(|other| other != entry),
                "duplicate row: {entry:?}"
            );
        }
    }

    #[test]
    fn lto_decision_refuses_the_ambiguous_auto_policy() {
        let lto = BTreeMap::from([("LLVM_LTO".to_owned(), "YES".to_owned())]);
        let decision = lto_decision(&lto, LinkBackend::Auto).expect("value is documented");
        assert!(
            matches!(
                decision,
                LtoDecision::Refuse {
                    backend: LinkBackend::Auto,
                    ..
                }
            ),
            "auto cannot prove the backend: {decision:?}"
        );
    }

    #[test]
    fn sanitizer_runtime_resolution_is_deterministic() {
        let root = std::env::temp_dir().join(format!("hbr-compile-flags-{}", std::process::id()));
        let toolchain = root.join("tc");
        let darwin = toolchain.join("usr/lib/clang/17.0.1/lib/darwin");
        std::fs::create_dir_all(&darwin).expect("resource dir");
        std::fs::write(darwin.join("libclang_rt.asan_osx_dynamic.dylib"), b"asan")
            .expect("runtime file");
        let path = sanitizer_runtime_path(&toolchain, Sanitizer::Address).expect("resolves");
        assert!(path.ends_with("libclang_rt.asan_osx_dynamic.dylib"));
        let error = sanitizer_runtime_path(&toolchain, Sanitizer::Thread)
            .expect_err("missing runtime refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0623");
        let _ = std::fs::remove_dir_all(&root);
    }
}
