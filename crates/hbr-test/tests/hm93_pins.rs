//! The HM-93 pins (`hbr-test` III — coverage and sanitizers).
//!
//! Every test quotes its acceptance pin verbatim in a comment above it
//! (ROADMAP C.5). The T2 tier replays recorded bytes: the llvm-cov JSON
//! export and the unified git diff were recorded from real tool runs on
//! the session host (see `fixtures/coverage/provenance.md` and
//! `fixtures/coverage/diff-provenance.md`); the real-tool seams (a fresh
//! `llvm-profdata merge` + `llvm-cov export`, a real `git diff` over a
//! scratch repository) run as the `corpus`-gated `#[ignore]` tests at
//! the bottom, per A.12 (CI owns the run).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hbr_compile::Sanitizer;
// The spawn seam rides only the corpus-gated T3 pins at the bottom; a
// file-level import would be dead on the featureless G7 1.90 check
// (the session-126 handoff micro-debt; the hm61 in-fn-import pattern).
#[cfg(feature = "corpus")]
use hbr_exec::{RealDriver, ToolDriver, ToolRequest};
use hbr_test::diff_coverage::{
    diff_coverage, git_diff_argv, parse_unified_diff, render_diff_coverage,
};
use hbr_test::sanitizer::{
    SanitizerSet, embed_sanitizer_runtimes, main_thread_checker_env, render_bundle_tree,
    runtime_rpath_argv, sanitizer_runtime_library,
};
use hbr_test::{
    CovSegment, CoverageExport, CoveragePrefixMap, CoverageSummary, FileCoverage, TestError,
    ThresholdPolicy, enforce_thresholds, evaluate_thresholds, line_counts, map_repo_tokens,
    parse_llvm_cov_export, render_cobertura, render_html_summary, render_lcov, render_mapped_json,
};
// The llvm-tools argv builders and profile env pairs ride only the
// corpus-gated T3 pins at the bottom (the featureless G7 1.90 check
// would see them as dead imports).
#[cfg(feature = "corpus")]
use hbr_test::{coverage_profile_env, coverage_run_env, llvm_cov_export_argv, profdata_merge_argv};

/// The recorded llvm-cov JSON export (see
/// `fixtures/coverage/provenance.md`: a real `rustc -C
/// instrument-coverage` fixture binary, run under `LLVM_PROFILE_FILE`,
/// merged with `llvm-profdata` and exported with `llvm-cov` on the
/// session host).
const RECORDED_EXPORT: &str = include_str!("../../../fixtures/coverage/llvm-cov-export.json");

/// The recorded unified diff (see `fixtures/coverage/diff-provenance.md`:
/// a real `git diff -U0 --no-color` over a scratch repository on the
/// session host).
const RECORDED_DIFF: &str = include_str!("../../../fixtures/coverage/changed.diff");

/// The work directory the recorded export's coverage mapping names (the
/// recording ran there; the prefix map maps it onto the repo token).
const RECORDED_WORK: &str = "/tmp/hm93-fixture.2CWyyW";

/// Scratch root for the pin workspaces.
fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hm93-pins-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root creates");
    root
}

/// The golden helper (update with `HBR_UPDATE_GOLDENS=1`).
fn golden(name: &str, body: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/goldens/hm93_{name}"));
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(&path, body).expect("the golden writes");
    }
    std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("the golden {name} exists (generate with HBR_UPDATE_GOLDENS=1)"))
}

/// **A1** "Coverage export for a fixture profile matches recorded
/// llvm-cov JSON mapped to repo tokens (golden)."
///
/// The recorded export parses, the recording's work directory maps onto
/// the repo token (`fixtures/coverage/fixture_main.rs`), the mapped
/// lcov render is the golden, and the cobertura/HTML renders agree with
/// the same mapped export (deterministic, repeatable).
#[test]
fn a1_fixture_profile_export_matches_recorded_json_mapped_to_repo_tokens() {
    let export = parse_llvm_cov_export(RECORDED_EXPORT).expect("the recorded export parses");
    assert_eq!(export.files.len(), 1, "the fixture's one source file");
    let mapped = map_repo_tokens(
        &export,
        &[CoveragePrefixMap::new(
            format!("{RECORDED_WORK}/src"),
            "fixtures/coverage",
        )],
    );
    assert_eq!(
        mapped.files[0].filename, "fixtures/coverage/fixture_main.rs",
        "the recording's work path maps onto the repo token"
    );

    // The pin's golden: the recorded llvm-cov JSON mapped to repo
    // tokens (the crate's mapped-JSON schema, deterministic: sorted
    // keys, no wall-clock).
    let mapped_json = render_mapped_json(&mapped).expect("the mapped render serializes");
    let recorded_json = golden("coverage_mapped.json", &format!("{mapped_json}\n"));
    assert_eq!(mapped_json, recorded_json.trim_end(), "the mapped export");
    assert!(recorded_json.contains("\"type\":\"hbr-test.coverage.mapped-v1\""));
    assert!(recorded_json.contains("\"llvm_export_version\":\"3.1.0\""));

    // The lcov render is the golden (the segment-to-line derivation is
    // the crate's documented one; the tracefile's LF/LH/FNF/FNH stay
    // self-consistent with it).
    let lcov = render_lcov(&mapped);
    let recorded = golden("coverage_lcov.txt", &format!("{lcov}\n"));
    assert_eq!(
        lcov.trim_end(),
        recorded.trim_end(),
        "the mapped lcov render"
    );

    // The summary numbers ride the export's own recorded summary (not a
    // recomputation): the fixture exercises `covered_path` and never
    // reaches `uncovered_path`, so the file is partially covered.
    let summary = &mapped.files[0].summary;
    assert!(
        summary.lines_total > 0 && summary.lines_covered < summary.lines_total,
        "the fixture is partially covered ({} of {})",
        summary.lines_covered,
        summary.lines_total
    );

    // The other renders are deterministic over the same mapped export
    // and carry the repo token.
    let cobertura = render_cobertura(&mapped);
    assert_eq!(
        cobertura,
        render_cobertura(&map_repo_tokens(
            &export,
            &[CoveragePrefixMap::new(
                format!("{RECORDED_WORK}/src"),
                "fixtures/coverage"
            )]
        )),
        "the cobertura render is deterministic"
    );
    assert!(cobertura.contains("fixtures/coverage/fixture_main.rs"));
    let html = render_html_summary(&mapped);
    assert!(html.contains("fixtures/coverage/fixture_main.rs"));
    assert_eq!(
        html,
        render_html_summary(&mapped),
        "the html render is deterministic"
    );

    // The line counts derive from the recorded segments: the fixture's
    // covered loop body (line 7) executed four times, the never-called
    // function's body carries zero counts.
    let counts = line_counts(&mapped.files[0]);
    let line7 = counts
        .iter()
        .find(|(line, _)| *line == 7)
        .expect("line 7 is executable");
    assert_eq!(
        line7.1, 4,
        "the covered_path loop body ran four times (arg 4)"
    );

    // The thresholds ride the same summary: the recorded fixture is
    // below a 100% line threshold and above a 10% one.
    let verdict = evaluate_thresholds(
        &mapped,
        &ThresholdPolicy {
            min_line_percent: 10,
            min_function_percent: 10,
        },
    )
    .expect("10% passes");
    assert!(verdict.met);
    let refused = evaluate_thresholds(
        &mapped,
        &ThresholdPolicy {
            min_line_percent: 100,
            min_function_percent: 0,
        },
    )
    .expect_err("100% line coverage refuses (the fixture never reaches its second function)");
    assert!(matches!(refused, TestError::CoverageThresholdUnmet { .. }));
    enforce_thresholds(&verdict).expect("the passing verdict enforces clean");
}

/// **A2** "Combining `ASan` and `TSan` is rejected with a typed diagnostic."
///
/// The set builder refuses every combination that puts the thread
/// sanitizer beside another sanitizer (the real clang refuses the pair
/// the same way), and the refusal maps to its registered diagnostic.
#[test]
fn a2_combining_asan_and_tsan_is_rejected_with_a_typed_diagnostic() {
    let error = SanitizerSet::from_sanitizers([Sanitizer::Address, Sanitizer::Thread])
        .expect_err("address + thread refuses");
    assert!(
        matches!(error, TestError::SanitizerExclusion { .. }),
        "the refusal is the typed exclusion"
    );
    let detail = error.to_string();
    assert!(
        detail.contains("address") && detail.contains("thread"),
        "the refusal names both conflicting sanitizers: {detail}"
    );
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().raw(), 1718, "the registered HBR-1718");
    assert!(
        !diagnostic.remediation().is_empty(),
        "the refusal carries the registry's remediation"
    );

    // The thread sanitizer refuses every companion, whatever the order.
    assert!(SanitizerSet::from_sanitizers([Sanitizer::Thread, Sanitizer::Undefined]).is_err());
    assert!(
        SanitizerSet::from_sanitizers([Sanitizer::Thread, Sanitizer::Thread]).is_ok(),
        "the thread sanitizer alone plans"
    );
    // The documented legal pair plans, and the empty set is a plan.
    let pair = SanitizerSet::from_sanitizers([Sanitizer::Address, Sanitizer::Undefined])
        .expect("address + undefined plans");
    assert_eq!(
        pair.sanitizers(),
        vec![Sanitizer::Address, Sanitizer::Undefined],
        "the set keeps the Sanitizer order"
    );
    assert!(
        SanitizerSet::from_sanitizers([])
            .expect("the empty set plans")
            .is_empty()
    );
}

/// **A3** "Sanitizer runtime libraries are embedded and rpath'd per
/// platform and SDK (golden bundle tree)."
///
/// A fixture runtime directory carries fake dylib files under the real
/// clang-rt darwin layout (`usr/lib/clang/17/lib/darwin`); the embed
/// copies the per-SDK runtime set into the test bundle's
/// `Contents/Frameworks/` and plans the `install_name_tool` rpath
/// changes; the bundle tree is the golden.
#[test]
fn a3_sanitizer_runtimes_embed_and_rpath_per_platform_and_sdk() {
    // The per-SDK runtime naming: the macOS SDK names the osx runtime,
    // the iOS simulator SDK names the iossim one (the real clang-rt
    // darwin library names).
    assert_eq!(
        sanitizer_runtime_library(Sanitizer::Address, "macosx").expect("macosx reads"),
        "libclang_rt.asan_osx_dynamic.dylib"
    );
    assert_eq!(
        sanitizer_runtime_library(Sanitizer::Address, "iphonesimulator")
            .expect("iphonesimulator reads"),
        "libclang_rt.asan_iossim_dynamic.dylib"
    );
    assert_eq!(
        sanitizer_runtime_library(Sanitizer::Undefined, "appletvsimulator")
            .expect("appletvsimulator reads"),
        "libclang_rt.ubsan_tvossim_dynamic.dylib"
    );
    assert!(
        sanitizer_runtime_library(Sanitizer::Address, "unknownsdk").is_err(),
        "an unknown SDK refuses typed"
    );

    // The fixture runtime dir: one fake runtime dylib per sanitizer,
    // under the clang resource layout.
    let work = scratch("a3");
    let darwin = work.join("usr/lib/clang/17/lib/darwin");
    std::fs::create_dir_all(&darwin).expect("the runtime dir creates");
    for name in [
        "libclang_rt.asan_osx_dynamic.dylib",
        "libclang_rt.ubsan_osx_dynamic.dylib",
    ] {
        std::fs::write(darwin.join(name), format!("fake runtime bytes: {name}"))
            .expect("the fake runtime writes");
    }

    // The bundle: the runner's Contents/MacOS executable exists (the
    // shape the ui_runner assembly produces).
    let bundle = work.join("Runner.xctest");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).expect("the bundle creates");
    let executable = bundle.join("Contents/MacOS/Runner");
    std::fs::write(&executable, b"fake mach-o bytes").expect("the executable writes");

    let set = SanitizerSet::from_sanitizers([Sanitizer::Address, Sanitizer::Undefined])
        .expect("the legal pair plans");
    let report = embed_sanitizer_runtimes(&work, "macosx", &set, &bundle).expect("the embed runs");
    assert_eq!(report.entries.len(), 2, "one embed entry per sanitizer");

    // The embedded bytes are the source's bytes (a real copy).
    let embedded = bundle.join("Contents/Frameworks/libclang_rt.asan_osx_dynamic.dylib");
    let expected = b"fake runtime bytes: libclang_rt.asan_osx_dynamic.dylib".to_vec();
    assert_eq!(
        std::fs::read(&embedded).expect("the embed copies"),
        expected,
        "the runtime embeds verbatim"
    );

    // The rpath plan: one -add_rpath for the bundle's Frameworks dir
    // and one -change per embedded library — the old operand is the
    // runtime's toolchain source path (the load path the binary's
    // LC_LOAD records), the new operand the @rpath spelling (the
    // install_name_tool form the macOS lane runs).
    let argvs = runtime_rpath_argv(&executable, &report);
    assert_eq!(
        argvs.len(),
        3,
        "one -add_rpath plus one -change per library"
    );
    assert_eq!(
        argvs[0],
        vec![
            "install_name_tool".to_owned(),
            "-add_rpath".to_owned(),
            "@executable_path/../Frameworks".to_owned(),
            executable.display().to_string(),
        ],
        "the rpath addition names the bundle-relative Frameworks dir"
    );
    assert_eq!(argvs[1][0].as_str(), "install_name_tool");
    assert_eq!(
        argvs[1][1].as_str(),
        "-change",
        "the change rides install_name_tool"
    );
    assert_eq!(
        argvs[1][3].as_str(),
        "@rpath/libclang_rt.asan_osx_dynamic.dylib",
        "the new install name rides @rpath"
    );

    // The golden bundle tree: the runner bundle after the embed (the
    // paths sorted, the embedded runtimes listed).
    let tree = render_bundle_tree(&bundle).expect("the bundle walks");
    let recorded = golden("sanitizer_bundle_tree.txt", &format!("{tree}\n"));
    assert_eq!(
        tree.trim_end(),
        recorded.trim_end(),
        "the golden bundle tree"
    );

    // A runtime missing from the resource dir refuses typed before any
    // copy (fail-closed: a sanitizer build without its runtime is a
    // link-time crash, not a warning).
    let lone = SanitizerSet::from_sanitizers([Sanitizer::Thread]).expect("thread alone plans");
    let error = embed_sanitizer_runtimes(&work, "macosx", &lone, &bundle)
        .expect_err("the tsan runtime is not in the fixture dir");
    assert!(matches!(error, TestError::SanitizerRuntimeMissing { .. }));

    // The Main Thread Checker injection plans the DYLD_INSERT_LIBRARIES
    // environment pair the test environment carries.
    let env = main_thread_checker_env(&PathBuf::from(
        "/Applications/Xcode.app/Contents/Developer/usr/lib/libMainThreadChecker.dylib",
    ));
    assert_eq!(
        env,
        vec![(
            "DYLD_INSERT_LIBRARIES".to_owned(),
            "/Applications/Xcode.app/Contents/Developer/usr/lib/libMainThreadChecker.dylib"
                .to_owned()
        )]
    );
}

/// **A4** "Diff coverage reports only changed lines from a given git
/// diff (fixture)."
///
/// The recorded diff parses into the changed-line set; a coverage
/// export over the same file reports only the changed lines (the
/// unchanged covered lines contribute nothing); the git base argv is
/// the documented form.
#[test]
fn a4_diff_coverage_reports_only_changed_lines_from_a_given_git_diff() {
    let changed = parse_unified_diff(RECORDED_DIFF).expect("the recorded diff parses");
    let lib_lines: BTreeSet<u32> = changed
        .changed_lines("lib.txt")
        .expect("lib.txt is in the diff")
        .iter()
        .copied()
        .collect();
    assert_eq!(lib_lines, BTreeSet::from([2, 3, 6]), "the +side lines");

    // The coverage side: a synthetic export over lib.txt — lines 1..=6
    // executable, lines 1/3/4 covered (the same shape the llvm-cov
    // export carries for a partially covered file).
    let export = lib_txt_export(&[1, 3, 4]);
    let report = diff_coverage(&export, &changed);
    assert_eq!(report.changed_lines, 3, "only the changed lines count");
    assert_eq!(
        report.covered_changed_lines, 1,
        "line 3 is the only changed line the profile covered"
    );
    let file = &report.files[0];
    assert_eq!(file.file, "lib.txt");
    assert_eq!(file.changed_lines, 3);
    assert_eq!(file.covered_changed_lines, 1);

    // The unchanged covered lines (1, 4) contribute nothing: the
    // report's percentage over ALL lines would be 3/6, the diff
    // coverage is 1/3.
    assert_eq!(
        report.changed_line_percent(),
        33,
        "1 of 3 changed lines, floored"
    );

    // The JSON render is deterministic and carries the same numbers.
    let rendered = render_diff_coverage(&report);
    assert_eq!(
        rendered,
        render_diff_coverage(&diff_coverage(&export, &changed))
    );
    assert!(rendered.contains("\"changed_lines\":3"));

    // The git base argv is the documented form (the real run is the
    // corpus-gated test below).
    assert_eq!(
        git_diff_argv("HEAD~1"),
        vec!["git", "diff", "-U0", "--no-color", "HEAD~1"]
    );

    // A malformed diff refuses typed: a hunk header outside a file
    // section has no owner.
    let error = parse_unified_diff("@@ -1,2 +1,2 @@\n-x\n+y\n").expect_err("no file section");
    assert!(matches!(error, TestError::DiffUnreadable { .. }));
    assert_eq!(
        error.diagnostic().code().raw(),
        1721,
        "the registered HBR-1721"
    );
}

/// A synthetic [`CoverageExport`] over `lib.txt`: the given lines
/// covered, the rest executable but uncovered (the segment shape the
/// llvm-cov export carries: one counted segment per line region).
#[must_use]
pub fn lib_txt_export(covered: &[u32]) -> CoverageExport {
    let mut segments = Vec::new();
    for line in 1u32..=6 {
        let count = u64::from(covered.contains(&line));
        segments.push(CovSegment {
            line,
            col: 1,
            count,
            has_count: true,
            is_region_entry: true,
            is_gap_region: false,
        });
        segments.push(CovSegment {
            line,
            col: 20,
            count: 0,
            has_count: false,
            is_region_entry: false,
            is_gap_region: false,
        });
    }
    let lines_total = 6;
    let lines_covered = covered.len() as u64;
    CoverageExport {
        version: "synthetic".to_owned(),
        files: vec![FileCoverage {
            filename: "lib.txt".to_owned(),
            segments,
            summary: CoverageSummary {
                lines_covered,
                lines_total,
                functions_covered: lines_covered,
                functions_total: lines_total,
                regions_covered: lines_covered,
                regions_total: lines_total,
            },
        }],
        totals: None,
    }
}

/// The real llvm-cov seam (A1, T3 real): compiles the checked-in
/// fixture source with `rustc -C instrument-coverage`, runs it under
/// `LLVM_PROFILE_FILE`, merges the profraw through the crate's own
/// `profdata_merge_argv` and exports through `llvm_cov_export_argv`
/// with the real `RealDriver`, then asserts the fresh export — mapped
/// through the same prefix map — equals the recorded fixture's mapped
/// export. Needs the pinned toolchain's llvm-tools (`rustup component
/// add llvm-tools-preview`); CI owns the run.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real llvm-tools: needs llvm-profdata/llvm-cov; run with --ignored"]
fn a1_real_export_matches_the_recorded_fixture_through_the_prefix_map() {
    let work = scratch("a1-real");
    let src = work.join("src");
    std::fs::create_dir_all(&src).expect("the src dir creates");
    let source = include_str!("../../../fixtures/coverage/fixture_main.rs");
    std::fs::write(src.join("fixture_main.rs"), source).expect("the fixture source writes");

    let driver = RealDriver::new();
    // The pinned toolchain's llvm-tools (the same ones that recorded
    // the fixture).
    let sysroot = tool_sysroot(&driver);
    let profdata_tool = sysroot.join("lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-profdata");
    let cov_tool = sysroot.join("lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-cov");
    assert!(
        profdata_tool.is_file() && cov_tool.is_file(),
        "llvm-tools live in the pinned toolchain (llvm-tools-preview)"
    );

    let binary = work.join("fixture_bin");
    let compile = ToolRequest::new(
        &[
            "rustc",
            "--edition",
            "2021",
            "-C",
            "instrument-coverage",
            "-o",
            binary.to_str().expect("the binary path spells"),
            "src/fixture_main.rs",
        ],
        work.clone(),
        "hm93-fixture-compile",
    )
    .with_env(host_env(&work.join("tmp")));
    driver.run(&compile).expect("the fixture compiles");

    // The run under the hermetic profile path the coverage lane plans.
    let profile_dir = work.join("profiles");
    std::fs::create_dir_all(&profile_dir).expect("the profile dir creates");
    let (name, value) = coverage_profile_env(&profile_dir);
    assert_eq!(name, "LLVM_PROFILE_FILE");
    let profraw = PathBuf::from(&value);
    let run = driver
        .run(
            &ToolRequest::new(
                &[binary.to_str().expect("the binary path spells"), "4"],
                work.clone(),
                "hm93-fixture-run",
            )
            .with_env(coverage_run_env(host_env(&work.join("tmp")), &profile_dir)),
        )
        .expect("the fixture runs");
    assert_eq!(run.exit, 0, "the fixture run exits clean");
    assert!(profraw.is_file(), "LLVM_PROFILE_FILE materialized {value}");

    // The merge and the export ride the crate's own argv planners.
    let profdata = work.join("fixture.profdata");
    let merge_argv = profdata_merge_argv(&profdata_tool, &[profraw], &profdata);
    let merge_refs: Vec<&str> = merge_argv.iter().map(String::as_str).collect();
    driver
        .run(
            &ToolRequest::new(&merge_refs, work.clone(), "hm93-profdata-merge")
                .with_env(host_env(&work.join("tmp"))),
        )
        .expect("llvm-profdata merges");
    assert!(profdata.is_file(), "the merged profile materializes");

    let export_argv = llvm_cov_export_argv(&cov_tool, &binary, &profdata);
    let export_refs: Vec<&str> = export_argv.iter().map(String::as_str).collect();
    let response = driver
        .run(
            &ToolRequest::new(&export_refs, work.clone(), "hm93-llvm-cov-export")
                .with_env(host_env(&work.join("tmp"))),
        )
        .expect("llvm-cov exports");
    let fresh = String::from_utf8_lossy(&response.stdout);

    // The fresh export parses, maps through the same prefix map (the
    // fresh work dir onto the recorded token) and equals the recorded
    // fixture's mapped export (same source, same toolchain, same run:
    // the same segments and the same summary).
    let fresh_export = parse_llvm_cov_export(&fresh).expect("the fresh export parses");
    let fresh_mapped = map_repo_tokens(
        &fresh_export,
        &[CoveragePrefixMap::new(
            format!("{}/src", work.to_str().expect("the work path spells")),
            "fixtures/coverage",
        )],
    );
    let recorded = parse_llvm_cov_export(RECORDED_EXPORT).expect("the recorded export parses");
    let recorded_mapped = map_repo_tokens(
        &recorded,
        &[CoveragePrefixMap::new(
            format!("{RECORDED_WORK}/src"),
            "fixtures/coverage",
        )],
    );
    assert_eq!(
        fresh_mapped.files, recorded_mapped.files,
        "the real export matches the recorded fixture through the prefix map"
    );
}

/// The real git seam (A4, T3 real): builds a scratch repository, runs
/// the crate's `git_diff_argv` form through the real driver and parses
/// the changed lines. Needs a host git; CI owns the run.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real git: needs a host git; run with --ignored"]
fn a4_real_git_diff_reports_the_changed_lines() {
    let work = scratch("a4-real");
    let run = |argv: &[&str]| -> Vec<u8> {
        let driver = RealDriver::new();
        let response = driver
            .run(
                &ToolRequest::new(argv, work.clone(), "hm93-git")
                    .with_env(host_env(&work.join("tmp"))),
            )
            .expect("git runs");
        response.stdout
    };
    run(&["git", "init", "-q"]);
    run(&["git", "config", "user.email", "fixture@example.invalid"]);
    run(&["git", "config", "user.name", "hm93"]);
    std::fs::write(work.join("lib.txt"), "a\nb\nc\nd\ne\n").expect("the base writes");
    run(&["git", "add", "lib.txt"]);
    run(&["git", "commit", "-qm", "base"]);
    std::fs::write(work.join("lib.txt"), "a\nB2\nc\nD2\ne\nf\n").expect("the edit writes");

    let argv = git_diff_argv("HEAD");
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let stdout = run(&refs);
    let changed =
        parse_unified_diff(&String::from_utf8_lossy(&stdout)).expect("the real diff parses");
    let lines: BTreeSet<u32> = changed
        .changed_lines("lib.txt")
        .expect("lib.txt changed")
        .iter()
        .copied()
        .collect();
    assert_eq!(
        lines,
        BTreeSet::from([2, 4, 6]),
        "the real git diff's +side lines"
    );
}

/// The pinned toolchain's sysroot (the llvm-tools live under it).
// Corpus-gated with its callers: the featureless G7 1.90 check would
// see it as dead code.
#[cfg(feature = "corpus")]
fn tool_sysroot(driver: &dyn ToolDriver) -> PathBuf {
    let response = driver
        .run(
            &ToolRequest::new(
                &["rustc", "--print", "sysroot"],
                std::env::temp_dir(),
                "hm93-sysroot",
            )
            .with_env(host_env(&std::env::temp_dir())),
        )
        .expect("rustc answers");
    let text = String::from_utf8_lossy(&response.stdout).trim().to_owned();
    PathBuf::from(text)
}

/// The §6 env the spawns carry: the host PATH (the rustup shims and
/// git live on it) through the sanctioned [`hbr_exec::EnvPolicy`]
/// scrub, over the scratch tmp dir.
// Corpus-gated with its callers (the G7 1.90 dead-code check).
#[cfg(feature = "corpus")]
fn host_env(tmp_root: &Path) -> std::collections::BTreeMap<String, String> {
    let mut raw = std::collections::BTreeMap::new();
    raw.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    hbr_exec::EnvPolicy::from_env(&raw, tmp_root).scrub()
}
