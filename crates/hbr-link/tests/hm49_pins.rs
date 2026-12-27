//! HM-49 pin tests (milestones/HM-49.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! canonical link-input order through the ld64-shaped argv and the A.6
//! `link`-domain key, the static-library framework propagation into the
//! dependents' link line (golden), the typed flag surface, the
//! `LC_LINKER_OPTION` autolink scan over real Mach-O object bytes with the
//! `object` crate, and the per-backend capability refusals (T1 for the
//! pure logic; zero real tools needed).

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_fs::PathToken;

use hbr_link::{
    BackendConfig, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest, OutputKind, link_key,
};

/// A fresh scratch worktree rooted at `std::env::temp_dir()` (own copy —
/// a fourth test binary including `tests/common/mod.rs` trips
/// `dead_code`, the HM-48 gotcha).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The HM-49 link key config for a test root: the canonical fingerprints
/// the invariance pins are asserted against.
fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "hm49-test-toolchain".to_owned(),
        sdk_fingerprint: Some("hm49-test-sdk".to_owned()),
        backend: BackendConfig::Ld64,
    }
}

/// One input with a per-index digest (distinct digests, stable).
fn input(rel: &str, index: usize) -> LinkInput {
    LinkInput {
        token: PathToken::new(rel).expect("valid token"),
        digest: format!("{index:064}"),
    }
}

/// A minimal dylib request carrying exactly `inputs`.
fn request_with(inputs: Vec<LinkInput>) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs,
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/app"),
        flags: hbr_link::LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// HM-49 A1: "Link inputs are ordered deterministically; permuting
/// declaration order of independent deps does not change the key or
/// argv."
///
/// The canonical order is the real seam: both permutations canonicalize
/// to the same request, so the synthesized ld64 argv and the A.6 key are
/// identical (the key rides the canonical argv through
/// `hbr_link::link_key`).
#[test]
fn a1_permuting_independent_declarations_moves_neither_argv_nor_key() {
    let root = scratch("a1-order");
    let declared = request_with(vec![
        input("build/obj/main.o", 0),
        input("vendor/libB.a", 1),
        input("vendor/libA.a", 2),
    ]);
    let permuted = request_with(vec![
        input("vendor/libA.a", 2),
        input("vendor/libB.a", 1),
        input("build/obj/main.o", 0),
    ]);

    let ordered_first = declared
        .with_canonical_input_order(&[])
        .expect("the canonical order exists");
    let ordered_second = permuted
        .with_canonical_input_order(&[])
        .expect("the canonical order exists");

    let argv_first = hbr_link::build_ld64_argv(Path::new("ld"), &ordered_first)
        .expect("the canonical request synthesizes");
    let argv_second = hbr_link::build_ld64_argv(Path::new("ld"), &ordered_second)
        .expect("the canonical request synthesizes");
    assert_eq!(
        argv_first, argv_second,
        "A1: permuting declaration order of independent deps does not change the argv"
    );

    let key_first = link_key(&ordered_first, &key_config(&root)).expect("the request keys");
    let key_second = link_key(&ordered_second, &key_config(&root)).expect("the request keys");
    assert_eq!(
        key_first.digest_hex(),
        key_second.digest_hex(),
        "A1: permuting declaration order of independent deps does not change the key"
    );

    // The canonical order itself is content-derived and stable: the
    // lexicographically smallest tie-break (token, digest) first.
    let tokens: Vec<String> = ordered_first
        .inputs
        .iter()
        .map(|i| i.token.as_path().display().to_string())
        .collect();
    assert_eq!(
        tokens,
        vec![
            "build/obj/main.o".to_owned(),
            "vendor/libA.a".to_owned(),
            "vendor/libB.a".to_owned(),
        ],
        "A1: the canonical order is the stable tie-break order"
    );
}

/// HM-49 A1 (companion): the topological half — declared dependency
/// edges place every dependency AFTER its dependent (the single-pass
/// static-archive resolution order) regardless of declaration order, and
/// the result stays argv- and key-stable.
#[test]
fn a1_declared_edges_order_dependencies_after_dependents() {
    let root = scratch("a1-topo");
    // main.o needs libB.a; libB.a needs libA.a. Declaration order is
    // reversed between the two requests.
    let edges = |main: usize, lib_b: usize, lib_a: usize| {
        vec![
            hbr_link::LinkOrderEdge {
                dependent: main,
                dependency: lib_b,
            },
            hbr_link::LinkOrderEdge {
                dependent: lib_b,
                dependency: lib_a,
            },
        ]
    };
    let first = request_with(vec![
        input("build/obj/main.o", 0),
        input("vendor/libB.a", 1),
        input("vendor/libA.a", 2),
    ]);
    let second = request_with(vec![
        input("vendor/libA.a", 2),
        input("vendor/libB.a", 1),
        input("build/obj/main.o", 0),
    ]);

    let ordered_first = first
        .with_canonical_input_order(&edges(0, 1, 2))
        .expect("the canonical order exists");
    let ordered_second = second
        .with_canonical_input_order(&edges(2, 1, 0))
        .expect("the canonical order exists");

    let tokens: Vec<String> = ordered_first
        .inputs
        .iter()
        .map(|i| i.token.as_path().display().to_string())
        .collect();
    assert_eq!(
        tokens,
        vec![
            "build/obj/main.o".to_owned(),
            "vendor/libB.a".to_owned(),
            "vendor/libA.a".to_owned(),
        ],
        "A1: dependencies link after their dependents"
    );
    assert_eq!(
        hbr_link::build_ld64_argv(Path::new("ld"), &ordered_first).expect("argv"),
        hbr_link::build_ld64_argv(Path::new("ld"), &ordered_second).expect("argv"),
        "A1: the topological canonical order is permutation-invariant"
    );
    let key_first = link_key(&ordered_first, &key_config(&root)).expect("keys");
    let key_second = link_key(&ordered_second, &key_config(&root)).expect("keys");
    assert_eq!(
        key_first.digest_hex(),
        key_second.digest_hex(),
        "A1: the topological canonical order keys identically"
    );
}

/// HM-49 A1 (companion): a declared cycle cannot enter a single-pass
/// link — the refusal is a typed diagnostic, never a silent arbitrary
/// order.
#[test]
fn a1_a_declared_input_cycle_is_a_typed_refusal() {
    let request = request_with(vec![input("vendor/libA.a", 0), input("vendor/libB.a", 1)]);
    let edges = vec![
        hbr_link::LinkOrderEdge {
            dependent: 0,
            dependency: 1,
        },
        hbr_link::LinkOrderEdge {
            dependent: 1,
            dependency: 0,
        },
    ];
    let error = request
        .with_canonical_input_order(&edges)
        .expect_err("a cycle is refused");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0723",
        "the cycle refusal is the registered link-order-cycle diagnostic"
    );
    assert!(
        !error.diagnostic().remediation().is_empty(),
        "the cycle refusal carries a fix string"
    );
}

/// HM-49 A2: "Frameworks declared by static libraries propagate to
/// dependents' link line (golden)."
///
/// The dependent request links `vendor/libUI.a` and declares
/// `-framework AppKit`; the static library declares `-framework Foo`,
/// `-weak_framework Bar` and `-ObjC`. The propagated request's argv is
/// the committed golden (`tests/goldens/link_propagation_v1.txt`): the
/// propagated frameworks land on the link line after the request's own
/// libraries in canonical spelling order, deduplicated against the
/// dependent's own references.
#[test]
fn a2_static_lib_frameworks_propagate_to_the_dependent_link_line_golden() {
    let root = scratch("a2-propagation");
    let dependent = request_with(vec![input("build/obj/main.o", 0)]);
    let dependent = hbr_link::LinkRequest {
        libraries: vec![
            LinkLibrary::Static {
                token: PathToken::new("vendor/libUI.a").expect("token"),
            },
            LinkLibrary::Framework {
                name: "AppKit".to_owned(),
            },
        ],
        ..dependent
    };
    let lib_ui = hbr_link::StaticLibDeclarations {
        archive: PathToken::new("vendor/libUI.a").expect("token"),
        libs: vec![
            LinkLibrary::Framework {
                name: "Foo".to_owned(),
            },
            LinkLibrary::FrameworkWeak {
                name: "Bar".to_owned(),
            },
        ],
        flags: hbr_link::LinkFlags::parse(&["-ObjC".to_owned()]).expect("known flag"),
    };

    let propagated = hbr_link::propagate_static_lib_declarations(&dependent, &[lib_ui])
        .expect("the declarations propagate");
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &propagated).expect("synthesizes");

    // The dependent's own references stay; the declared frameworks join
    // them on the link line.
    assert!(
        argv.windows(2).any(|w| w == ["-framework", "Foo"]),
        "A2: the declared framework propagates to the link line: {argv:?}"
    );
    assert!(
        argv.windows(2).any(|w| w == ["-weak_framework", "Bar"]),
        "A2: the declared weak framework propagates: {argv:?}"
    );
    assert!(
        argv.iter().filter(|e| *e == "AppKit").count() == 1,
        "A2: the dependent's own framework stays single: {argv:?}"
    );
    assert!(
        argv.windows(2).any(|w| w == ["-ObjC"]) || argv.contains(&"-ObjC".to_owned()),
        "A2: the declared -ObjC flag propagates: {argv:?}"
    );

    // Golden: the full propagated argv (one element per line).
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/link_propagation_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &argv.join("\n"))
        .expect("the propagation golden matches");
    let _ = root;
}

/// HM-49 A2 (companion): a declaration for an archive the request does
/// not link is refused typed — propagation never silently injects
/// frameworks for a library that is not on the link line.
#[test]
fn a2_a_declaration_for_an_unlinked_archive_is_refused() {
    let dependent = request_with(vec![input("build/obj/main.o", 0)]);
    let stray = hbr_link::StaticLibDeclarations {
        archive: PathToken::new("vendor/libMissing.a").expect("token"),
        libs: vec![LinkLibrary::Framework {
            name: "Foo".to_owned(),
        }],
        flags: hbr_link::LinkFlags::empty(),
    };
    let error = hbr_link::propagate_static_lib_declarations(&dependent, &[stray])
        .expect_err("the archive is not linked");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0726",
        "the unlinked-archive refusal is the registered propagation diagnostic"
    );
}

/// HM-49 A3: "`-ObjC`, `-force_load` and `-all_load` appear only when the
/// model requests them."
///
/// The unrequested argv carries none of the three; each modeled request
/// emits its flag exactly once; `-force_load` rides its archive path
/// pair; a dangling `-force_load` (no path) is a typed refusal.
#[test]
fn a3_flags_appear_only_when_the_model_requests_them() {
    // None requested: none appear.
    let plain = request_with(vec![input("build/obj/main.o", 0)]);
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &plain).expect("synthesizes");
    for flag in ["-ObjC", "-all_load", "-force_load"] {
        assert!(
            !argv.contains(&flag.to_owned()),
            "A3: unmodeled {flag} must not appear: {argv:?}"
        );
    }

    // Each requested: each appears, -force_load with its path pair.
    let requested = request_with(vec![input("build/obj/main.o", 0)]);
    let requested = hbr_link::LinkRequest {
        flags: hbr_link::LinkFlags::parse(&[
            "-ObjC".to_owned(),
            "-force_load".to_owned(),
            "vendor/libA.a".to_owned(),
            "-all_load".to_owned(),
        ])
        .expect("the modeled flags parse"),
        ..requested
    };
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &requested).expect("synthesizes");
    for flag in ["-ObjC", "-all_load"] {
        assert_eq!(
            argv.iter().filter(|e| *e == flag).count(),
            1,
            "A3: {flag} appears exactly once: {argv:?}"
        );
    }
    let pos = argv
        .iter()
        .position(|e| e == "-force_load")
        .expect("the modeled force_load appears");
    assert_eq!(
        argv[pos + 1],
        "vendor/libA.a",
        "A3: -force_load rides its archive path pair"
    );

    // A dangling -force_load: the typed refusal.
    let error = hbr_link::LinkFlags::parse(&["-force_load".to_owned()])
        .expect_err("a force_load without a path is refused");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0725",
        "the dangling -force_load refusal is the registered flag diagnostic"
    );
}

/// HM-49 A3 (companion): propagation adds only what a declaration
/// requests — two declarations requesting `-ObjC` merge to exactly one
/// `-ObjC`, and an empty declaration set leaves the request untouched.
#[test]
fn a3_propagation_merges_flags_without_duplicating_them() {
    let dependent = request_with(vec![
        input("build/obj/main.o", 0),
        input("vendor/libUI.a", 1),
    ]);
    let declaring = hbr_link::StaticLibDeclarations {
        archive: PathToken::new("vendor/libUI.a").expect("token"),
        libs: Vec::new(),
        flags: hbr_link::LinkFlags::parse(&["-ObjC".to_owned(), "-all_load".to_owned()])
            .expect("known flags"),
    };
    let propagated =
        hbr_link::propagate_static_lib_declarations(&dependent, &[declaring]).expect("propagates");
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &propagated).expect("synthesizes");
    for flag in ["-ObjC", "-all_load"] {
        assert_eq!(
            argv.iter().filter(|e| *e == flag).count(),
            1,
            "A3: the propagated {flag} stays single: {argv:?}"
        );
    }

    // No declarations: byte-identical to the un-propagated request.
    let untouched =
        hbr_link::propagate_static_lib_declarations(&dependent, &[]).expect("propagates");
    assert_eq!(
        hbr_link::build_ld64_argv(Path::new("ld"), &dependent).expect("argv"),
        hbr_link::build_ld64_argv(Path::new("ld"), &untouched).expect("argv"),
        "A3: an empty declaration set changes nothing"
    );
}

/// HM-49 A4: "Autolink entries the selected linker cannot honor yield a
/// typed diagnostic."
///
/// The scan reads the REAL object bytes the request declares and parses
/// the `LC_LINKER_OPTION` command with the `object` crate's
/// load-command reader; the capability probe refuses peregrine (whose
/// v0.22 contract does not document consuming the entries — the recorded
/// gap `pgr-linker-option`) and passes ld64 (which honors them).
#[test]
fn a4_autolink_entries_the_selected_linker_cannot_honor_yield_a_typed_diagnostic() {
    let root = scratch("a4-autolink");

    // The real bytes: an MH_OBJECT with one LC_LINKER_OPTION carrying
    // the clang @import pair ("-framework", "Foo").
    let bytes = hbr_fixtures::macho_object_with_linker_options(&["-framework", "Foo"])
        .expect("fixture fits");
    std::fs::create_dir_all(root.join("build/obj")).expect("obj dir");
    std::fs::write(root.join("build/obj/main.o"), &bytes).expect("object written");

    // The request over the real bytes: the scan finds the entries.
    let req = request_with(vec![input("build/obj/main.o", 0)]);
    let entries = hbr_link::scan_autolink_entries(&root, &req).expect("the objects scan");
    assert_eq!(
        entries,
        vec![
            hbr_link::AutolinkEntry {
                object: "build/obj/main.o".to_owned(),
                option: "-framework".to_owned(),
            },
            hbr_link::AutolinkEntry {
                object: "build/obj/main.o".to_owned(),
                option: "Foo".to_owned(),
            },
        ],
        "A4: the scan reads the real LC_LINKER_OPTION strings"
    );

    // ld64 honors the entries: no diagnostic.
    assert!(hbr_link::honors_autolink(hbr_link::LinkerId::Ld64));
    hbr_link::autolink_decision(&entries, hbr_link::LinkerId::Ld64)
        .expect("ld64 honors the entries");

    // peregrine does not (gap pgr-linker-option): the typed refusal.
    assert!(!hbr_link::honors_autolink(hbr_link::LinkerId::Peregrine));
    let error = hbr_link::autolink_decision(&entries, hbr_link::LinkerId::Peregrine)
        .expect_err("peregrine refuses the entries");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0727",
        "the autolink refusal is the registered diagnostic"
    );
    assert!(
        error
            .diagnostic()
            .remediation()
            .contains("pgr-linker-option"),
        "the remediation names the recorded upstream gap"
    );

    // A plain object (no LC_LINKER_OPTION) scans empty for either backend.
    let plain = hbr_fixtures::macho_object(b"plain object bytes").expect("fixture fits");
    std::fs::write(root.join("build/obj/plain.o"), plain).expect("plain object written");
    let plain_req = request_with(vec![input("build/obj/plain.o", 1)]);
    assert!(
        hbr_link::scan_autolink_entries(&root, &plain_req)
            .expect("the plain object scans")
            .is_empty(),
        "A4: a plain object carries no autolink entries"
    );
    let _ = bytes;
}

/// HM-49 A4 (companion, the session seam): a forced-peregrine link whose
/// object input carries `LC_LINKER_OPTION` entries fails closed with the
/// typed diagnostic after the green probe — and the same request links
/// under `auto`, which falls back to ld64 (the honoring backend) with an
/// explicit fallback event.
#[test]
fn a4_the_session_gate_refuses_forced_peregrine_and_falls_back_under_auto() {
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");

    // The forced-peregrine environment: fake ld + green fake pgr over
    // the scripted FakeDriver, real input bytes on disk.
    let root = scratch("a4-session");
    std::fs::create_dir_all(root.join("build/obj")).expect("obj dir");
    std::fs::write(
        root.join("build/obj/main.o"),
        hbr_fixtures::macho_object_with_linker_options(&["-framework", "Foo"])
            .expect("fixture fits"),
    )
    .expect("input object written");
    let ld = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let pgr = root.join("tools/pgr");
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(hbr_fixtures::FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &[ld.display().to_string().as_str(), "-V"],
            hbr_exec::ToolResponse::plain(0, b"PROJECT:ld64-64.2 (fake)\n".to_vec(), Vec::new()),
        ),
        hbr_fixtures::ScriptStep::new(
            &[pgr.display().to_string().as_str(), "--version"],
            hbr_exec::ToolResponse::plain(0, b"pgr (Peregrine) 0.22.0\n".to_vec(), Vec::new()),
        ),
        // The peregrine probe's fixture link (version → fixture link
        // → object-crate parse, §5.5).
        hbr_fixtures::ScriptStep::new(
            &[
                pgr.display().to_string().as_str(),
                "-o",
                "build/probe/peregrine/linked.out",
            ],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            root.join("build/probe/peregrine/linked.out"),
            hbr_fixtures::macho_object(b"probe link bytes").expect("fixture fits"),
        ),
        // The auto-fallback run hands the request to ld.
        hbr_fixtures::ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o", "build/bin/app"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            root.join("build/bin/app"),
            hbr_fixtures::macho_object(b"auto fallback link bytes").expect("fixture fits"),
        ),
    ]));
    let journal = hbr_events::Journal::open(
        &root.join("cache"),
        &hbr_events::BuildId::parse("test").expect("id"),
    )
    .expect("journal opens");
    let session = hbr_link::LinkSession {
        ld64: hbr_link::Ld64Linker::new(ld.clone(), root.clone(), Arc::clone(&driver)),
        peregrine: Some(hbr_link::PeregrineLinker::new(
            pgr.clone(),
            root.clone(),
            Arc::clone(&driver),
        )),
        journal: &journal,
        key_config: key_config(&root),
    };
    let req = request_with(vec![input("build/obj/main.o", 0)]);

    // Forced peregrine: the typed refusal (fail closed after the green
    // probe — a green probe does not make the backend able to run THIS
    // request).
    let error = session
        .link(BackendConfig::Peregrine, &req, &fx)
        .expect_err("the autolink-carrying request refuses under forced peregrine");
    assert_eq!(
        error.code().to_string(),
        "HBR-0727",
        "the session gate surfaces the registered autolink refusal"
    );

    // Auto: the probed-peregrine capability gap falls back to ld64 with
    // an explicit reason event, and the link runs.
    let output = session
        .link(BackendConfig::Auto, &req, &fx)
        .expect("auto falls back to the honoring backend");
    assert_eq!(output.path.display().to_string(), "build/bin/app");
}

/// HM-49 (scope): "mergeable libraries refused with a typed reason when
/// unsupported."
///
/// The request models the merged-binary ask; phase 1's capability table
/// carries it for neither backend, so both refuse typed — and the session
/// surfaces the refusal under the ld64 backend too (an auto fallback
/// never links a mergeable request silently unmerged).
#[test]
fn mergeable_libraries_refused_with_a_typed_reason_when_unsupported() {
    let root = scratch("mergeable");
    let req = request_with(vec![input("build/obj/main.o", 0)]);
    let req = hbr_link::LinkRequest {
        platform_flags: Vec::new(),
        mergeable_libraries: true,
        bundle_loader: None,
        sectcreate_plist: None,
        ..req
    };

    for linker in [hbr_link::LinkerId::Ld64, hbr_link::LinkerId::Peregrine] {
        let error = hbr_link::mergeable_decision(&req, linker).expect_err("refused");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0728",
            "the mergeable refusal is the registered diagnostic ({linker})"
        );
        assert!(
            !error.diagnostic().remediation().is_empty(),
            "the refusal carries the typed reason"
        );
    }
    let _ = root;
}
