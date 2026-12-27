//! HM-101 T2 golden coverage for the two schema-versioned reports the
//! crate emits: the `sdk-import-v1` import report and the
//! `sdk-cross-compile-v1` run report. The documents are stable JSON
//! (sorted fields, deterministic fixture bytes, portable path tokens);
//! update them only with `HBR_UPDATE_GOLDENS=1`.

use std::path::PathBuf;

use hbr_exec::ToolResponse;
use hbr_fixtures::xip::{iphoneos_sdk_tree, write_sdk_xip};
use hbr_fixtures::{FakeDriver, GoldenMode, ScriptStep, golden_check_pretty_json, macho_object};
use hbr_sdk::compile::plan;
use hbr_sdk::{
    AppleTarget, CrossCompileRequest, import_archive, run_cross_compile, write_hello_source,
};

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name)
}

/// The `sdk-import-v1` report over the canonical fixture tree matches the
/// committed golden: the fingerprint, counts and top-level names are
/// pinned byte-for-byte.
#[test]
fn the_import_report_matches_the_golden() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&archive, cache.path()).expect("the import succeeds");
    let value = report.to_json();
    golden_check_pretty_json(
        &golden_path("sdk_import_report_v1.json"),
        &value,
        GoldenMode::from_env(),
    )
    .expect("the import report matches its golden");
}

/// The `sdk-cross-compile-v1` report over the fake driver matches the
/// committed golden after the temp roots are normalized to portable
/// tokens (no absolute path ever lands in a golden).
#[test]
fn the_cross_compile_report_matches_the_golden() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source_dir = tempfile::tempdir().expect("the source dir creates");
    let work = tempfile::tempdir().expect("the work dir creates");
    let fixture = write_sdk_xip(source_dir.path(), &iphoneos_sdk_tree());
    let report = import_archive(&fixture, cache.path()).expect("the import succeeds");
    let sdk_root = cache
        .path()
        .join(&report.destination)
        .join(report.top_level[0].clone());
    let source = write_hello_source(work.path()).expect("the hello source writes");
    let output = work.path().join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let artifact = macho_object(b"hello world for an apple target").expect("the fixture builds");
    let output_relative = output
        .strip_prefix(work.path())
        .expect("the output sits under the work dir")
        .to_path_buf();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(output_relative, artifact),
    ]);
    let compiled = run_cross_compile(&compile_plan, &driver, work.path(), &output)
        .expect("the fake lane runs");

    let mut value = compiled.to_json();
    let cache_root = cache.path().display().to_string();
    let work_root = work.path().display().to_string();
    let source_root = source_dir.path().display().to_string();
    for argument in value["argv"].as_array_mut().expect("argv is a JSON array") {
        if let Some(text) = argument.as_str() {
            *argument = serde_json::Value::String(
                text.replace(&cache_root, "<cache>")
                    .replace(&work_root, "<work>")
                    .replace(&source_root, "<source>"),
            );
        }
    }
    golden_check_pretty_json(
        &golden_path("sdk_cross_compile_report_v1.json"),
        &value,
        GoldenMode::from_env(),
    )
    .expect("the cross-compile report matches its golden");
}
