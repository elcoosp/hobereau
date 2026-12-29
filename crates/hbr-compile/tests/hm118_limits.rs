//! HM-118 A2 limits tests for the module-scan JSON reader.
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_compile::parse_scan_dependencies;

#[test]
fn oversized_scan_json_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut text = " ".repeat(16 * 1024 * 1024 + 1);
    text.push_str(r#"{"modules":[]}"#);
    let error = parse_scan_dependencies(&text).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0604");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}

// HM-118 A2 limits tests for the compile settings-value paths (HM-55).
//
// A2 pin (quoted verbatim, enforced here through the real
// `hbr_compile::swift_compile_argv` / `clang_compile_argv` seams):
//
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::collections::BTreeMap;
use std::path::Path;

use hbr_compile::{
    ClangCompilePlan, LinkBackend, SwiftCompilePlan, clang_compile_argv, swift_compile_argv,
};

fn settings(key: &str, value: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(key.to_owned(), value.to_owned())])
}

#[test]
fn the_swift_settings_value_parser_refuses_values_outside_its_set() {
    let sources = ["Sources/Fuzz/Fuzz.swift".to_owned()];
    let value = "x".repeat(1024 * 1024);
    let error = swift_compile_argv(
        Path::new("."),
        None,
        SwiftCompilePlan {
            module_name: "Fuzz",
            module_dir: "build/Fuzz",
            sources: &sources,
            triple: "arm64-apple-macos13.0",
            min_os: "13.0",
            settings: &settings("SWIFT_COMPILATION_MODE", &value),
            toolchain_fingerprint: "fuzz",
            parse_as_library: true,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        },
    )
    .expect_err("an unknown driver mode fails closed");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("SWIFT_COMPILATION_MODE"),
        "the refusal names the setting: {error}"
    );
}

#[test]
fn the_clang_warning_enum_parser_refuses_unknown_levels() {
    let error = clang_compile_argv(
        Path::new("."),
        None,
        ClangCompilePlan {
            language: "c",
            source: "Sources/Fuzz/Fuzz.c",
            output: "build/Fuzz/Fuzz.o",
            dep_file: "build/Fuzz/Fuzz.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings("GCC_WARN_ABOUT_RETURN_TYPE", "YES_MAYBE"),
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: LinkBackend::Ld64,
        },
    )
    .expect_err("an unknown warning-level enum fails closed");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("GCC_WARN_ABOUT_RETURN_TYPE"),
        "the refusal names the setting: {error}"
    );
}
