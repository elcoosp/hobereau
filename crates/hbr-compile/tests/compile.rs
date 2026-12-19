//! HM-09 clang/compile contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A1: "A header edit invalidates exactly the dependent translation units'
//!   keys and no others (fake-tool test)."
//! - A3: "Compile keys include toolchain fingerprint, normalized argv, and
//!   sorted input digests; a body-only edit changes only that file's compile
//!   key."
//! - Also: error paths pin §8 diagnostics (HBR-0601/0606/0607) and the
//!   target wiring pins the model consumption ("the graph, compile, link
//!   and bundle crates consume ONLY the model", §5.6).

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_compile::{
    ClangCompilePlan, ClangUnit, clang_action, clang_compile_argv, normalize_depfile,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::Action as _;

/// Builds the fake clang script: one step per translation unit, matched by
/// the synthesized argv through the `-MF` dep path (the script pins the
/// factory's own synthesis), creating the object and the `.d` the real
/// tool would.
fn clang_script(root: &std::path::Path, tus: &[(&str, &str, &str)]) -> FakeDriver {
    let mut steps = Vec::new();
    for (source, stem, deps) in tus {
        let dep_line = if deps.is_empty() {
            format!("build/app/{stem}.o: src/{source}\n")
        } else {
            format!("build/app/{stem}.o: src/{source} {deps}\n")
        };
        let dep_text = dep_line;
        let argv = clang_compile_argv(
            root,
            None,
            ClangCompilePlan {
                language: "c",
                source: &format!("src/{source}"),
                output: &format!("build/app/{stem}.o"),
                dep_file: &format!("build/app/{stem}.d"),
                triple: &format!("arm64-apple-macos{}", "13.0"),
                arch: "arm64",
                min_os: "13.0",
                settings: &BTreeMap::new(),
                pch: None,
                module_files: &[],

                framework_dirs: &[],
                overlay: None,
                swift_header: None,
                link_backend: hbr_compile::LinkBackend::Ld64,
            },
        )
        .expect("argv synthesizes");
        let end = argv
            .iter()
            .position(|element| element == "-MF")
            .expect("-MF is synthesized")
            + 2;
        let pattern: Vec<&str> = argv[..end].iter().map(String::as_str).collect();
        steps.push(
            ScriptStep::new(&pattern, ToolResponse::plain(0, Vec::new(), Vec::new()))
                .creates(
                    root.join(format!("build/app/{stem}.o")),
                    format!("{stem} object bytes").into_bytes(),
                )
                .creates(
                    root.join(format!("build/app/{stem}.d")),
                    dep_text.into_bytes(),
                ),
        );
    }
    FakeDriver::new(steps)
}

/// One clang unit for `src/<source>` with the given header inputs.
fn unit(_root: &std::path::Path, source: &str, headers: &[&str]) -> ClangUnit {
    let stem = std::path::Path::new(source)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(source);
    ClangUnit {
        module_name: "app".to_owned(),
        source: format!("src/{source}"),
        headers: headers.iter().map(|h| (*h).to_owned()).collect(),
        settings: BTreeMap::new(),
        pch: None,
        out_object: format!("build/app/{stem}.o"),
        dep_file: format!("build/app/{stem}.d"),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        modules: Vec::new(),
        swift_header: None,
        overlay: None,
    }
}

/// Writes the three-source fixture tree with two independent headers.
fn fixture(root: &std::path::Path, header_body: &str) {
    exec::put(
        root,
        "src/main.c",
        &format!("#include \"header.h\"\nint main(void) {{ return {header_body}; }}\n"),
    );
    exec::put(root, "src/other.c", "int other(void) { return 1; }\n");
    exec::put(
        root,
        "src/third.c",
        "#include \"other.h\"\nint third(void) { return 2; }\n",
    );
    exec::put(root, "header.h", &format!("#define H {header_body}\n"));
    exec::put(root, "other.h", "#define OTHER 2\n");
}

/// The .d contents the fake clang script writes, per TU.
fn dep_texts() -> [(&'static str, &'static str); 3] {
    [
        ("main", "build/app/main.o: src/main.c header.h\n"),
        ("other", "build/app/other.o: src/other.c\n"),
        ("third", "build/app/third.o: src/third.c other.h\n"),
    ]
}

#[test]
fn a1_header_edit_invalidates_exactly_the_dependent_translation_units() {
    let root = common::scratch("a1");
    fixture(&root, "0");
    let tus: [(&str, &str, &str); 3] = [
        ("main.c", "main", "header.h"),
        ("other.c", "other", ""),
        ("third.c", "third", "other.h"),
    ];
    let driver = Arc::new(clang_script(&root, &tus));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>);
    let ctx = exec::exec_ctx(&root);

    // First build: headers are unknown before any tool ran, so the units
    // key on their sources only; run() makes the fake clang emit the .d.
    let first: Vec<_> = tus
        .iter()
        .map(|(source, _, _)| {
            clang_action(&config, &unit(&root, source, &[])).expect("unit builds")
        })
        .collect();
    for action in &first {
        action.run(&ctx).expect("first fake clang run succeeds");
    }

    // The .d normalization loop: read the emitted dep files and feed the
    // discovered header inputs into the second plan (§6.2).
    let mut headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (stem, text) in dep_texts() {
        let file = std::fs::read_to_string(root.join(format!("build/app/{stem}.d")))
            .expect("fake clang wrote the dep file");
        assert_eq!(file, text, "the fake clang .d output is deterministic");
        let tokens = normalize_depfile(&file, &root).expect("dep file normalizes");
        assert!(
            tokens
                .iter()
                .all(|t| !t.as_str().starts_with('/') && !t.as_str().contains("..")),
            "every dep path normalizes to a repo-relative token"
        );
        headers.insert(
            format!("{stem}.c"),
            tokens
                .iter()
                .map(|t| t.as_str().to_owned())
                .filter(|t| {
                    std::path::Path::new(t.as_str())
                        .extension()
                        .is_some_and(|e| e == "h")
                })
                .collect(),
        );
    }
    assert_eq!(
        headers["main.c"],
        vec!["header.h".to_owned()],
        "the .d lists header.h for main.c only"
    );
    assert!(
        headers["other.c"].is_empty(),
        "other.c depends on no header"
    );

    let key_of = |headers_of: &dyn Fn(&str) -> Vec<String>| -> BTreeMap<String, String> {
        tus.iter()
            .map(|(source, _, _)| {
                let action = clang_action(
                    &config,
                    &unit(
                        &root,
                        source,
                        &headers_of(source)
                            .iter()
                            .map(String::as_str)
                            .collect::<Vec<_>>(),
                    ),
                )
                .expect("unit builds");
                (action.id().as_str().to_owned(), action.key().to_string())
            })
            .collect()
    };

    let round1 = key_of(&|stem| headers[stem].clone());

    // A header edit: exactly the dependent TUs' keys change, "and no others".
    exec::put(&root, "header.h", "#define H 999\n");

    let round2 = key_of(&|stem| headers[stem].clone());
    let main_id = "clang:src/main.c";
    let other_id = "clang:src/other.c";
    let third_id = "clang:src/third.c";
    assert_ne!(
        round1[main_id], round2[main_id],
        "the header edit invalidates the dependent TU (A1)"
    );
    assert_eq!(
        round1[other_id], round2[other_id],
        "the independent TU keeps its key (A1: no others)"
    );
    assert_eq!(
        round1[third_id], round2[third_id],
        "a TU depending on a different header keeps its key (A1)"
    );
}

#[test]
fn a3_keys_include_fingerprint_normalized_argv_and_sorted_input_digests() {
    let root_a = common::scratch("a3-a");
    let root_b = common::scratch("a3-b");
    fixture(&root_a, "0");
    fixture(&root_b, "0");
    let driver = Arc::new(FakeDriver::new(Vec::new()));
    let mut config = common::config(
        &root_a,
        Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
    );

    let main_a =
        clang_action(&config, &unit(&root_a, "main.c", &["header.h"])).expect("unit builds");

    // Same fixture content at a different checkout root: the argv holds
    // root-absolute paths, so equal keys prove argv normalization (A3).
    let config_b = common::config(
        &root_b,
        Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
    );
    let main_b =
        clang_action(&config_b, &unit(&root_b, "main.c", &["header.h"])).expect("unit builds");
    assert_eq!(
        main_a.key(),
        main_b.key(),
        "identical inputs from two different roots produce equal keys (normalized argv)"
    );

    // The toolchain fingerprint is part of the key preimage (A3).
    let before = main_a.key().to_string();
    config.toolchain_fingerprint = "another-toolchain".to_owned();
    let refp = clang_action(&config, &unit(&root_a, "main.c", &["header.h"])).expect("unit builds");
    assert_ne!(
        before,
        refp.key().to_string(),
        "fingerprint changes the key"
    );

    // Input digest order is irrelevant: the (PathToken, digest) inputs are
    // a BTreeMap, so sorted (A3).
    let one = clang_action(&config, &unit(&root_a, "main.c", &["header.h", "other.h"]))
        .expect("unit builds");
    let two = clang_action(&config, &unit(&root_a, "main.c", &["other.h", "header.h"]))
        .expect("unit builds");
    assert_eq!(one.key(), two.key(), "header order does not change the key");

    // A body-only edit changes only that file's compile key (A3).
    let keys = |config: &hbr_compile::CompileConfig| -> BTreeMap<String, String> {
        ["main.c", "other.c", "third.c"]
            .iter()
            .map(|source| {
                let action =
                    clang_action(config, &unit(&root_a, source, &[])).expect("unit builds");
                (action.id().as_str().to_owned(), action.key().to_string())
            })
            .collect()
    };
    let before_edit = keys(&config);
    exec::put(&root_a, "src/main.c", "int main(void) { return 41; }\n");
    let after_edit = keys(&config);
    let main_id = "clang:src/main.c".to_owned();
    assert_ne!(
        before_edit[&main_id], after_edit[&main_id],
        "the edited file's compile key changes (A3)"
    );
    for id in ["clang:src/other.c", "clang:src/third.c"] {
        assert_eq!(
            before_edit[id], after_edit[id],
            "only the edited file's key changes (A3: {id})"
        );
    }
}

#[test]
fn tool_failure_missing_output_and_unmatched_argv_are_hbr_diagnostics() {
    let root = common::scratch("errors");
    exec::put(&root, "src/main.c", "int main(void) { return 0; }\n");
    let ctx = exec::exec_ctx(&root);

    // Exit != 0 → HBR-0606 (§8: compile tool invocation failed).
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["clang"],
        ToolResponse::plain(1, Vec::new(), b"error: something failed".to_vec()),
    )]);
    let config = common::config(&root, Arc::new(failing));
    let action = clang_action(&config, &unit(&root, "main.c", &[])).expect("unit builds");
    let diagnostic = action
        .run(&ctx)
        .expect_err("non-zero exit fails the action");
    assert_eq!(diagnostic.code().to_string(), "HBR-0606");
    assert!(diagnostic.message().contains("clang"));

    // Exit 0 but no output file at the declared path → HBR-0607.
    let silent = FakeDriver::new(vec![ScriptStep::new(
        &["clang"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]);
    let config = common::config(&root, Arc::new(silent));
    let action = clang_action(&config, &unit(&root, "main.c", &[])).expect("unit builds");
    let diagnostic = action
        .run(&ctx)
        .expect_err("missing output fails the action");
    assert_eq!(diagnostic.code().to_string(), "HBR-0607");

    // Unmatched argv → the driver's HBR-0301 surfaces unchanged (§5.4).
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let action = clang_action(&config, &unit(&root, "main.c", &[])).expect("unit builds");
    let diagnostic = action.run(&ctx).expect_err("unmatched argv fails the test");
    assert_eq!(diagnostic.code().to_string(), "HBR-0301");
    assert!(
        diagnostic
            .context()
            .get("detail")
            .is_some_and(|detail| detail.contains("argv diff")),
        "the driver's argv diff rides the detail context (§5.4)"
    );
}

#[test]
fn run_invokes_the_tool_with_a_scrubbed_section_6_env() {
    let root = common::scratch("env");
    exec::put(&root, "src/main.c", "int main(void) { return 0; }\n");
    let driver = Arc::new(clang_script(&root, &[("main.c", "main", "")]));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>);
    let action = clang_action(&config, &unit(&root, "main.c", &[])).expect("unit builds");
    let ctx = exec::exec_ctx(&root);
    action.run(&ctx).expect("fake clang run succeeds");

    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "exactly one tool invocation");
    let env = &invocations[0].env;
    assert_eq!(
        env.get("LANG").map(String::as_str),
        Some("C"),
        "§6 forces LANG=C"
    );
    assert_eq!(env.get("ZERO_AR_DATE").map(String::as_str), Some("1"));
    assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin:/bin"));
    assert_eq!(
        env.get("TMPDIR").map(String::as_str),
        Some(ctx.scratch_dir.display().to_string().as_str()),
        "TMPDIR is redirected under the build scratch (§6, §7)"
    );
    assert!(!env.contains_key("HOME"), "everything else is stripped");
    assert!(
        invocations[0]
            .argv
            .iter()
            .any(|a| a.starts_with("-fdebug-prefix-map=")),
        "clang compiles carry the §6.2 debug prefix map: {:?}",
        invocations[0].argv
    );
}

#[test]
fn a3_action_output_payload_is_the_object_file_bytes() {
    let root = common::scratch("payload");
    exec::put(&root, "src/main.c", "int main(void) { return 0; }\n");
    let driver = Arc::new(clang_script(&root, &[("main.c", "main", "")]));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>);
    let action = clang_action(&config, &unit(&root, "main.c", &[])).expect("unit builds");
    let ctx = exec::exec_ctx(&root);
    let output = action.run(&ctx).expect("fake clang run succeeds");
    assert_eq!(
        output.payload,
        b"main object bytes".to_vec(),
        "the action output is the compile product's bytes"
    );
}

#[test]
fn target_compile_actions_partition_sources_and_reject_unknown_types() {
    use hbr_model::{Platform, Product, Target};

    let root = common::scratch("target");
    exec::put(&root, "Sources/App/main.swift", "let main = 1\n");
    exec::put(
        &root,
        "Sources/App/legacy.c",
        "int legacy(void) { return 1; }\n",
    );
    let target = Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec![
            "Sources/App/main.swift".to_owned(),
            "Sources/App/legacy.c".to_owned(),
        ],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::new(),
    };
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let actions = hbr_compile::target_compile_actions(&config, &target)
        .expect("the target lowers into compile actions");
    let ids: Vec<String> = actions.iter().map(|a| a.id().as_str().to_owned()).collect();
    assert_eq!(
        ids,
        vec!["clang:Sources/App/legacy.c", "swiftc:HelloApp"],
        "one clang action per C source plus ONE module action for the swift \
         sources (HM-25: a batch/WMO compile is one invocation per module), \
         sorted, extension-routed"
    );

    // Unknown source types fail closed (§1: "delegate or reject with a typed
    // diagnostic; never silently skip").
    let mut storyboard_target = target.clone();
    storyboard_target
        .sources
        .push("Resources/Story.storyboard".to_owned());
    let Err(error) = hbr_compile::target_compile_actions(&config, &storyboard_target) else {
        panic!("storyboards are rejected in phase 1")
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0609");
    assert!(error.diagnostic().message().contains("Story.storyboard"));

    // Missing sources fail closed at plan time (HBR-0601).
    let mut ghost_target = target.clone();
    ghost_target.sources = vec!["Sources/App/ghost.c".to_owned()];
    let Err(error) = hbr_compile::target_compile_actions(&config, &ghost_target) else {
        panic!("missing sources cannot be digested")
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0601");
}
