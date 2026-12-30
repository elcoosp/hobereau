//! HM-55 corpus-exposed compile fixes (the real T3 corpus run over the
//! pinned external `SwiftPM` packages surfaced them).
//!
//! - A nested source path (`AFNetworking/AFHTTPSessionManager.m`) lowers
//!   to an object below that source's subdirectory; the compile tool will
//!   not create the directory itself, so the action must create every
//!   declared output's parent before invoking the tool.
//! - Swift's `package` access level requires `-package-name`; `SwiftPM`
//!   always passes the package identity and the importer carries it as
//!   the `SWIFT_PACKAGE_NAME` setting.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hbr_compile::{
    ClangCompilePlan, ClangUnit, LinkBackend, SwiftCompilePlan, clang_action, clang_compile_argv,
    swift_compile_argv,
};
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_graph::Action as _;

/// A driver that asserts the declared output's parent directory already
/// exists at invocation time (the exact state clang demands) and writes
/// the object bytes so the action's post-run read succeeds.
struct ParentCheckingDriver {
    expected_parent: PathBuf,
    output: PathBuf,
    saw_parent: AtomicBool,
}

impl ToolDriver for ParentCheckingDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let exists = self.expected_parent.is_dir();
        self.saw_parent.store(exists, Ordering::SeqCst);
        if !exists {
            return Ok(ToolResponse::plain(
                1,
                Vec::new(),
                b"unable to open output file: No such file or directory".to_vec(),
            ));
        }
        std::fs::write(&self.output, b"object bytes").expect("the object writes");
        Ok(ToolResponse::plain(0, Vec::new(), Vec::new()))
    }
}

fn nested_unit() -> ClangUnit {
    ClangUnit {
        module_name: "app".to_owned(),
        source: "src/nested/main.c".to_owned(),
        headers: Vec::new(),
        settings: BTreeMap::new(),
        pch: None,
        out_object: "build/app/src/nested/main.o".to_owned(),
        dep_file: "build/app/src/nested/main.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        modules: Vec::new(),
        swift_header: None,
        overlay: None,
    }
}

#[test]
fn a_nested_source_object_directory_is_created_before_the_tool_runs() {
    let root = common::scratch("hm55-nested-output");
    exec::put(&root, "src/nested/main.c", "int main(void) { return 0; }\n");
    let expected_parent = root.join("build/app/src/nested");
    assert!(
        !expected_parent.exists(),
        "the fixture starts with no build dir"
    );
    let driver = Arc::new(ParentCheckingDriver {
        expected_parent: expected_parent.clone(),
        output: root.join("build/app/src/nested/main.o"),
        saw_parent: AtomicBool::new(false),
    });
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>);
    let action = clang_action(&config, &nested_unit()).expect("the unit builds");
    let ctx = exec::exec_ctx(&root);
    let output = action
        .run(&ctx)
        .expect("the action creates the nested output directory");
    assert!(
        driver.saw_parent.load(Ordering::SeqCst),
        "the parent directory existed when clang was invoked"
    );
    assert_eq!(output.payload, b"object bytes");
    assert!(
        Path::new(&expected_parent).is_dir(),
        "the nested directory exists after the run"
    );
}

fn settings_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn swift_argv(settings: &BTreeMap<String, String>) -> Vec<String> {
    let sources = vec!["Sources/App/main.swift".to_owned()];
    swift_compile_argv(
        Path::new("/repo"),
        None,
        SwiftCompilePlan {
            module_name: "App",
            module_dir: "build/App",
            sources: &sources,
            triple: "arm64-apple-macos13.0",
            min_os: "13.0",
            settings,
            toolchain_fingerprint: "fp",
            parse_as_library: false,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        },
    )
    .expect("the argv synthesizes")
}

#[test]
fn the_swift_package_name_setting_emits_the_package_name_flag() {
    let with_name = swift_argv(&settings_of(&[("SWIFT_PACKAGE_NAME", "SwiftUIX")]));
    let position = with_name
        .iter()
        .position(|argument| argument == "-package-name")
        .expect("-package-name is emitted when the setting is present");
    assert_eq!(with_name[position + 1], "SwiftUIX");

    let without_name = swift_argv(&settings_of(&[]));
    assert!(
        !without_name
            .iter()
            .any(|argument| argument == "-package-name"),
        "the flag is absent when no package name rides the settings"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM forwards a Swift target's C-family preprocessor definitions to
// the Clang importer (`-Xcc -D<define>`): sentry-cocoa's `SentryTestUtils`
// header guards its `test_fileManager` declaration behind
// `#if SWIFT_PACKAGE`, so the swiftc argv must carry the C define.
#[test]
fn swift_compile_forwards_c_defines_to_the_clang_importer() {
    let with_define = swift_argv(&settings_of(&[(
        "GCC_PREPROCESSOR_DEFINITIONS",
        "SWIFT_PACKAGE=1",
    )]));
    let position = with_define
        .iter()
        .position(|argument| argument == "-Xcc")
        .expect("-Xcc is emitted for a C-family define");
    assert_eq!(
        with_define.get(position + 1).map(String::as_str),
        Some("-DSWIFT_PACKAGE=1"),
        "the C-family define reaches the Clang importer: {with_define:?}"
    );

    let without_define = swift_argv(&settings_of(&[]));
    assert!(
        !without_define.iter().any(|argument| argument == "-Xcc"),
        "no -Xcc flag when the target carries no C-family define"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM's project-wide `ENABLE_TESTING_SEARCH_PATHS=YES` reaches a
// plain target's clang argv: the SDK Developer framework and module dirs
// join `-F`/`-I` on a non-test target (sentry-cocoa's
// `SentryTestUtilsObjC` imports `<XCTest/XCTest.h>`).
#[test]
fn testing_search_paths_setting_reaches_a_plain_targets_argv() {
    let root = common::scratch("hm55-testing-paths");
    exec::put(
        &root,
        "Sources/Kit/Kit.m",
        "@import Foundation;\nvoid kit(void) {}\n",
    );
    let target = |settings: BTreeMap<String, String>| hbr_model::Target {
        name: "Kit".to_owned(),
        product: hbr_model::Product::StaticLib,
        platforms: vec![hbr_model::Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/Kit/Kit.m".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings,
    };
    let sdk_root = PathBuf::from("/Xcode/Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk");
    let fake = || {
        Arc::new(hbr_fixtures::FakeDriver::new(vec![
            hbr_fixtures::ScriptStep::new(
                &["clang"],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(
                "build/Kit/Sources/Kit/Kit.o",
                hbr_fixtures::macho_object(b"Kit compile product".as_slice())
                    .expect("fixture fits"),
            ),
        ]))
    };
    let run_argv = |settings: BTreeMap<String, String>| {
        let driver = fake();
        let mut config = common::config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>);
        config.sdk_root = Some(sdk_root.clone());
        let plan =
            hbr_compile::target_compile_plan(&config, &target(settings)).expect("the target plans");
        let ctx = exec::exec_ctx(&root);
        plan.actions[0]
            .run(&ctx)
            .expect("the clang action runs against the fake");
        driver.invocations()[0].argv.clone()
    };
    let with_paths = run_argv(settings_of(&[("ENABLE_TESTING_SEARCH_PATHS", "YES")]));
    assert!(
        with_paths.contains(
            &"-F/Xcode/Platforms/MacOSX.platform/Developer/Library/Frameworks".to_owned()
        ),
        "the Developer framework dir reaches the clang argv: {with_paths:?}"
    );
    assert!(
        with_paths.contains(&"-I/Xcode/Platforms/MacOSX.platform/Developer/usr/lib".to_owned()),
        "the Developer module dir reaches the clang argv: {with_paths:?}"
    );
    let plain_argv = run_argv(BTreeMap::new());
    assert!(
        !plain_argv
            .iter()
            .any(|part| part.starts_with("-F/Xcode/Platforms/MacOSX.platform/Developer")),
        "a plain target without the setting gets no testing search path: {plain_argv:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM pre-includes the generated `resource_bundle_accessor.h` on every
// non-C translation unit of the target (`-include <path>`), never on a C
// file (the header exports the Foundation `NSBundle` type), and the
// header's content rides the keyed inputs of the units that include it.
#[test]
fn resource_accessor_header_is_preincluded_for_objc_sources_only() {
    let root = common::scratch("hm55-resource-accessor");
    let header = "build/Kit/DerivedSources/resource_bundle_accessor.h";
    exec::put(&root, "Sources/Kit/Kit.m", "void kit(void) {}\n");
    exec::put(&root, "Sources/Kit/kit.c", "int kit(void) { return 0; }\n");
    exec::put(&root, header, "/* accessor header v1 */\n");
    let target = |header_content: &str| {
        std::fs::write(root.join(header), header_content).expect("header writes");
        hbr_model::Target {
            name: "Kit".to_owned(),
            product: hbr_model::Product::StaticLib,
            platforms: vec![hbr_model::Platform::MacOs],
            headers: Vec::new(),
            phases: Vec::new(),
            build_rules: Vec::new(),
            provenance: None,
            min_os: "13.0".to_owned(),
            sources: vec![
                "Sources/Kit/Kit.m".to_owned(),
                "Sources/Kit/kit.c".to_owned(),
            ],
            resources: Vec::new(),
            deps: Vec::new(),
            settings: settings_of(&[("SWIFTPM_RESOURCE_ACCESSOR_HEADER", header)]),
        }
    };
    let driver = Arc::new(hbr_fixtures::FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                "build/Kit/Sources/Kit/Kit.o",
                hbr_fixtures::macho_object(b"Kit .m object".as_slice()).expect("fixture fits"),
            )
            .creates(
                "build/Kit/Sources/Kit/kit.o",
                hbr_fixtures::macho_object(b"Kit .c object".as_slice()).expect("fixture fits"),
            ),
    ]));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>);
    let plan = hbr_compile::target_compile_plan(&config, &target("/* accessor header v1 */\n"))
        .expect("the target plans");
    let ctx = exec::exec_ctx(&root);
    for action in &plan.actions {
        action.run(&ctx).expect("the clang action runs");
    }
    let invocations = driver.invocations();
    let objc = invocations
        .iter()
        .find(|request| request.argv.iter().any(|part| part == "Sources/Kit/Kit.m"))
        .expect("the Objective-C source compiles");
    let include = objc
        .argv
        .iter()
        .position(|part| part == "-include")
        .expect("the generated accessor header is pre-included");
    assert_eq!(
        objc.argv.get(include + 1).map(String::as_str),
        Some(header),
        "the pre-include names the generated header: {:?}",
        objc.argv
    );
    let c = invocations
        .iter()
        .find(|request| request.argv.iter().any(|part| part == "Sources/Kit/kit.c"))
        .expect("the C source compiles");
    assert!(
        !c.argv.iter().any(|part| part == "-include"),
        "a C translation unit never pre-includes the Objective-C accessor: {:?}",
        c.argv
    );

    // The header content rides the Objective-C unit's key (and only it).
    let key_of = |header_content: &str, source: &str| {
        let plan =
            hbr_compile::target_compile_plan(&config, &target(header_content)).expect("plans");
        plan.actions
            .iter()
            .find(|action| action.id().as_str().ends_with(source))
            .map(|action| action.key())
            .expect("the source has an action")
    };
    assert_ne!(
        key_of("/* accessor header v1 */\n", "Sources/Kit/Kit.m"),
        key_of("/* accessor header v2 */\n", "Sources/Kit/Kit.m"),
        "the generated header's content invalidates the Objective-C unit"
    );
    assert_eq!(
        key_of("/* accessor header v1 */\n", "Sources/Kit/kit.c"),
        key_of("/* accessor header v2 */\n", "Sources/Kit/kit.c"),
        "the C unit never consumed the header, so its key is unchanged"
    );
}

fn clang_argv(settings: &BTreeMap<String, String>) -> Vec<String> {
    clang_compile_argv(
        Path::new("/repo"),
        None,
        ClangCompilePlan {
            language: "c",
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
        },
    )
    .expect("the argv synthesizes")
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// `GCC_WARN_ABOUT_RETURN_TYPE` is an xcodebuild Enumeration setting:
// Clang.xcspec declares Values = (YES, NO, YES_ERROR) and the command-line
// args YES = (), YES_ERROR = "-Werror=return-type", NO = "-Wno-return-type".
// Xcode's setting evaluation is case-insensitive, and the checked-in
// xcodebuild oracle capture carries the same enum encoding
// (`VALIDATE_DEVELOPMENT_ASSET_PATHS: YES_ERROR`). iina's Shared.xcconfig
// sets GCC_WARN_ABOUT_RETURN_TYPE = YES_ERROR, where the old YES/NO-only
// layer failed closed HBR-0620.
#[test]
fn warning_enum_values_map_to_xcodebuild_flags() {
    let error_argv = clang_argv(&settings_of(&[("GCC_WARN_ABOUT_RETURN_TYPE", "YES_ERROR")]));
    assert!(
        error_argv.iter().any(|part| part == "-Werror=return-type"),
        "YES_ERROR is the enum's error arm: {error_argv:?}"
    );
    assert!(
        !error_argv.iter().any(|part| part == "-Wreturn-type"),
        "the error arm is not the plain warning flag: {error_argv:?}"
    );
    let lower = clang_argv(&settings_of(&[("GCC_WARN_ABOUT_RETURN_TYPE", "yes_error")]));
    assert!(
        lower.iter().any(|part| part == "-Werror=return-type"),
        "the enum values evaluate case-insensitively: {lower:?}"
    );
    let warning = clang_argv(&settings_of(&[(
        "GCC_WARN_ABOUT_RETURN_TYPE",
        "YES_WARNING",
    )]));
    assert!(
        warning.iter().any(|part| part == "-Wreturn-type"),
        "YES_WARNING is the warning arm: {warning:?}"
    );
    let aggressive = clang_argv(&settings_of(&[(
        "CLANG_WARN_UNREACHABLE_CODE",
        "YES_AGGRESSIVE",
    )]));
    assert!(
        aggressive
            .iter()
            .any(|part| part == "-Wunreachable-code-aggressive"),
        "YES_AGGRESSIVE selects the aggressive warning form: {aggressive:?}"
    );
    let bool_enum = clang_argv(&settings_of(&[("CLANG_WARN_BOOL_CONVERSION", "YES_ERROR")]));
    assert!(
        bool_enum
            .iter()
            .any(|part| part == "-Werror=bool-conversion"),
        "every warning row accepts the enum error arm: {bool_enum:?}"
    );
    let unknown = clang_compile_argv(
        Path::new("/repo"),
        None,
        ClangCompilePlan {
            language: "c",
            source: "src/a.c",
            output: "build/App/a.o",
            dep_file: "build/App/a.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings_of(&[("GCC_WARN_ABOUT_RETURN_TYPE", "banana")]),
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: LinkBackend::Ld64,
        },
    )
    .expect_err("an unknown enum value still fails closed");
    assert_eq!(unknown.diagnostic().code().to_string(), "HBR-0620");
}

// The warning-level mapping is per Clang.xcspec: only
// CLANG_WARN_UNREACHABLE_CODE declares YES_AGGRESSIVE, and Boolean warning
// settings declare only YES/NO. Values outside the row's declared set must
// fail closed instead of emitting a clang option that does not exist
// (`-Wreturn-type-aggressive` is an unknown warning option and exits 0).
#[test]
fn warning_enum_values_outside_the_row_declaration_fail_closed() {
    let aggressive_on_return = clang_compile_argv(
        Path::new("/repo"),
        None,
        ClangCompilePlan {
            language: "c",
            source: "src/a.c",
            output: "build/App/a.o",
            dep_file: "build/App/a.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings_of(&[("GCC_WARN_ABOUT_RETURN_TYPE", "YES_AGGRESSIVE")]),
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: LinkBackend::Ld64,
        },
    )
    .expect_err("YES_AGGRESSIVE is not declared for GCC_WARN_ABOUT_RETURN_TYPE");
    assert_eq!(
        aggressive_on_return.diagnostic().code().to_string(),
        "HBR-0620"
    );
    let error_on_unreachable = clang_compile_argv(
        Path::new("/repo"),
        None,
        ClangCompilePlan {
            language: "c",
            source: "src/a.c",
            output: "build/App/a.o",
            dep_file: "build/App/a.d",
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings: &settings_of(&[("CLANG_WARN_UNREACHABLE_CODE", "YES_ERROR")]),
            pch: None,
            module_files: &[],
            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: LinkBackend::Ld64,
        },
    )
    .expect_err("YES_ERROR is not declared for CLANG_WARN_UNREACHABLE_CODE");
    assert_eq!(
        error_on_unreachable.diagnostic().code().to_string(),
        "HBR-0620"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM 6.3 passes `-D DEBUG` for the debug build configuration; the
// compile stage emits the condition from the resolved `CONFIGURATION`
// when the settings do not already carry it, and never duplicates an
// explicit `DEBUG` condition (`#if DEBUG` in sentry-cocoa's
// `SentryDispatchSourceWrapper`).
#[test]
fn swift_compile_emits_the_debug_condition_for_the_debug_configuration() {
    let debug = swift_argv(&settings_of(&[("CONFIGURATION", "Debug")]));
    assert_eq!(
        debug.iter().filter(|part| *part == "-DDEBUG").count(),
        1,
        "the Debug configuration defines DEBUG: {debug:?}"
    );
    let release = swift_argv(&settings_of(&[("CONFIGURATION", "Release")]));
    assert!(
        !release.iter().any(|part| part == "-DDEBUG"),
        "the Release configuration carries no DEBUG condition: {release:?}"
    );
    let explicit = swift_argv(&settings_of(&[
        ("CONFIGURATION", "Debug"),
        ("SWIFT_ACTIVE_COMPILATION_CONDITIONS", "DEBUG OTHER"),
    ]));
    assert_eq!(
        explicit.iter().filter(|part| *part == "-DDEBUG").count(),
        1,
        "an explicit DEBUG condition is not duplicated: {explicit:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM 6.3 passes `-D SWIFT_PACKAGE` to every Swift target; the lowered
// condition reaches the swift compile plan as a single `-DSWIFT_PACKAGE`
// (PromiseKit's `CustomStringConvertible.swift` `#if !SWIFT_PACKAGE`).
#[test]
fn swift_package_condition_reaches_the_swift_compile_argv_once() {
    let explicit = swift_argv(&settings_of(&[(
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
        "SWIFT_PACKAGE DEBUG",
    )]));
    assert_eq!(
        explicit
            .iter()
            .filter(|part| *part == "-DSWIFT_PACKAGE")
            .count(),
        1,
        "the SwiftPM SWIFT_PACKAGE condition reaches swiftc: {explicit:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A hyphenated module name is mangled to a valid Swift identifier for
// `-module-name`, the output paths and the dependency `-I` search path
// (iina's `iina-cli` target; SwiftPM's c99extidentifier mangling).
#[test]
fn hyphenated_module_names_mangle_through_the_compile_plan() {
    let root = common::scratch("hm55-hyphen-module");
    exec::put(&root, "Sources/iina-cli/main.swift", "print(1)\n");
    exec::put(&root, "Sources/App/main.swift", "import iina_cli\n");
    let target = |name: &str, source: &str, deps: Vec<hbr_model::Dependency>| hbr_model::Target {
        name: name.to_owned(),
        product: hbr_model::Product::Application,
        platforms: vec![hbr_model::Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec![source.to_owned()],
        resources: Vec::new(),
        deps,
        settings: BTreeMap::new(),
    };
    let driver = Arc::new(hbr_fixtures::FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/iina_cli/Sources/iina-cli/main.o",
            hbr_fixtures::macho_object(b"iina_cli object".as_slice()).expect("fixture fits"),
        )
        .creates(
            "build/iina_cli/iina_cli.swiftmodule",
            b"iina_cli interface".to_vec(),
        )
        .creates(
            "build/App/Sources/App/main.o",
            hbr_fixtures::macho_object(b"App object".as_slice()).expect("fixture fits"),
        )
        .creates("build/App/App.swiftmodule", b"App interface".to_vec()),
    ]));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>);
    let cli = target("iina-cli", "Sources/iina-cli/main.swift", Vec::new());
    let plan = hbr_compile::target_compile_plan(&config, &cli).expect("the hyphen target plans");
    assert_eq!(
        plan.actions[0].id().as_str(),
        "swiftc:iina_cli",
        "the module action id rides the mangled module name"
    );
    assert_eq!(
        plan.objects[0].path, "build/iina_cli/Sources/iina-cli/main.o",
        "the object output path rides the mangled module name"
    );
    let ctx = exec::exec_ctx(&root);
    let before = driver.invocations().len();
    for action in &plan.actions {
        action.run(&ctx).expect("the hyphen target compiles");
    }
    let argv = driver.invocations()[before].argv.clone();
    assert!(
        argv.windows(2)
            .any(|pair| pair == ["-module-name", "iina_cli"]),
        "the hyphenated module compiles under its C-identifier name: {argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|pair| pair == ["-output-file-map", "build/iina_cli/output-file-map.json"]),
        "the output-file-map rides the mangled module name: {argv:?}"
    );

    let app = target(
        "App",
        "Sources/App/main.swift",
        vec![hbr_model::Dependency::target("iina-cli")],
    );
    let plan = hbr_compile::target_compile_plan(&config, &app).expect("the importer plans");
    let before = driver.invocations().len();
    for action in &plan.actions {
        action.run(&ctx).expect("the importer compiles");
    }
    let argv = driver.invocations()[before].argv.clone();
    assert!(
        argv.iter().any(|part| part == "-Ibuild/iina_cli"),
        "the dependency import searches the mangled module directory: {argv:?}"
    );
}
