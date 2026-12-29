//! The settings-driven clang argv synthesis (HM-24 scope: "argv synthesis:
//! -target, -isysroot, -arch, -x, standards, -fmodules, include paths,
//! defines, optimization, -g, prefix maps (`-fdebug-prefix-map`,
//! `-ffile-prefix-map`), -MD -MF") and the `compile_commands.json` fragment
//! emission for HM-106.
//!
//! The synthesis is a pure function over the *expanded* build settings
//! (the caller composes the `hbr-model` settings stack per HM-19; this
//! module only maps the known C-family settings onto flags). The executed
//! argv is repo-relative — the driver runs every tool with `cwd =` the
//! worktree root — so the checkout path appears only inside the two
//! prefix-map flags, which exist to erase it from debug info (A2). The R0
//! date-time strict mode (`-Wdate-time` + `-Werror=date-time`) is always
//! on: phase 1 has no non-reproducible compile mode (A.7 R0, HM-24 R0
//! hygiene; `ZERO_AR_DATE=1` rides the §6 `EnvPolicy` whitelist).
//!
//! FENCE (HM-24): no explicit PCM / module dependency handling — mapping
//! `CLANG_ENABLE_MODULES` onto the single `-fmodules` flag is argv
//! synthesis, not the explicit-module build (HM-42 owns that).

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::error::CompileResult;

/// The phase-1 architecture (§1: macOS arm64 only).
pub(crate) const ARCH: &str = "arm64";

/// The clang language of a source file, routed by extension. `.swift` and
/// every unknown type return `None` — the factories fail closed with
/// `HBR-0609` (§1 non-goals: never silently skip).
#[must_use]
pub fn source_language(source: &str) -> Option<&'static str> {
    let extension = std::path::Path::new(source).extension()?.to_str()?;
    match extension {
        "c" => Some("c"),
        "cc" | "cpp" | "cxx" => Some("c++"),
        "m" => Some("objective-c"),
        "mm" => Some("objective-c++"),
        _ => None,
    }
}

/// Whether one clang language consumes the generated `SwiftPM` resource
/// bundle accessor header (`-include`, `SwiftPM`'s rule): the header
/// exports the Foundation `NSBundle` type, so a C translation unit never
/// pre-includes it while Objective-C, Objective-C++ and C++ do (the
/// header's `__OBJC__` guard keeps the C++ case inert).
#[must_use]
pub(crate) fn preincludes_resource_accessor(language: &str) -> bool {
    !matches!(language, "c" | "c-header")
}

/// One clang compile plan: the inputs the argv synthesis needs beyond the
/// worktree root and the probed SDK root. Pure data — see
/// [`clang_compile_argv`].
#[derive(Clone, Copy)]
pub struct ClangCompilePlan<'a> {
    /// The clang `-x` language (`c`, `c++`, `objective-c`,
    /// `objective-c++`, or `c-header` for a PCH action).
    pub language: &'a str,
    /// The source (or prefix header) path, repo-relative.
    pub source: &'a str,
    /// The object (or `.pch`) output path, repo-relative.
    pub output: &'a str,
    /// The `.d` dependency-file output path, repo-relative.
    pub dep_file: &'a str,
    /// The deployment triple (`-target`; HM-67 A1: the destination
    /// derivation — `arm64-apple-ios18.0-simulator` and friends; the
    /// legacy stem `arm64-apple-macos13.0` when no destination rides).
    pub triple: &'a str,
    /// The target arch (`-arch`; HM-67: the simulator slices plan
    /// `x86_64` too — the phase-1 constant was `arm64` only).
    pub arch: &'a str,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: &'a str,
    /// The expanded key-affecting build settings for this compile.
    pub settings: &'a BTreeMap<String, String>,
    /// The precompiled header to load (`-include-pch`), repo-relative.
    pub pch: Option<&'a str>,
    /// The built scan-graph modules the TU consumes
    /// (`-fmodule-file=<name>=<path>`, repo-relative; HM-42 slice 3) —
    /// empty compiles without explicit module inputs.
    pub module_files: &'a [(String, String)],
    /// The framework search directories the TU resolves frameworks through
    /// (`-F<dir>`; HM-43 A2 — the VFS overlay's framework root lives under
    /// the overlay directory) — empty searches no extra framework dir.
    pub framework_dirs: &'a [String],
    /// The VFS overlay file the TU loads (`-ivfsoverlay`, repo-relative;
    /// HM-43 A2) — framework-style headers resolve through the overlay,
    /// never through copies.
    pub overlay: Option<&'a str>,
    /// The swift module's generated `ObjC` interface header the TU includes
    /// (repo-relative; HM-43 A1/A3) — its directory rides `-I` so the
    /// `#import "…-Swift.h"` resolves at the phase-ordered compile.
    pub swift_header: Option<&'a str>,
    /// The link backend the plan selected (`[link].backend`, HM-45): the
    /// catalog's LTO row consumes it — peregrine (and the ambiguous
    /// `auto` policy) refuse `LLVM_LTO` with `HBR-0622` at synthesis time.
    pub link_backend: crate::flags::LinkBackend,
}

/// One `compile_commands.json` entry for editor integration and the BSP
/// server (HM-106). Fragments are consumer artifacts rendered with real
/// paths — they never enter a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CompileCommandFragment {
    /// The working directory the compile runs in (the worktree root).
    pub directory: String,
    /// The invocation argv, in synthesis order.
    pub arguments: Vec<String>,
    /// The translated source file.
    pub file: String,
}

impl CompileCommandFragment {
    /// The JSON rendering of one `compile_commands.json` entry.
    ///
    /// # Panics
    ///
    /// Never in practice: the fragment is a plain data structure with no
    /// custom serialization, so `serde_json` cannot fail on it (the repo
    /// convention for infallible JSON, as in `hbr-diag`'s renderers).
    #[must_use]
    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).expect("fragment JSON cannot fail to serialize")
    }
}

/// Splits one settings value into tokens on unquoted whitespace; double
/// quotes group a token (`"MODE=two words"` is one define). Quotes are
/// removed from the token — this is the documented Apple list shape, and
/// the honest subset of clang's argument quoting. Shared with the swift
/// synthesis (HM-25) for the list-shaped swift settings.
pub(crate) fn words(value: Option<&String>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut in_quotes = false;
    for c in value.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(current);
    }
    out
}

/// Synthesizes the full clang invocation argv for one compile plan (HM-24
/// scope, catalog-driven since HM-45). The argv is repo-relative (the
/// driver runs with `cwd =` the worktree root), in the documented order:
/// language, target, arch, SDK, defines, include paths, framework dirs,
/// overlay, the settings-catalog block (standards, modules, optimization,
/// debug symbols and format, warning families, warnings-as-errors, ARC,
/// C++ library, coverage, sanitizers, LTO — the [`crate::FLAGS_TABLE`]
/// clang rows, values failing closed), verbatim flag groups, prefix maps,
/// R0 date-time strictness, dep file, input/output, and the PCH load.
///
/// # Errors
///
/// `CompileError::SettingValueInvalid` (`HBR-0620`) when a catalog
/// setting carries a value outside its documented set;
/// `CompileError::LtoBackendUnsupported` (`HBR-0622`) when the plan's
/// link backend refuses the requested `LLVM_LTO` level.
pub fn clang_compile_argv(
    root: &Path,
    sdk_root: Option<&Path>,
    plan: ClangCompilePlan<'_>,
) -> CompileResult<Vec<String>> {
    let _ = ARCH; // the phase-1 macOS constant; the triple carries it
    let mut argv = vec![
        "clang".to_owned(),
        "-x".to_owned(),
        plan.language.to_owned(),
        "-target".to_owned(),
        plan.triple.to_owned(),
        "-arch".to_owned(),
        plan.arch.to_owned(),
    ];
    if let Some(sdk) = sdk_root {
        argv.push("-isysroot".to_owned());
        argv.push(sdk.display().to_string());
    }
    // SwiftPM and Xcode define the RFC 3542 socket options the Darwin
    // headers gate behind `__APPLE_USE_RFC_3542`; without it sources like
    // swift-nio's CNIODarwin shim do not compile.
    if plan.triple.contains("apple") {
        argv.push("-D__APPLE_USE_RFC_3542=1".to_owned());
    }
    for definition in words(plan.settings.get("GCC_PREPROCESSOR_DEFINITIONS")) {
        argv.push(format!("-D{definition}"));
    }
    for path in words(plan.settings.get("HEADER_SEARCH_PATHS")) {
        argv.push(format!("-I{path}"));
    }
    for path in words(plan.settings.get("FRAMEWORK_SEARCH_PATHS")) {
        argv.push(format!("-F{path}"));
    }
    for dir in plan.framework_dirs {
        argv.push(format!("-F{dir}"));
    }
    if let Some(module) = plan
        .settings
        .get("PRODUCT_MODULE_NAME")
        .filter(|module| !module.is_empty() && !module.contains('$'))
    {
        argv.push(format!(
            "-fmodule-name={}",
            hbr_model::swift_module_name(module)
        ));
    }
    if let Some(overlay) = plan.overlay {
        argv.push("-ivfsoverlay".to_owned());
        argv.push(overlay.to_owned());
    }
    if let Some(header) = plan.swift_header
        && let Some(dir) = Path::new(header)
            .parent()
            .and_then(|parent| parent.to_str())
    {
        argv.push("-I".to_owned());
        argv.push(dir.to_owned());
    }
    // SwiftPM pre-includes the generated resource bundle accessor header
    // on every non-C translation unit of a target with resources.
    if preincludes_resource_accessor(plan.language)
        && let Some(header) = plan
            .settings
            .get("SWIFTPM_RESOURCE_ACCESSOR_HEADER")
            .filter(|header| !header.is_empty())
    {
        argv.push("-include".to_owned());
        argv.push(header.clone());
    }
    // The settings-catalog block (HM-45): the FLAGS_TABLE clang rows, in
    // table order — standards, modules, optimization, debug symbols and
    // format, warning families, warnings-as-errors, ARC, C++ library,
    // coverage, sanitizers, LTO — before the user flag groups so settings
    // flags precede (and user flags override) them.
    argv.extend(crate::flags::clang_catalog_flags(
        plan.settings,
        plan.language,
        plan.link_backend,
    )?);
    argv.extend(words(plan.settings.get("OTHER_CFLAGS")));
    let cxx_family = matches!(plan.language, "c++" | "objective-c++");
    if cxx_family {
        argv.extend(words(plan.settings.get("OTHER_CPLUSPLUSFLAGS")));
    }
    // The prefix maps are the only elements allowed to carry the checkout
    // path: they exist to erase it from the tool's path handling (A2).
    argv.push(format!("-ffile-prefix-map={}=@repo", root.display()));
    argv.push(format!("-fdebug-prefix-map={}=@repo", root.display()));
    // R0 hygiene (HM-24): reject __DATE__/__TIME__ in strict mode; phase 1
    // has no non-reproducible compile mode (A.7).
    argv.push("-Wdate-time".to_owned());
    argv.push("-Werror=date-time".to_owned());
    argv.push("-MD".to_owned());
    argv.push("-MF".to_owned());
    argv.push(plan.dep_file.to_owned());
    for (name, file) in plan.module_files {
        argv.push(format!("-fmodule-file={name}={file}"));
    }
    argv.push("-c".to_owned());
    argv.push(plan.source.to_owned());
    argv.push("-o".to_owned());
    argv.push(plan.output.to_owned());
    if let Some(pch) = plan.pch {
        argv.push("-include-pch".to_owned());
        argv.push(pch.to_owned());
    }
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_splits_on_unquoted_whitespace_and_keeps_quoted_groups() {
        let value = "A=1 \"B=two words\" C=3".to_owned();
        assert_eq!(
            words(Some(&value)),
            vec!["A=1".to_owned(), "B=two words".to_owned(), "C=3".to_owned()]
        );
        assert_eq!(words(None), Vec::<String>::new());
    }

    #[test]
    fn argv_is_empty_when_no_settings_and_no_sdk() {
        let argv = clang_compile_argv(
            Path::new("/r"),
            None,
            ClangCompilePlan {
                language: "c",
                source: "src/a.c",
                output: "build/a.o",
                dep_file: "build/a.d",
                triple: &format!("arm64-apple-macos{}", "13.0"),
                arch: "arm64",
                min_os: "13.0",
                settings: &BTreeMap::new(),
                pch: None,
                module_files: &[],
                framework_dirs: &[],
                overlay: None,
                swift_header: None,
                link_backend: crate::flags::LinkBackend::Ld64,
            },
        )
        .expect("argv synthesizes");
        assert_eq!(argv.first().map(String::as_str), Some("clang"));
        assert!(argv.iter().any(|a| a == "-Werror=date-time"));
        assert!(
            argv.iter()
                .all(|a| !a.contains("/r") || a.starts_with("-f"))
        );
    }

    #[test]
    fn framework_search_paths_setting_rides_f_flags() {
        let settings: BTreeMap<String, String> = [
            (
                "FRAMEWORK_SEARCH_PATHS".to_owned(),
                "/Xcode/Platforms/MacOSX.platform/Developer/Library/Frameworks".to_owned(),
            ),
            (
                "PRODUCT_MODULE_NAME".to_owned(),
                "SentryProfiling".to_owned(),
            ),
        ]
        .into_iter()
        .collect();
        let argv = clang_compile_argv(
            Path::new("/r"),
            None,
            ClangCompilePlan {
                language: "objective-c",
                source: "src/a.m",
                output: "build/a.o",
                dep_file: "build/a.d",
                triple: &format!("arm64-apple-macos{}", "13.0"),
                arch: "arm64",
                min_os: "13.0",
                settings: &settings,
                pch: None,
                module_files: &[],
                framework_dirs: &[],
                overlay: None,
                swift_header: None,
                link_backend: crate::flags::LinkBackend::Ld64,
            },
        )
        .expect("argv synthesizes");
        assert!(
            argv.iter()
                .any(|a| a == "-F/Xcode/Platforms/MacOSX.platform/Developer/Library/Frameworks"),
            "a test target's XCTest framework search path rides -F: {argv:?}"
        );
        assert!(
            argv.iter().any(|a| a == "-fmodule-name=SentryProfiling"),
            "the module name rides -fmodule-name so a C TU does not import its own module: {argv:?}"
        );
    }

    #[test]
    fn framework_overlay_and_swift_header_flags_land_in_synthesis_order() {
        let argv = clang_compile_argv(
            Path::new("/r"),
            None,
            ClangCompilePlan {
                language: "objective-c",
                source: "src/a.m",
                output: "build/a.o",
                dep_file: "build/a.d",
                triple: &format!("arm64-apple-macos{}", "13.0"),
                arch: "arm64",
                min_os: "13.0",
                settings: &BTreeMap::new(),
                pch: None,
                module_files: &[],
                framework_dirs: &["build/MyKit".to_owned()],
                overlay: Some("build/MyKit/vfs.overlay.yaml"),
                swift_header: Some("build/MyKit/MyKit-Swift.h"),
                link_backend: crate::flags::LinkBackend::Ld64,
            },
        )
        .expect("argv synthesizes");
        let pairs: Vec<(&String, &String)> = argv.windows(2).map(|w| (&w[0], &w[1])).collect();
        assert!(
            argv.iter().any(|a| a == "-Fbuild/MyKit"),
            "the framework dir rides -F"
        );
        assert!(
            pairs.iter().any(|(a, b)| a.as_str() == "-ivfsoverlay"
                && b.as_str() == "build/MyKit/vfs.overlay.yaml"),
            "the overlay rides -ivfsoverlay: {argv:?}"
        );
        assert!(
            pairs
                .iter()
                .any(|(a, b)| a.as_str() == "-I" && b.as_str() == "build/MyKit"),
            "the -Swift.h directory rides -I: {argv:?}"
        );
        assert!(
            !argv
                .iter()
                .any(|a| a.contains("/r") && !a.starts_with("-f")),
            "no checkout path outside the prefix maps"
        );
    }
}
