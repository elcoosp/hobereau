//! HM-45 acceptance pins: settings-to-flags catalog parity.
//!
//! Plan pins (milestones/HM-45.md, quoted verbatim in the tests below):
//! - A1 "Every setting in the flags table maps to argv per the Xcode
//!   oracle fixtures."
//! - A2 "Settings known to affect compilation but not yet mapped produce a
//!   not-supported warning naming the setting, never silently."
//! - A3 "LTO with backend=peregrine yields a typed refusal or fallback
//!   event citing the upstream gap."
//! - A4 "Sanitizer builds plan runtime-library embed actions."
//!
//! The seams: the flags table drives the REAL argv syntheses
//! (`swift_compile_argv` / `clang_compile_argv` — the same functions the
//! compile actions run), the LTO decision and the sanitizer embed actions
//! ride the REAL `target_compile_plan` lowering, and the toolchain side
//! resolves the sanitizer runtime through the REAL probe layout shape
//! (`<toolchain>/usr/lib/clang/<ver>/lib/darwin`). The oracle fixtures are
//! the documented Xcode Debug/Release default values (the values the HM-39
//! oracle tuples resolve to for the sample project); every table entry is
//! pinned against its fixture value.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    ClangCompilePlan, CompileConfig, CompileError, CompilerFamily, FLAGS_TABLE, LinkBackend,
    LtoDecision, Sanitizer, SettingNotice, SwiftCompilePlan, clang_compile_argv,
    clang_compile_argv as real_clang_argv, lto_decision, sanitizer_embed_action, settings_notices,
    swift_compile_argv, target_compile_plan,
};
use hbr_fixtures::FakeDriver;
use hbr_graph::Action;
use hbr_model::{Product, Target};

/// The fixture value and expected argv fragments for one flags-table
/// entry: the documented Xcode default the oracle tuples resolve to.
struct Fixture {
    setting: &'static str,
    family: CompilerFamily,
    /// The clang `-x` language the fixture drives (`"c"` unless the rule
    /// is family-branching, e.g. the C++ standard).
    language: &'static str,
    value: &'static str,
    /// The argv fragments the REAL synthesis must carry for the value.
    expect: &'static [&'static str],
    /// `true` when the fragments must be ABSENT (a `NO` value that maps
    /// to no flag, or an explicitly suppressed warning).
    absent: bool,
}

/// The Xcode-oracle fixture set: every entry pairs a flags-table setting
/// with the documented default value of the pinned Debug tuple and the
/// exact argv the real toolchain passes for it.
const FIXTURES: &[Fixture] = &[
    // -- swift family --
    Fixture {
        setting: "SWIFT_VERSION",
        family: CompilerFamily::Swift,
        language: "c",
        value: "6",
        expect: &["-swift-version", "6"],
        absent: false,
    },
    Fixture {
        setting: "SWIFT_STRICT_CONCURRENCY",
        family: CompilerFamily::Swift,
        language: "c",
        value: "complete",
        expect: &["-strict-concurrency=complete"],
        absent: false,
    },
    Fixture {
        setting: "SWIFT_OPTIMIZATION_LEVEL",
        family: CompilerFamily::Swift,
        language: "c",
        value: "-Osize",
        expect: &["-Osize"],
        absent: false,
    },
    Fixture {
        setting: "SWIFT_COMPILATION_MODE",
        family: CompilerFamily::Swift,
        language: "c",
        value: "wholemodule",
        expect: &["-wmo"],
        absent: false,
    },
    Fixture {
        setting: "DEBUG_INFORMATION_FORMAT",
        family: CompilerFamily::Swift,
        language: "c",
        value: "dwarf",
        expect: &["-g"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_TESTABILITY",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-enable-testing"],
        absent: false,
    },
    Fixture {
        setting: "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
        family: CompilerFamily::Swift,
        language: "c",
        value: "DEBUG=1",
        expect: &["-DDEBUG=1"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_CODE_COVERAGE",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-profile-generate", "-profile-coverage-mapping"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_ADDRESS_SANITIZER",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-sanitize=address"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_THREAD_SANITIZER",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-sanitize=thread"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_UNDEFINED_BEHAVIOR_SANITIZER",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-sanitize=undefined"],
        absent: false,
    },
    Fixture {
        setting: "COMPILER_INDEX_STORE_ENABLE",
        family: CompilerFamily::Swift,
        language: "c",
        value: "YES",
        expect: &["-index-store-path"],
        absent: false,
    },
    // -- clang family --
    Fixture {
        setting: "C_LANGUAGE_STANDARD",
        family: CompilerFamily::Clang,
        language: "c",
        value: "gnu17",
        expect: &["-std=gnu17"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_CXX_LANGUAGE_STANDARD",
        family: CompilerFamily::Clang,
        language: "c++",
        value: "gnu++20",
        expect: &["-std=gnu++20"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_ENABLE_MODULES",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fmodules"],
        absent: false,
    },
    Fixture {
        setting: "GCC_OPTIMIZATION_LEVEL",
        family: CompilerFamily::Clang,
        language: "c",
        value: "0",
        expect: &["-O0"],
        absent: false,
    },
    Fixture {
        setting: "GCC_GENERATE_DEBUGGING_SYMBOLS",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-g"],
        absent: false,
    },
    Fixture {
        setting: "DEBUG_INFORMATION_FORMAT",
        family: CompilerFamily::Clang,
        language: "c",
        value: "dwarf",
        expect: &["-g"],
        absent: false,
    },
    Fixture {
        setting: "GCC_TREAT_WARNINGS_AS_ERRORS",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Werror"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_UNUSED_VARIABLE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wunused-variable"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_64_TO_32_BIT_CONVERSION",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wshorten-64-to-32"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_ABOUT_MISSING_PROTOTYPES",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wmissing-prototypes"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_ABOUT_RETURN_TYPE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wreturn-type"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_ABOUT_DEPRECATED_FUNCTIONS",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wdeprecated-declarations"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_ABOUT_MISSING_FIELD_INITIALIZERS",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wmissing-field-initializers"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_UNDECLARED_SELECTOR",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wundeclared-selector"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_SIGN_COMPARE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wsign-compare"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_UNUSED_FUNCTION",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wunused-function"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_UNUSED_VALUE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wunused-value"],
        absent: false,
    },
    Fixture {
        setting: "GCC_WARN_UNUSED_LABEL",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wunused-label"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_WARN_BOOL_CONVERSION",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wbool-conversion"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_WARN_ENUM_CONVERSION",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wenum-conversion"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_WARN_INT_CONVERSION",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wint-conversion"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_WARN_UNREACHABLE_CODE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-Wunreachable-code"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_ENABLE_OBJC_ARC",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fobjc-arc"],
        absent: false,
    },
    Fixture {
        setting: "CLANG_CXX_LIBRARY",
        family: CompilerFamily::Clang,
        language: "c",
        value: "libc++",
        expect: &["-stdlib=libc++"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_CODE_COVERAGE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fprofile-instr-generate", "-fcoverage-mapping"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_ADDRESS_SANITIZER",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fsanitize=address"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_THREAD_SANITIZER",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fsanitize=thread"],
        absent: false,
    },
    Fixture {
        setting: "ENABLE_UNDEFINED_BEHAVIOR_SANITIZER",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-fsanitize=undefined"],
        absent: false,
    },
    Fixture {
        setting: "LLVM_LTO",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES_THIN",
        expect: &["-flto=thin"],
        absent: false,
    },
    Fixture {
        setting: "LLVM_LTO",
        family: CompilerFamily::Clang,
        language: "c",
        value: "YES",
        expect: &["-flto"],
        absent: false,
    },
    // a NO warning value suppresses the warning explicitly (`-Wno-…`),
    // the mechanical inverse of the YES mapping.
    Fixture {
        setting: "GCC_WARN_UNUSED_VARIABLE",
        family: CompilerFamily::Clang,
        language: "c",
        value: "NO",
        expect: &["-Wno-unused-variable"],
        absent: false,
    },
];

/// The swift plan the A1 fixture loop drives (one module, no extras: the
/// fixture setting is the only input beyond the plan constants).
fn swift_plan(settings: &BTreeMap<String, String>) -> SwiftCompilePlan<'_> {
    SwiftCompilePlan {
        module_name: "App",
        module_dir: "build/App",
        triple: "arm64-apple-macos13.0",
        sources: &[],
        min_os: "13.0",
        settings,
        toolchain_fingerprint: "hm45-fixture",
        parse_as_library: true,
        num_threads: None,
        jobs: None,
        explicit_modules: false,
        bridging_header: None,
        macro_plugins: &[],
        toolchain_plugins: &[],
    }
}

/// The clang plan the A1 fixture loop drives (one TU, no extras).
fn clang_plan<'a>(
    settings: &'a BTreeMap<String, String>,
    language: &'static str,
) -> ClangCompilePlan<'a> {
    ClangCompilePlan {
        language,
        source: "src/a.c",
        output: "build/App/a.o",
        dep_file: "build/App/a.d",
        triple: "arm64-apple-macos13.0",
        arch: "arm64",
        min_os: "13.0",
        settings,
        pch: None,
        module_files: &[],
        framework_dirs: &[],
        overlay: None,
        swift_header: None,
        link_backend: LinkBackend::Ld64,
    }
}

/// **A1** "Every setting in the flags table maps to argv per the Xcode \
/// oracle fixtures."
///
/// The loop pins BOTH directions: every table entry has an oracle fixture
/// (no unmapped entry hides in the table) and every fixture drives the
/// REAL synthesis argv (`swift_compile_argv` / `clang_compile_argv`) into
/// the exact documented fragments.
#[test]
fn a1_every_flags_table_setting_maps_to_argv_per_the_xcode_oracle_fixtures() {
    for fixture in FIXTURES {
        let entry = FLAGS_TABLE
            .iter()
            .find(|entry| entry.setting == fixture.setting && entry.family == fixture.family);
        assert!(
            entry.is_some(),
            "fixture {} ({:?}) must be a flags-table entry",
            fixture.setting,
            fixture.family
        );
        let settings = BTreeMap::from([(fixture.setting.to_owned(), fixture.value.to_owned())]);
        let argv = match fixture.family {
            CompilerFamily::Swift => {
                swift_compile_argv(Path::new("/repo"), None, swift_plan(&settings))
                    .expect("fixture setting maps")
            }
            CompilerFamily::Clang => real_clang_argv(
                Path::new("/repo"),
                None,
                clang_plan(&settings, fixture.language),
            )
            .expect("fixture setting maps"),
        };
        let (name, value) = (fixture.setting, fixture.value);
        if fixture.absent {
            for fragment in fixture.expect {
                assert!(
                    !argv.iter().any(|element| element == fragment),
                    "{name}={value}: {fragment} must be absent: {argv:?}"
                );
            }
        } else {
            for fragment in fixture.expect {
                assert!(
                    argv.iter().any(|element| element == fragment),
                    "{name}={value}: {fragment} missing from {argv:?}"
                );
            }
        }
    }
    // The inverse direction: every table entry carries a fixture, so the
    // table cannot grow an unpinned mapping (staleness canary ratchet).
    for entry in FLAGS_TABLE {
        let pinned = FIXTURES
            .iter()
            .any(|fixture| fixture.setting == entry.setting && fixture.family == entry.family);
        assert!(
            pinned,
            "table entry {} ({:?}) has no Xcode-oracle fixture",
            entry.setting, entry.family
        );
    }
}

/// **A2** "Settings known to affect compilation but not yet mapped produce \
/// a not-supported warning naming the setting, never silently."
#[test]
fn a2_known_but_unmapped_settings_produce_a_not_supported_warning_naming_the_setting() {
    let settings = BTreeMap::from([
        ("PRODUCT_NAME".to_owned(), "App".to_owned()),
        ("GCC_DYNAMIC_NO_PIC".to_owned(), "YES".to_owned()),
        ("SWIFT_DISABLE_SAFETY_CHECKS".to_owned(), "YES".to_owned()),
        (
            "GCC_WARN_ABOUT_MISSING_NEWLINE".to_owned(),
            "YES".to_owned(),
        ),
    ]);
    let notices = settings_notices(&settings);
    let named: Vec<&str> = notices
        .iter()
        .map(|notice: &SettingNotice| notice.setting.as_str())
        .collect();
    assert!(
        named.contains(&"GCC_DYNAMIC_NO_PIC"),
        "the known-unmapped setting is named: {named:?}"
    );
    assert!(
        named.contains(&"SWIFT_DISABLE_SAFETY_CHECKS"),
        "the known-unmapped setting is named: {named:?}"
    );
    assert!(
        named.contains(&"GCC_WARN_ABOUT_MISSING_NEWLINE"),
        "an unmapped warning-family setting is named: {named:?}"
    );
    assert!(
        !named.contains(&"PRODUCT_NAME"),
        "non-compile settings stay silent: {named:?}"
    );
    // Every notice carries the registered not-supported diagnostic.
    for notice in &notices {
        let diagnostic = notice.diagnostic();
        assert_eq!(diagnostic.code().to_string(), "HBR-0621");
        assert!(
            diagnostic.remediation().len() > 10,
            "the remediation names the gap: {}",
            diagnostic.remediation()
        );
    }
    // The REAL target lowering surfaces the same notices (never silent).
    let root = common::scratch("hm45-a2");
    let mut target = Target::new("App", Product::StaticLib, Vec::new());
    target.min_os = "13.0".to_owned();
    target
        .settings
        .insert("GCC_DYNAMIC_NO_PIC".to_owned(), "YES".to_owned());
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let config = common::config(&root, driver);
    let plan = target_compile_plan(&config, &target).expect("target plans");
    let named: Vec<&str> = plan
        .notices
        .iter()
        .map(|notice| notice.setting.as_str())
        .collect();
    assert!(
        named.contains(&"GCC_DYNAMIC_NO_PIC"),
        "the plan carries the not-supported warning: {named:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// **A3** "LTO with backend=peregrine yields a typed refusal or fallback \
/// event citing the upstream gap."
#[test]
fn a3_lto_with_backend_peregrine_yields_a_typed_refusal_citing_the_upstream_gap() {
    let lto = BTreeMap::from([("LLVM_LTO".to_owned(), "YES".to_owned())]);
    let decision = lto_decision(&lto, LinkBackend::Peregrine).expect("value is documented");
    match decision {
        LtoDecision::Refuse { backend, detail } => {
            assert_eq!(backend, LinkBackend::Peregrine);
            assert!(
                detail.contains("peregrine"),
                "the refusal cites the upstream gap: {detail}"
            );
        }
        LtoDecision::Proceed { .. } => panic!("peregrine must refuse LTO"),
    }
    // The typed refusal carries its registered diagnostic.
    let error = CompileError::LtoBackendUnsupported {
        backend: "peregrine".to_owned(),
        detail: "peregrine rejects LTO today (upstream gap)".to_owned(),
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0622");
    // The ld64 backend proceeds and the REAL clang synthesis carries the
    // LTO flags.
    match lto_decision(&lto, LinkBackend::Ld64).expect("value is documented") {
        LtoDecision::Proceed { clang_flags } => {
            assert_eq!(clang_flags, vec!["-flto".to_owned()]);
        }
        LtoDecision::Refuse { .. } => panic!("ld64 proceeds with LTO"),
    }
    let thin = BTreeMap::from([("LLVM_LTO".to_owned(), "YES_THIN".to_owned())]);
    match lto_decision(&thin, LinkBackend::Ld64).expect("value is documented") {
        LtoDecision::Proceed { clang_flags } => {
            assert_eq!(clang_flags, vec!["-flto=thin".to_owned()]);
        }
        LtoDecision::Refuse { .. } => panic!("ld64 proceeds with thin LTO"),
    }
    // The REAL target lowering refuses when the plan's backend is
    // peregrine (fail closed at plan time, never a broken link).
    let root = common::scratch("hm45-a3");
    let mut target = Target::new("App", Product::StaticLib, Vec::new());
    target
        .settings
        .insert("LLVM_LTO".to_owned(), "YES".to_owned());
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        link_backend: LinkBackend::Peregrine,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        ..common::config(&root, driver)
    };
    let error = target_compile_plan(&config, &target)
        .map(|_plan| ())
        .expect_err("peregrine refuses LTO");
    assert!(
        matches!(error, CompileError::LtoBackendUnsupported { .. }),
        "the refusal is typed: {error}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// **A4** "Sanitizer builds plan runtime-library embed actions."
#[test]
fn a4_sanitizer_builds_plan_runtime_library_embed_actions() {
    // The requested sanitizers parse from the REAL settings map.
    let settings = BTreeMap::from([
        ("ENABLE_ADDRESS_SANITIZER".to_owned(), "YES".to_owned()),
        ("ENABLE_THREAD_SANITIZER".to_owned(), "YES".to_owned()),
    ]);
    let sanitizers = hbr_compile::sanitizers_requested(&settings).expect("values documented");
    assert_eq!(
        sanitizers,
        vec![Sanitizer::Address, Sanitizer::Thread],
        "the requested sanitizers parse in documented order"
    );
    assert_eq!(
        Sanitizer::Address.runtime_library(),
        "libclang_rt.asan_osx_dynamic.dylib"
    );
    assert_eq!(
        Sanitizer::Thread.runtime_library(),
        "libclang_rt.tsan_osx_dynamic.dylib"
    );
    assert_eq!(
        Sanitizer::Undefined.runtime_library(),
        "libclang_rt.ubsan_osx_dynamic.dylib"
    );
    // The runtime resolves deterministically through the toolchain layout
    // shape: the lexically-greatest clang resource version wins.
    let root = common::scratch("hm45-a4");
    let toolchain = root.join("Toolchains/XcodeDefault.xctoolchain");
    for version in ["14.0.0", "17.0.1"] {
        let dir = toolchain.join(format!("usr/lib/clang/{version}/lib/darwin"));
        std::fs::create_dir_all(&dir).expect("resource dir");
        std::fs::write(
            dir.join("libclang_rt.asan_osx_dynamic.dylib"),
            format!("runtime-{version}"),
        )
        .expect("runtime file");
    }
    let resolved = hbr_compile::sanitizer_runtime_path(&toolchain, Sanitizer::Address)
        .expect("runtime resolves");
    assert!(
        resolved.ends_with("17.0.1/lib/darwin/libclang_rt.asan_osx_dynamic.dylib"),
        "the newest resource version wins: {resolved:?}"
    );
    // The embed action: deterministic key, declared output, real copy.
    let action = sanitizer_embed_action(&root, "App", Sanitizer::Address, &resolved)
        .expect("embed action plans");
    let again = sanitizer_embed_action(&root, "App", Sanitizer::Address, &resolved)
        .expect("embed action plans twice");
    assert_eq!(action.key(), again.key(), "the embed key is deterministic");
    assert_eq!(
        action.output_path(),
        "build/App/libclang_rt.asan_osx_dynamic.dylib"
    );
    // The REAL copy: run() embeds the runtime bytes under the output.
    std::fs::create_dir_all(root.join("build")).expect("build dir");
    let ctx = exec::exec_ctx(&root);
    let output = action.run(&ctx).expect("embed copies the runtime");
    let embedded = root.join("build/App/libclang_rt.asan_osx_dynamic.dylib");
    assert!(embedded.exists(), "the runtime is embedded: {embedded:?}");
    assert_eq!(output.payload, b"runtime-17.0.1".to_vec());
    // The REAL target lowering plans the embed action for a sanitizer
    // build (the pin's noun), and refuses honestly without a toolchain.
    exec::put(&root, "src/a.c", "int main(void) { return 0; }\n");
    let mut target = Target::new("App", Product::StaticLib, vec!["src/a.c".to_owned()]);
    target
        .settings
        .insert("ENABLE_ADDRESS_SANITIZER".to_owned(), "YES".to_owned());
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        link_backend: LinkBackend::Ld64,
        toolchain_dir: Some(toolchain.clone()),
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        ..common::config(&root, driver.clone())
    };
    let plan = target_compile_plan(&config, &target).expect("sanitizer target plans");
    assert!(
        plan.actions
            .iter()
            .any(|action| action.id().as_str().starts_with("embed:")),
        "the plan carries the runtime embed action"
    );
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        link_backend: LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        ..common::config(&root, driver)
    };
    let error = target_compile_plan(&config, &target)
        .map(|_plan| ())
        .expect_err("no toolchain refuses");
    assert!(
        matches!(error, CompileError::SanitizerRuntimeUnresolved { .. }),
        "the refusal is typed: {error}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Fail-closed value validation: a table setting with a value outside its
/// documented set refuses with the registered diagnostic (never a silent
/// verbatim flag).
#[test]
fn catalog_values_fail_closed_on_unknown_values() {
    // The exact-match fragments the empty-settings assertion excludes
    // (the R0 hygiene `-Wdate-time`/`-Werror=date-time` ride outside the
    // catalog).
    const CATALOG_FRAGMENTS: [&str; 8] = [
        "-g",
        "-fmodules",
        "-Werror",
        "-Wunused-variable",
        "-fobjc-arc",
        "-stdlib=libc++",
        "-flto",
        "-fsanitize=address",
    ];
    let banana = BTreeMap::from([("GCC_OPTIMIZATION_LEVEL".to_owned(), "banana".to_owned())]);
    let error = clang_compile_argv(Path::new("/repo"), None, clang_plan(&banana, "c"))
        .expect_err("unknown optimization fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0620");
    let format = BTreeMap::from([("DEBUG_INFORMATION_FORMAT".to_owned(), "dsym".to_owned())]);
    let error = swift_compile_argv(Path::new("/repo"), None, swift_plan(&format))
        .expect_err("unknown debug info format fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0620");
    // LLVM_LTO parses only the documented values.
    let lto = BTreeMap::from([("LLVM_LTO".to_owned(), "banana".to_owned())]);
    let error = clang_compile_argv(Path::new("/repo"), None, clang_plan(&lto, "c"))
        .expect_err("unknown LTO value fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0620");
    // The absent setting keeps the compiler-default behavior (no flags).
    let empty = BTreeMap::new();
    let argv = clang_compile_argv(Path::new("/repo"), None, clang_plan(&empty, "c"))
        .expect("absent settings map to nothing");
    for fragment in CATALOG_FRAGMENTS {
        assert!(
            !argv.iter().any(|element| element == fragment),
            "no catalog flag {fragment} without settings: {argv:?}"
        );
    }
}

/// The known-unmapped register is the A2 source: real compile-affecting
/// settings, none of them table entries (the sets are disjoint by
/// construction).
#[test]
fn the_known_unmapped_register_disjoint_from_the_table() {
    assert!(
        hbr_compile::KNOWN_UNMAPPED.len() >= 5,
        "the register is substantive"
    );
    for setting in hbr_compile::KNOWN_UNMAPPED {
        assert!(
            !FLAGS_TABLE.iter().any(|entry| entry.setting == *setting),
            "{setting} is both mapped and known-unmapped"
        );
        let notice = hbr_compile::classify_setting(setting)
            .expect("the register classifies as not-supported");
        assert_eq!(notice.setting, *setting);
    }
    // Mapped and plumbing settings classify to nothing.
    assert!(hbr_compile::classify_setting("SWIFT_OPTIMIZATION_LEVEL").is_none());
    assert!(hbr_compile::classify_setting("PRODUCT_NAME").is_none());
}
