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

use hbr_compile::{ClangUnit, SwiftCompilePlan, clang_action, swift_compile_argv};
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
