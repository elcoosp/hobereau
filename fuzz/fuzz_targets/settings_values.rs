//! HM-118 fuzz target: the compile settings-value paths (HM-55).
//!
//! Real public seams: the swiftc and clang settings catalogs
//! (`hbr_compile::swift_compile_argv`, `hbr_compile::clang_compile_argv`)
//! driven with the fuzz input as the value of every catalog setting —
//! the WMO driver-mode decision (`SWIFT_COMPILATION_MODE`), the
//! warning-level enum values (`GCC_WARN_*`/`CLANG_WARN_*`: YES, NO,
//! YES_WARNING, YES_ERROR, YES_AGGRESSIVE) and the settings classification
//! (`hbr_compile::classify_setting`, `hbr_compile::settings_notices`).

#![no_main]

use std::collections::BTreeMap;
use std::path::Path;

use libfuzzer_sys::fuzz_target;

const SETTINGS: [&str; 18] = [
    "SWIFT_COMPILATION_MODE",
    "SWIFT_OPTIMIZATION_LEVEL",
    "SWIFT_VERSION",
    "SWIFT_STRICT_CONCURRENCY",
    "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
    "GCC_OPTIMIZATION_LEVEL",
    "GCC_GENERATE_DEBUGGING_SYMBOLS",
    "DEBUG_INFORMATION_FORMAT",
    "ENABLE_TESTABILITY",
    "GCC_TREAT_WARNINGS_AS_ERRORS",
    "GCC_WARN_ABOUT_RETURN_TYPE",
    "CLANG_WARN_UNREACHABLE_CODE",
    "CLANG_WARN_ENUM_CONVERSION",
    "GCC_WARN_UNUSED_VARIABLE",
    "LLVM_LTO",
    "ENABLE_ADDRESS_SANITIZER",
    "GCC_PREPROCESSOR_DEFINITIONS",
    "OTHER_SWIFT_FLAGS",
];

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    for setting in SETTINGS {
        settings.insert(setting.to_owned(), text.to_owned());
    }
    let sources = ["Sources/Fuzz/Fuzz.swift".to_owned()];
    let _ = hbr_compile::swift_compile_argv(
        Path::new("."),
        None,
        hbr_compile::SwiftCompilePlan {
            module_name: "Fuzz",
            module_dir: "build/Fuzz",
            sources: &sources,
            triple: "arm64-apple-macos13.0",
            min_os: "13.0",
            settings: &settings,
            toolchain_fingerprint: "fuzz",
            parse_as_library: true,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        },
    );
    let _ = hbr_compile::clang_compile_argv(
        Path::new("."),
        None,
        hbr_compile::ClangCompilePlan {
            language: "c",
            source: "Sources/Fuzz/Fuzz.c",
            output: "build/Fuzz/Fuzz.o",
            dep_file: "build/Fuzz/Fuzz.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings,
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: hbr_compile::LinkBackend::Ld64,
        },
    );
    let _ = hbr_compile::classify_setting(text);
    let _ = hbr_compile::settings_notices(&settings);
});
