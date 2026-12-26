//! HM-24 pin tests (milestones/HM-24.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, on the real seams — the
//! settings-driven clang factory over the [`hbr_fixtures::FakeDriver`]
//! script (T2), the `.d` re-plan loop, and the real-clang two-root R0 run
//! feature-gated for CI (T3).
//!
//! Plan pins (milestones/HM-24.md, Acceptance pins):
//! - A1: "Compile keys include toolchain fingerprint, normalized argv, and
//!   sorted input digests; a body-only edit changes only that file's compile
//!   key."
//! - A2: "argv contains no absolute checkout path; prefix maps are present."
//! - A3: "Object files are byte-identical when built from two checkout roots
//!   (T2 fake, T3 real)."
//! - A4: "A PCH invalidates dependents exactly when the prefix header or its
//!   includes change."

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    ClangCompilePlan, ClangUnit, CompileConfig, PchInput, PchUnit, clang_action,
    clang_compile_argv, normalize_depfile, parse_tool_diagnostics, pch_action, source_language,
};
use hbr_diag::Severity;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::Action as _;

/// The deterministic object bytes the fake clang emits (T2 A3 payload).
fn object_bytes(stem: &str) -> Vec<u8> {
    hbr_fixtures::macho_object(format!("{stem} text section").as_bytes()).expect("payload fits")
}

/// One clang unit for `src/<source>` with the given header inputs.
fn unit(source: &str, headers: &[&str], settings: BTreeMap<String, String>) -> ClangUnit {
    let stem = Path::new(source)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(source);
    ClangUnit {
        module_name: "app".to_owned(),
        source: format!("src/{source}"),
        headers: headers.iter().map(|h| (*h).to_owned()).collect(),
        settings,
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

/// Writes the fixture tree: two independent TUs plus two headers.
fn fixture(root: &Path) {
    exec::put(
        root,
        "src/main.c",
        "#include \"header.h\"\nint main(void) { return 0; }\n",
    );
    exec::put(root, "src/other.c", "int other(void) { return 1; }\n");
    exec::put(root, "header.h", "#define H 0\n");
    exec::put(root, "include/extra.h", "#define EXTRA 1\n");
}

/// The fake clang: one step per TU (matched by the synthesized argv through
/// the relative `-MF` path — the script pins the factory's own synthesis),
/// creating the object and the `.d` the real tool would.
fn clang_script(root: &Path, tus: &[(&str, &str)]) -> FakeDriver {
    let mut steps = Vec::new();
    for (source, deps) in tus {
        let stem = Path::new(source)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(source);
        let dep_line = if deps.is_empty() {
            format!("build/app/{stem}.o: src/{source}\n")
        } else {
            format!("build/app/{stem}.o: src/{source} {deps}\n")
        };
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
                .creates(root.join(format!("build/app/{stem}.o")), object_bytes(stem))
                .creates(
                    root.join(format!("build/app/{stem}.d")),
                    dep_line.into_bytes(),
                ),
        );
    }
    FakeDriver::new(steps)
}

/// HM-24 A1: "Compile keys include toolchain fingerprint, normalized argv,
/// and sorted input digests; a body-only edit changes only that file's
/// compile key."
///
/// Through the HM-24 synthesis path: the fingerprint rides the key builder,
/// the argv is normalized (repo-relative now), the header inputs are a
/// sorted map, a body-only edit moves exactly one key, and a settings edit
/// moves every key whose argv the setting feeds.
#[test]
fn a1_compile_keys_carry_fingerprint_argv_and_sorted_input_digests() {
    let root = common::scratch("a1");
    fixture(&root);
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(clang_script(
        &root,
        &[("main.c", "header.h"), ("other.c", "")],
    ));
    let mut config = common::config(&root, Arc::clone(&driver));

    let settings = || {
        BTreeMap::from([
            (
                "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                "APP=1".to_owned(),
            ),
            ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
        ])
    };
    let keys = |config: &CompileConfig| -> BTreeMap<String, String> {
        ["main.c", "other.c"]
            .iter()
            .map(|source| {
                let action = clang_action(config, &unit(source, &["header.h"], settings()))
                    .expect("unit builds");
                (action.id().as_str().to_owned(), action.key().to_string())
            })
            .collect()
    };

    // The toolchain fingerprint is part of the key preimage (A1).
    let before = keys(&config);
    config.toolchain_fingerprint = "another-toolchain".to_owned();
    let refingerprinted = keys(&config);
    for id in ["clang:src/main.c", "clang:src/other.c"] {
        assert_ne!(
            before[id], refingerprinted[id],
            "the fingerprint change moves every compile key (A1)"
        );
    }
    config = common::config(&root, Arc::clone(&driver));

    // Input digest order is irrelevant: the inputs are a sorted map (A1).
    let one = clang_action(
        &config,
        &unit("main.c", &["header.h", "include/extra.h"], settings()),
    )
    .expect("unit builds");
    let two = clang_action(
        &config,
        &unit("main.c", &["include/extra.h", "header.h"], settings()),
    )
    .expect("unit builds");
    assert_eq!(
        one.key(),
        two.key(),
        "header order does not change the key (A1)"
    );

    // A body-only edit changes only that file's compile key (A1).
    let before_edit = keys(&config);
    exec::put(&root, "src/main.c", "int main(void) { return 41; }\n");
    let after_edit = keys(&config);
    assert_ne!(
        before_edit["clang:src/main.c"], after_edit["clang:src/main.c"],
        "the edited file's key moves (A1)"
    );
    assert_eq!(
        before_edit["clang:src/other.c"], after_edit["clang:src/other.c"],
        "the untouched file keeps its key (A1)"
    );
    exec::put(
        &root,
        "src/main.c",
        "#include \"header.h\"\nint main(void) { return 0; }\n",
    );

    // A settings edit moves every key the synthesized argv feeds (A1: the
    // argv is part of the preimage).
    let before_settings = keys(&config);
    let changed = || {
        BTreeMap::from([
            (
                "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                "APP=2".to_owned(),
            ),
            ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
        ])
    };
    let after_settings: BTreeMap<String, String> = ["main.c", "other.c"]
        .iter()
        .map(|source| {
            let action = clang_action(&config, &unit(source, &["header.h"], changed()))
                .expect("unit builds");
            (action.id().as_str().to_owned(), action.key().to_string())
        })
        .collect();
    for id in ["clang:src/main.c", "clang:src/other.c"] {
        assert_ne!(
            before_settings[id], after_settings[id],
            "the define change moves the synthesized argv and the key (A1)"
        );
    }
}

/// HM-24 A2: "argv contains no absolute checkout path; prefix maps are
/// present."
///
/// The synthesized argv is repo-relative (the driver runs with `cwd =`
/// `root`), so no element outside the prefix-map flags carries the checkout
/// path; both prefix maps are present, and the key's normalized argv has
/// the checkout path nowhere at all.
#[test]
fn a2_argv_has_no_absolute_checkout_path_and_prefix_maps_are_present() {
    let root = common::scratch("a2");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let action = clang_action(
        &config,
        &unit(
            "main.c",
            &["header.h"],
            BTreeMap::from([("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned())]),
        ),
    )
    .expect("unit builds");

    let root_text = root.to_str().expect("utf-8 root");
    let prefix_map_element = |element: &str| {
        element.starts_with("-ffile-prefix-map=") || element.starts_with("-fdebug-prefix-map=")
    };
    assert!(
        action
            .argv()
            .iter()
            .any(|a| a.starts_with("-ffile-prefix-map=")),
        "the file prefix map is present (A2): {:?}",
        action.argv()
    );
    assert!(
        action
            .argv()
            .iter()
            .any(|a| a.starts_with("-fdebug-prefix-map=")),
        "the debug prefix map is present (A2): {:?}",
        action.argv()
    );
    for element in action.argv().iter().filter(|a| !prefix_map_element(a)) {
        assert!(
            !element.contains(root_text),
            "no absolute checkout path outside the prefix maps (A2): {element}"
        );
        assert!(
            !element.starts_with('/'),
            "the synthesized argv is repo-relative (A2): {element}"
        );
    }

    // The key's normalized argv has the checkout path nowhere at all.
    for element in action.normalized_argv() {
        assert!(
            !element.contains(root_text),
            "the normalized argv has no checkout path (A2): {element}"
        );
    }

    // The PCH action's argv obeys the same rule (A2); the prefix header
    // must exist for the plan-time digest.
    exec::put(&root, "src/prefix.h", "#define P 1\n");
    let pch_unit = PchUnit {
        module_name: "app".to_owned(),
        prefix_header: "src/prefix.h".to_owned(),
        headers: Vec::new(),
        out_pch: "build/app/app.pch".to_owned(),
        dep_file: "build/app/app.pch.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        settings: BTreeMap::new(),

        overlay: None,
    };
    let pch = pch_action(&config, &pch_unit).expect("pch unit builds");
    for element in pch.argv().iter().filter(|a| !prefix_map_element(a)) {
        assert!(
            !element.contains(root_text),
            "the PCH argv is repo-relative outside the maps (A2): {element}"
        );
    }
}

/// HM-24 A3: "Object files are byte-identical when built from two checkout
/// roots (T2 fake, T3 real)."
///
/// T2 fake: the same fixture content at two checkout roots produces equal
/// keys, equal argv and equal object payloads through the fake clang script.
#[test]
fn a3_objects_are_byte_identical_when_built_from_two_checkout_roots() {
    let root_a = common::scratch("a3-a");
    let root_b = common::scratch("a3-b");
    fixture(&root_a);
    fixture(&root_b);
    let script_a: Arc<dyn hbr_exec::ToolDriver> =
        Arc::new(clang_script(&root_a, &[("main.c", "header.h")]));
    let script_b: Arc<dyn hbr_exec::ToolDriver> =
        Arc::new(clang_script(&root_b, &[("main.c", "header.h")]));
    let config_a = common::config(&root_a, Arc::clone(&script_a));
    let config_b = common::config(&root_b, Arc::clone(&script_b));
    let ctx_a = exec::exec_ctx(&root_a);
    let ctx_b = exec::exec_ctx(&root_b);

    let action_a =
        clang_action(&config_a, &unit("main.c", &["header.h"], BTreeMap::new())).expect("builds");
    let action_b =
        clang_action(&config_b, &unit("main.c", &["header.h"], BTreeMap::new())).expect("builds");
    assert_eq!(
        action_a.key(),
        action_b.key(),
        "identical inputs from two roots key identically (A3)"
    );
    // The executed argv is identical outside the prefix-map flags (which
    // carry their own checkout root by design), and the normalized argv —
    // prefix maps included — is byte-equal.
    let relative_argv = |argv: &[String]| -> Vec<String> {
        argv.iter()
            .filter(|a| {
                !a.starts_with("-ffile-prefix-map=") && !a.starts_with("-fdebug-prefix-map=")
            })
            .cloned()
            .collect()
    };
    assert_eq!(
        relative_argv(action_a.argv()),
        relative_argv(action_b.argv()),
        "the synthesized argv is repo-relative and root-free (A3)"
    );
    assert_eq!(
        action_a.normalized_argv(),
        action_b.normalized_argv(),
        "the normalized argv (maps rewritten) is equal across roots (A3)"
    );
    let out_a = action_a.run(&ctx_a).expect("fake clang run at root a");
    let out_b = action_b.run(&ctx_b).expect("fake clang run at root b");
    assert_eq!(
        out_a.payload, out_b.payload,
        "the object bytes are identical from both roots (A3)"
    );
}

/// HM-24 A3, T3 real: "Object files are byte-identical when built from two
/// checkout roots (T2 fake, T3 real)."
///
/// Real toolchain tier (`#[cfg(feature = "corpus")] #[ignore]` per A.12,
/// never a session gate): compiles the same fixture with the host's real
/// `clang` through the factory and the [`hbr_exec::RealDriver`] and asserts
/// the two object files are byte-identical. Needs a host clang; CI owns the
/// run.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host clang; run with --ignored"]
fn a3_real_objects_are_byte_identical_from_two_roots_with_real_clang() {
    let root_a = common::scratch("a3-real-a");
    let root_b = common::scratch("a3-real-b");
    fixture(&root_a);
    fixture(&root_b);
    let driver = Arc::new(hbr_exec::RealDriver::new());
    let config_a = common::config(
        &root_a,
        Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
    );
    let config_b = common::config(
        &root_b,
        Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
    );
    let ctx_a = exec::exec_ctx(&root_a);
    let ctx_b = exec::exec_ctx(&root_b);
    let action_a =
        clang_action(&config_a, &unit("main.c", &["header.h"], BTreeMap::new())).expect("builds");
    let action_b =
        clang_action(&config_b, &unit("main.c", &["header.h"], BTreeMap::new())).expect("builds");
    let out_a = action_a.run(&ctx_a).expect("real clang run at root a");
    let out_b = action_b.run(&ctx_b).expect("real clang run at root b");
    assert_eq!(
        out_a.payload, out_b.payload,
        "real clang emits byte-identical objects from two roots (A3 T3)"
    );
}

/// HM-24 A4: "A PCH invalidates dependents exactly when the prefix header or
/// its includes change."
///
/// The PCH action keys on the prefix header plus its discovered includes
/// (the `.d` loop); dependents embed the PCH action key in their own key, so
/// the dependent moves exactly when the PCH does, and the PCH moves exactly
/// when the prefix header or its includes change.
#[test]
fn a4_pch_invalidates_dependents_exactly_when_prefix_header_or_includes_change() {
    let root = common::scratch("a4");
    exec::put(
        &root,
        "src/prefix.h",
        "#include \"nested.h\"\n#define P 1\n",
    );
    exec::put(&root, "src/nested.h", "#define N 1\n");
    exec::put(&root, "src/unrelated.h", "#define U 1\n");
    exec::put(&root, "src/main.c", "int main(void) { return P; }\n");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));

    let pch_unit = |headers: &[&str]| PchUnit {
        module_name: "app".to_owned(),
        prefix_header: "src/prefix.h".to_owned(),
        headers: headers.iter().map(|h| (*h).to_owned()).collect(),
        out_pch: "build/app/app.pch".to_owned(),
        dep_file: "build/app/app.pch.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        settings: BTreeMap::new(),

        overlay: None,
    };
    let pch_key_of = |headers: &[&str]| -> String {
        pch_action(&config, &pch_unit(headers))
            .expect("pch unit builds")
            .key()
            .to_string()
    };
    // The dependent embeds the PCH action key planned for the same header
    // state (the `.d` re-plan loop hands both over together).
    let dep_key_of = |headers: &[&str]| -> String {
        let pch = pch_action(&config, &pch_unit(headers)).expect("pch unit builds");
        let mut dependent = unit("main.c", &[], BTreeMap::new());
        dependent.pch = Some(PchInput {
            path: "build/app/app.pch".to_owned(),
            key: pch.key(),
        });
        clang_action(&config, &dependent)
            .expect("dependent builds")
            .key()
            .to_string()
    };

    // Round 1: first build — includes unknown.
    let (pch1, dep1) = (pch_key_of(&[]), dep_key_of(&[]));
    // Round 2: the PCH's `.d` discovers nested.h — both re-plan.
    let (pch2, dep2) = (pch_key_of(&["src/nested.h"]), dep_key_of(&["src/nested.h"]));
    assert_ne!(pch1, pch2, "a discovered include moves the PCH key (A4)");
    assert_ne!(dep1, dep2, "the dependent moves when the PCH moves (A4)");

    // Round 3: a prefix header edit moves the PCH and its dependent.
    exec::put(
        &root,
        "src/prefix.h",
        "#include \"nested.h\"\n#define P 2\n",
    );
    let (pch3, dep3) = (pch_key_of(&["src/nested.h"]), dep_key_of(&["src/nested.h"]));
    assert_ne!(pch2, pch3, "a prefix header edit moves the PCH key (A4)");
    assert_ne!(dep2, dep3, "a prefix header edit moves the dependent (A4)");

    // Round 4: an unrelated header edit moves neither.
    exec::put(&root, "src/unrelated.h", "#define U 2\n");
    let (pch4, dep4) = (pch_key_of(&["src/nested.h"]), dep_key_of(&["src/nested.h"]));
    assert_eq!(
        pch3, pch4,
        "an unrelated header edit keeps the PCH key (A4)"
    );
    assert_eq!(
        dep3, dep4,
        "an unrelated header edit keeps the dependent (A4)"
    );

    // Round 5: the dependent's own body edit moves only the dependent.
    exec::put(&root, "src/main.c", "int main(void) { return 41; }\n");
    let (pch5, dep5) = (pch_key_of(&["src/nested.h"]), dep_key_of(&["src/nested.h"]));
    assert_eq!(pch4, pch5, "a body edit keeps the PCH key (A4)");
    assert_ne!(dep4, dep5, "a body edit moves the dependent (A4)");
}

/// HM-24 A4 (run seam): the PCH action invokes `clang -x c-header` through
/// the driver and emits the precompiled-header bytes.
#[test]
fn pch_action_runs_through_the_driver_seam_and_emits_its_bytes() {
    let root = common::scratch("pch-run");
    exec::put(&root, "src/prefix.h", "#define P 1\n");
    let script: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["clang", "-x", "c-header"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(root.join("build/app/app.pch"), b"pch bytes".to_vec()),
    ]));
    let config = common::config(&root, Arc::clone(&script));
    let pch_unit = PchUnit {
        module_name: "app".to_owned(),
        prefix_header: "src/prefix.h".to_owned(),
        headers: Vec::new(),
        out_pch: "build/app/app.pch".to_owned(),
        dep_file: "build/app/app.pch.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        settings: BTreeMap::new(),

        overlay: None,
    };
    let action = pch_action(&config, &pch_unit).expect("pch unit builds");
    let ctx = exec::exec_ctx(&root);
    let output = action.run(&ctx).expect("fake clang pch run succeeds");
    assert_eq!(output.payload, b"pch bytes".to_vec());

    // The PCH's `.d` feeds the re-plan loop like a TU's does (A4).
    let dep_text = "build/app/app.pch: src/prefix.h src/nested.h\n";
    let tokens: Vec<String> = normalize_depfile(dep_text, &root)
        .expect("the PCH dep file normalizes")
        .iter()
        .map(|token| token.as_str().to_owned())
        .collect();
    assert_eq!(tokens, vec!["src/nested.h", "src/prefix.h"]);
}

/// HM-24 scope (argv synthesis): the factory maps the model settings onto
/// the scope's flag set — `-x` per language, `-target`/`-arch`, defines,
/// include paths, standards, `-fmodules`, optimization, `-g`, both prefix
/// maps, `-MD -MF` — with `-std` routed per language family and the R0
/// date-time flags always strict.
/// The settings-rich map the synthesis tests share.
fn scope_settings() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
            "APP=1 \"MODE=two words\"".to_owned(),
        ),
        (
            "HEADER_SEARCH_PATHS".to_owned(),
            "include include/cxx".to_owned(),
        ),
        ("OTHER_CFLAGS".to_owned(), "-fno-exceptions".to_owned()),
        (
            "OTHER_CPLUSPLUSFLAGS".to_owned(),
            "-fcxx-exceptions".to_owned(),
        ),
        ("C_LANGUAGE_STANDARD".to_owned(), "gnu17".to_owned()),
        (
            "CLANG_CXX_LANGUAGE_STANDARD".to_owned(),
            "gnu++20".to_owned(),
        ),
        ("CLANG_ENABLE_MODULES".to_owned(), "YES".to_owned()),
        ("GCC_OPTIMIZATION_LEVEL".to_owned(), "2".to_owned()),
        (
            "GCC_GENERATE_DEBUGGING_SYMBOLS".to_owned(),
            "YES".to_owned(),
        ),
    ])
}

#[test]
fn scope_argv_synthesis_maps_settings_onto_the_scope_flag_set() {
    let root = Path::new("/hbr-scope-root");
    let settings = scope_settings();
    let argv = clang_compile_argv(
        root,
        Some(Path::new("/hbr-sdk-root")),
        ClangCompilePlan {
            language: "c",
            source: "src/main.c",
            output: "build/app/main.o",
            dep_file: "build/app/main.d",
            triple: &format!("arm64-apple-macos{}", "13.0"),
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
    )
    .expect("argv synthesizes");
    assert_eq!(argv[0], "clang");
    let flag = |name: &str| argv.iter().any(|a| a == name);
    let has = |needle: &str| argv.iter().any(|a| a.contains(needle));
    assert!(
        argv.iter().any(|a| a == "-x"),
        "-x is synthesized: {argv:?}"
    );
    assert!(has("arm64-apple-macos13.0"), "-target is synthesized");
    assert!(flag("arm64"), "-arch is synthesized");
    assert!(has("-isysroot"), "-isysroot comes from the probed SDK root");
    assert!(has("-DAPP=1"), "defines are synthesized");
    assert!(has("-DMODE=two words"), "quoted define values survive");
    assert!(has("-Iinclude"), "include paths are synthesized");
    assert!(flag("-fno-exceptions"), "OTHER_CFLAGS ride verbatim");
    assert!(
        !flag("-fcxx-exceptions"),
        "OTHER_CPLUSPLUSFLAGS skip C units"
    );
    assert!(has("-std=gnu17"), "the C standard is synthesized");
    assert!(!has("gnu++20"), "the C++ standard skips C units");
    assert!(
        flag("-fmodules"),
        "-fmodules comes from CLANG_ENABLE_MODULES"
    );
    assert!(has("-O2"), "the optimization level is synthesized");
    assert!(flag("-g"), "-g comes from GCC_GENERATE_DEBUGGING_SYMBOLS");
    assert!(
        flag("-Wdate-time") && flag("-Werror=date-time"),
        "R0 date-time strict mode"
    );
    assert!(flag("-MD"), "-MD is synthesized");
    assert!(has("-MF"), "-MF is synthesized");
}

#[test]
fn scope_cxx_and_pch_synthesis_rides_the_language_families() {
    let root = Path::new("/hbr-scope-root");
    let settings = scope_settings();
    let cxx_argv = clang_compile_argv(
        root,
        None,
        ClangCompilePlan {
            language: "c++",
            source: "src/main.cpp",
            output: "build/app/main.o",
            dep_file: "build/app/main.d",
            triple: &format!("arm64-apple-macos{}", "13.0"),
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
    )
    .expect("argv synthesizes");
    assert!(cxx_argv.iter().any(|a| a.contains("-std=gnu++20")));
    assert!(cxx_argv.iter().any(|a| a == "-fcxx-exceptions"));
    assert!(
        !cxx_argv.iter().any(|a| a.contains("-isysroot")),
        "no SDK root means no -isysroot"
    );

    // A PCH-using unit rides -include-pch after the output.
    let pch_argv = clang_compile_argv(
        root,
        None,
        ClangCompilePlan {
            language: "c",
            source: "src/main.c",
            output: "build/app/main.o",
            dep_file: "build/app/main.d",
            triple: &format!("arm64-apple-macos{}", "13.0"),
            arch: "arm64",
            min_os: "13.0",
            settings: &settings,
            pch: Some("build/app/app.pch"),
            module_files: &[],

            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: hbr_compile::LinkBackend::Ld64,
        },
    )
    .expect("argv synthesizes");
    let position = pch_argv
        .iter()
        .position(|a| a == "-include-pch")
        .expect("-include-pch is synthesized");
    assert_eq!(pch_argv[position + 1], "build/app/app.pch");
}

/// HM-24 scope (language routing): `-x` derives from the source extension
/// and unknown types fail closed (§1 non-goals).
#[test]
fn scope_source_language_routes_the_extension_set() {
    assert_eq!(source_language("src/a.c"), Some("c"));
    assert_eq!(source_language("src/a.cc"), Some("c++"));
    assert_eq!(source_language("src/a.cpp"), Some("c++"));
    assert_eq!(source_language("src/a.cxx"), Some("c++"));
    assert_eq!(source_language("src/a.m"), Some("objective-c"));
    assert_eq!(source_language("src/a.mm"), Some("objective-c++"));
    assert_eq!(
        source_language("src/a.swift"),
        None,
        "swift never routes to clang"
    );
    assert_eq!(source_language("src/a.storyboard"), None);
}

/// HM-24 scope (diagnostics): clang stderr parses into typed `Diagnostic`s
/// with spans, severities and repo-relative span files.
#[test]
fn scope_clang_stderr_parses_into_diagnostics_with_spans() {
    let root = common::scratch("diag");
    let stderr = "src/main.c:3:9: error: use of undeclared identifier 'x'\n\
                  src/main.c:4:5: warning: unused variable 'y' [-Wunused-variable]\n\
                  src/main.c:5:1: note: did you mean 'z'?\n\
                  src/main.mm:1:1: fatal error: module not found\n";
    let diagnostics = parse_tool_diagnostics(stderr, &root);
    assert_eq!(diagnostics.len(), 4, "every diagnostic line parses");
    assert_eq!(diagnostics[0].severity(), Severity::Error);
    assert!(diagnostics[0].message().contains("undeclared identifier"));
    assert_eq!(diagnostics[1].severity(), Severity::Warning);
    assert_eq!(diagnostics[2].severity(), Severity::Note);
    assert_eq!(
        diagnostics[3].severity(),
        Severity::Error,
        "fatal error is error severity"
    );
    let label = &diagnostics[0].labels()[0];
    assert_eq!(
        label.span.file, "src/main.c",
        "the span file is repo-relative"
    );
    assert_eq!(label.span.start.line, 3);
    assert_eq!(label.span.start.column, 9);
    for diagnostic in &diagnostics {
        assert!(
            diagnostic.message().contains("compile tool"),
            "parsed diagnostics carry the tool-diagnostic framing"
        );
    }

    // Unparsable lines ride as notes on the nearest preceding diagnostic.
    let stderr = "src/main.c:1:1: error: boom\nsome extra context line\n";
    let diagnostics = parse_tool_diagnostics(stderr, &root);
    assert_eq!(diagnostics.len(), 1);
    assert!(
        diagnostics[0]
            .notes()
            .iter()
            .any(|note| note.contains("extra context")),
        "unparsable lines become notes"
    );

    // Absolute span files under the root normalize; outside paths stay.
    let stderr = format!(
        "{}/src/main.c:1:1: error: boom\n/etc/passwd:9:9: error: nope\n",
        root.display()
    );
    let diagnostics = parse_tool_diagnostics(&stderr, &root);
    assert_eq!(diagnostics[0].labels()[0].span.file, "src/main.c");
    assert_eq!(diagnostics[1].labels()[0].span.file, "/etc/passwd");
}

/// HM-24 scope (fragments): every clang action emits a
/// `compile_commands.json` fragment for HM-106 to aggregate.
#[test]
fn scope_clang_actions_emit_compile_commands_fragments() {
    let root = common::scratch("cdb");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let action = clang_action(&config, &unit("main.c", &["header.h"], BTreeMap::new()))
        .expect("unit builds");
    let fragment = action.compile_command();
    assert_eq!(fragment.arguments, action.argv().to_vec());
    assert_eq!(fragment.file, root.join("src/main.c").display().to_string());
    assert_eq!(fragment.directory, root.display().to_string());
    let json = fragment.to_json_string();
    assert!(json.starts_with("{\"directory\":"));
    assert!(json.contains("\"arguments\""));
    assert!(
        json.contains("\"file\""),
        "the fragment is a compile_commands entry: {json}"
    );
}

/// HM-24 scope (failure diagnostics): a failed clang run surfaces `HBR-0606`
/// with the parsed tool diagnostics (spans included) as related diagnostics.
#[test]
fn scope_failed_clang_runs_attach_parsed_diagnostics() {
    let root = common::scratch("fail-diag");
    exec::put(&root, "src/main.c", "int main(void) { return x; }\n");
    let script: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["clang"],
        ToolResponse::plain(
            1,
            Vec::new(),
            b"src/main.c:1:25: error: use of undeclared identifier 'x'\n".to_vec(),
        ),
    )]));
    let config = common::config(&root, Arc::clone(&script));
    let action = clang_action(&config, &unit("main.c", &[], BTreeMap::new())).expect("builds");
    let ctx = exec::exec_ctx(&root);
    let diagnostic = action
        .run(&ctx)
        .expect_err("non-zero exit fails the action");
    assert_eq!(diagnostic.code().to_string(), "HBR-0606");
    let related = diagnostic.related();
    assert_eq!(
        related.len(),
        1,
        "the parsed tool diagnostic rides as related"
    );
    assert_eq!(related[0].labels()[0].span.file, "src/main.c");
    assert_eq!(related[0].labels()[0].span.start.line, 1);
    assert_eq!(related[0].labels()[0].span.start.column, 25);
}

/// HM-24 wiring: `target_compile_actions` lowers a target whose settings
/// declare a prefix header into one PCH action plus PCH-using clang units,
/// and the target's settings reach the synthesized keys.
#[test]
fn wiring_prefix_header_lowers_into_a_pch_action_and_pch_using_units() {
    let root = common::scratch("wiring");
    exec::put(&root, "src/prefix.h", "#define P 1\n");
    exec::put(&root, "src/main.c", "int main(void) { return P; }\n");
    exec::put(&root, "src/other.c", "int other(void) { return 2; }\n");
    let target = || hbr_model::Target {
        name: "App".to_owned(),
        product: hbr_model::Product::Application,
        platforms: vec![hbr_model::Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["src/main.c".to_owned(), "src/other.c".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([
            ("GCC_PREFIX_HEADER".to_owned(), "src/prefix.h".to_owned()),
            (
                "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                "APP=1".to_owned(),
            ),
        ]),
    };
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let actions = hbr_compile::target_compile_actions(&config, &target()).expect("target lowers");
    let ids: Vec<String> = actions.iter().map(|a| a.id().as_str().to_owned()).collect();
    assert_eq!(
        ids,
        vec![
            "clang:src/main.c".to_owned(),
            "clang:src/other.c".to_owned(),
            "pch:App".to_owned(),
        ],
        "one PCH action joins the per-source clang actions, sorted by id"
    );

    // The settings reached the synthesized keys: dropping the define moves
    // every clang key, and dropping the prefix header drops the PCH action.
    let keys_with = |target: &hbr_model::Target| -> Vec<String> {
        hbr_compile::target_compile_actions(&config, target)
            .expect("lowers")
            .iter()
            .map(|a| a.key().to_string())
            .collect()
    };
    let mut no_define = target();
    no_define.settings.remove("GCC_PREPROCESSOR_DEFINITIONS");
    assert_ne!(
        keys_with(&target()),
        keys_with(&no_define),
        "the target settings reach the synthesized argv (A1)"
    );

    let mut no_prefix = target();
    no_prefix.settings.remove("GCC_PREFIX_HEADER");
    let ids_plain: Vec<String> = hbr_compile::target_compile_actions(&config, &no_prefix)
        .expect("lowers")
        .iter()
        .map(|a| a.id().as_str().to_owned())
        .collect();
    assert!(
        ids_plain.iter().all(|id| !id.starts_with("pch:")),
        "no prefix header means no PCH action: {ids_plain:?}"
    );
}
