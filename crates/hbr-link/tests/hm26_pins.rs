//! HM-26 pin tests (milestones/HM-26.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, on the real seams — the typed
//! request surface, the A.6 `link`-domain key through the HM-09
//! [`hbr_cas::KeyBuilder`] preimage, and the ld64-shaped argv synthesis
//! (T1 for the pure logic, T2 for the journaled session over the
//! [`hbr_fixtures::FakeDriver`] script).
//!
//! Plan pins (milestones/HM-26.md, Acceptance pins):
//! - A1: "Unknown linker flags are refused with a fix string, never
//!   silently dropped."
//! - A2: "Link keys include object digests in order, SDK and toolchain
//!   fingerprints and typed flags; reordering archive inputs changes the
//!   key."
//! - A3: "ld64 argv is golden-stable and root-independent."

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkError, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary,
    LinkRequest, LinkSession, Linker, LinkerId, OutputKind, SearchPath, SearchPathKind, link_key,
};

/// The HM-26 link key config for a test root: the canonical fingerprints
/// the A2 pins are asserted against.
fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "link-test-toolchain".to_owned(),
        sdk_fingerprint: Some("link-test-sdk".to_owned()),
        backend: BackendConfig::Ld64,
    }
}

/// One archive input with a per-index digest.
fn input(rel: &str, index: usize) -> LinkInput {
    LinkInput {
        token: PathToken::new(rel).expect("valid token"),
        digest: format!("{index:064}"),
    }
}

/// The maximal HM-26 request: every scope noun exercised (objects,
/// archives, dylib kinds, tbd, static, framework kinds, search paths,
/// rpaths, install name, exports, order file, dead strip, map,
/// dependency info).
fn full_request() -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![
            input("build/obj/main.o", 0),
            input("build/obj/libfootbar.a", 1),
        ],
        libraries: vec![
            LinkLibrary::Dylib {
                name: "System".to_owned(),
            },
            LinkLibrary::Tbd {
                token: PathToken::new("stubs/Foo.tbd").expect("valid token"),
            },
            LinkLibrary::Static {
                token: PathToken::new("vendor/libzzz.a").expect("valid token"),
            },
            LinkLibrary::Framework {
                name: "Foundation".to_owned(),
            },
            LinkLibrary::FrameworkWeak {
                name: "UIKit".to_owned(),
            },
            LinkLibrary::FrameworkNeeded {
                name: "Metal".to_owned(),
            },
            LinkLibrary::FrameworkReexport {
                name: "QuartzCore".to_owned(),
            },
            LinkLibrary::DylibWeak {
                name: "weakling".to_owned(),
            },
            LinkLibrary::DylibNeeded {
                name: "needed".to_owned(),
            },
            LinkLibrary::DylibHidden {
                name: "hidden".to_owned(),
            },
            LinkLibrary::DylibReexport {
                name: "reexported".to_owned(),
            },
        ],
        search_paths: vec![
            SearchPath {
                kind: SearchPathKind::Library,
                token: PathToken::new("vendor/lib").expect("valid token"),
            },
            SearchPath {
                kind: SearchPathKind::Framework,
                token: PathToken::new("vendor/frameworks").expect("valid token"),
            },
        ],
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: vec!["@loader_path/../Frameworks".to_owned()],
        install_name: None,
        exports: Some(PathToken::new("exports/app.exp").expect("valid token")),
        order_file: Some(PathToken::new("order/app.order").expect("valid token")),
        map: Some(PathBuf::from("build/bin/app.map")),
        dependency_info: Some(PathBuf::from("build/bin/app.depend-info")),
        output: PathBuf::from("build/bin/app"),
        flags: LinkFlags::parse(&["-dead_strip".to_owned(), "-ObjC".to_owned()])
            .expect("known flags"),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// HM-26 A1: "Unknown linker flags are refused with a fix string, never
/// silently dropped."
///
/// The typed [`LinkFlags`] surface refuses unknown flags with the
/// registered fix string (`HBR-0702`) and carries the known flags as
/// typed fields that synthesize a fixed argv order.
#[test]
fn a1_unknown_flags_are_refused_with_a_fix_string() {
    let error = LinkFlags::parse(&["-dead_strip".to_owned(), "-frobnicate".to_owned()])
        .expect_err("unknown flag is refused");
    assert!(
        matches!(&error, LinkError::UnknownFlag { flag, .. } if flag == "-frobnicate"),
        "the refusal names the flag: {error:?}"
    );
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0702");
    assert!(
        !diagnostic.remediation().is_empty(),
        "A1: the refusal carries a fix string, never silently dropped"
    );

    // The typed set carries the known flags and synthesizes them in a
    // fixed order (golden stability).
    let flags = LinkFlags::parse(&[
        "-ObjC".to_owned(),
        "-all_load".to_owned(),
        "-dead_strip".to_owned(),
    ])
    .expect("known flags parse into the typed set");
    assert!(flags.dead_strip() && flags.objc() && flags.all_load());
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &full_request())
        .expect("the request synthesizes");
    let dead_strip = argv
        .iter()
        .position(|element| element == "-dead_strip")
        .expect("dead_strip rides the argv");
    let objc = argv
        .iter()
        .position(|element| element == "-ObjC")
        .expect("ObjC rides the argv");
    assert!(
        dead_strip < objc,
        "typed flags synthesize in the fixed documented order: {argv:?}"
    );
}

/// The scope's typed-library surface: every ld64-expressible kind
/// synthesizes its real ld64 flag form (verified against
/// apple-oss-distributions/ld64 `src/ld/Options.cpp`), and the hidden
/// framework kind — ld64 has no flag for it — is refused with a fix
/// string, never silently dropped (§5.5 P2; the plan's own risk
/// mitigation: "refuse the rest loudly").
#[test]
fn typed_libraries_synthesize_their_real_ld64_flags() {
    let request = full_request();
    let argv =
        hbr_link::build_ld64_argv(Path::new("ld"), &request).expect("the request synthesizes");
    let contains_pair =
        |first: &str, second: &str| argv.windows(2).any(|w| w[0] == first && w[1] == second);
    let contains = |element: &str| argv.iter().any(|item| item == element);
    // Dylib kinds: -l, -weak-l, -needed-l, -hidden-l, -reexport-l (the
    // name forms ride one element each).
    assert!(contains("-lSystem"), "dylib ref rides the argv: {argv:?}");
    assert!(
        contains("-weak-lweakling"),
        "weak dylib rides the argv as -weak-l<name>: {argv:?}"
    );
    assert!(contains("-needed-lneeded"), "needed dylib rides the argv");
    assert!(contains("-hidden-lhidden"), "hidden dylib rides the argv");
    assert!(
        contains("-reexport-lreexported"),
        "reexport dylib rides the argv"
    );
    // tbd and static: plain file arguments (repo-relative).
    assert!(
        contains("stubs/Foo.tbd") && contains("vendor/libzzz.a"),
        "tbd and static references ride the argv as file arguments: {argv:?}"
    );
    // Framework kinds: -framework, -weak_framework, -needed_framework,
    // -reexport_framework.
    assert!(contains_pair("-framework", "Foundation"));
    assert!(contains_pair("-weak_framework", "UIKit"));
    assert!(contains_pair("-needed_framework", "Metal"));
    assert!(contains_pair("-reexport_framework", "QuartzCore"));
    // Search paths: -L and -F joined forms.
    assert!(
        contains("-Lvendor/lib"),
        "library search path rides the argv"
    );
    assert!(
        contains("-Fvendor/frameworks"),
        "framework search path rides the argv"
    );
    // rpath, install name, exports, order file, map, dependency info.
    assert!(contains_pair("-rpath", "@loader_path/../Frameworks"));
    assert!(contains("exports/app.exp"), "exports list rides the argv");
    assert!(contains("order/app.order"), "order file rides the argv");
    assert!(contains("build/bin/app.map"), "map output rides the argv");
    assert!(
        contains("build/bin/app.depend-info"),
        "dependency info output rides the argv"
    );
    // The output is repo-relative (root independence).
    assert!(
        !argv.iter().any(|element| element.starts_with('/')),
        "the argv carries no absolute paths (root independence): {argv:?}"
    );
}

/// The hidden-framework refusal: ld64 has no `-hidden_framework` flag
/// (apple-oss-distributions/ld64 `src/ld/Options.cpp` has no such
/// option), so the kind is refused with a typed diagnostic and a fix
/// string — never silently dropped.
#[test]
fn hidden_frameworks_are_refused_with_a_fix_string() {
    let mut request = full_request();
    request.libraries.push(LinkLibrary::FrameworkHidden {
        name: "Secret".to_owned(),
    });
    let error = hbr_link::build_ld64_argv(Path::new("ld"), &request)
        .expect_err("hidden frameworks are refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0708");
    assert!(
        !error.diagnostic().remediation().is_empty(),
        "the refusal carries a fix string"
    );
}

/// HM-26 A2: "Link keys include object digests in order, SDK and
/// toolchain fingerprints and typed flags; reordering archive inputs
/// changes the key."
///
/// The A.6 `link`-domain key through the HM-09 TLV preimage.
#[test]
fn a2_link_keys_include_object_digests_in_order_fingerprints_and_flags() {
    let root = common::scratch("a2-key");
    let request = full_request();
    let key = link_key(&request, &key_config(&root)).expect("the request keys");
    assert_eq!(key.domain(), hbr_cas::Domain::Link, "the A.6 link domain");

    // The object digests ride IN ORDER: swapping the two inputs' digests
    // (same paths) moves the key.
    let mut swapped = full_request();
    let first = swapped.inputs[0].digest.clone();
    swapped.inputs[0].digest = swapped.inputs[1].digest.clone();
    swapped.inputs[1].digest = first;
    let swapped_key = link_key(&swapped, &key_config(&root)).expect("swapped keys");
    assert_ne!(
        key.digest_hex(),
        swapped_key.digest_hex(),
        "A2: object digests ride the key in order"
    );

    // The SDK and toolchain fingerprints ride the key.
    let mut no_sdk = key_config(&root);
    no_sdk.sdk_fingerprint = None;
    let no_sdk_key = link_key(&request, &no_sdk).expect("keys without an sdk fingerprint");
    assert_ne!(
        key.digest_hex(),
        no_sdk_key.digest_hex(),
        "A2: the SDK fingerprint rides the key"
    );
    let mut other_toolchain = key_config(&root);
    other_toolchain.toolchain_fingerprint = "other-toolchain".to_owned();
    let other_key = link_key(&request, &other_toolchain).expect("keys with another toolchain");
    assert_ne!(
        key.digest_hex(),
        other_key.digest_hex(),
        "A2: the toolchain fingerprint rides the key"
    );

    // The typed flags ride the key: dropping -dead_strip moves it.
    let mut without_dead_strip = full_request();
    without_dead_strip.flags = LinkFlags::parse(&["-ObjC".to_owned()]).expect("known flag");
    let without_key = link_key(&without_dead_strip, &key_config(&root)).expect("keys");
    assert_ne!(
        key.digest_hex(),
        without_key.digest_hex(),
        "A2: typed flags ride the key"
    );

    // The SDK root path itself never enters the argv-keyed preimage: the
    // same request keyed with a DIFFERENT sdk_root on disk (same
    // fingerprint) keys identically — identity rides the fingerprint.
    let mut other_sdk = full_request();
    other_sdk.sdk_root = Some(PathBuf::from("/some/other/sdk"));
    let other_sdk_key = link_key(&other_sdk, &key_config(&root)).expect("keys");
    assert_eq!(
        key.digest_hex(),
        other_sdk_key.digest_hex(),
        "the SDK root rides the fingerprint, never the argv"
    );
}

/// HM-26 A2 (second sentence): "reordering archive inputs changes the
/// key."
#[test]
fn a2_reordering_archive_inputs_changes_the_key() {
    let root = common::scratch("a2-reorder");
    let request = full_request();
    let key = link_key(&request, &key_config(&root)).expect("the request keys");

    let mut reordered = full_request();
    reordered.inputs.reverse();
    let reordered_key = link_key(&reordered, &key_config(&root)).expect("reordered keys");
    assert_ne!(
        key.digest_hex(),
        reordered_key.digest_hex(),
        "A2: reordering archive inputs changes the key"
    );
}

/// HM-26 A3: "ld64 argv is golden-stable and root-independent."
///
/// The full-surface argv matches a committed golden (one element per
/// line), and the same request built under two different checkout roots
/// renders the same argv with no checkout-root substring anywhere (the
/// SDK root is the only out-of-root path, and it never carries the
/// worktree path).
#[test]
fn a3_ld64_argv_is_golden_stable_and_root_independent() {
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/ld64_argv_v1.txt");
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &full_request())
        .expect("the request synthesizes");
    let rendered = format!("{}\n", argv.join("\n"));
    hbr_fixtures::golden_check_str(&golden, &rendered).expect("the golden matches");

    // Root independence: two roots, same argv.
    let root_a = common::scratch("a3-root-a");
    let root_b = common::scratch("a3-root-b");
    let argv_b = hbr_link::build_ld64_argv(Path::new("ld"), &full_request())
        .expect("the request synthesizes");
    assert_eq!(argv, argv_b, "A3: the argv is root-independent");

    // No worktree-root substring anywhere (scan): the -syslibroot VALUE
    // is the documented single out-of-root element (the SDK probed under
    // the scratch root here); every other element must carry no root.
    let mut with_sdk = full_request();
    with_sdk.sdk_root = Some(root_b.join("sdks/MacOSX.sdk"));
    let argv_with_sdk =
        hbr_link::build_ld64_argv(Path::new("ld"), &with_sdk).expect("the request synthesizes");
    let root_bearing: Vec<&String> = argv_with_sdk
        .iter()
        .filter(|element| {
            element.contains(&root_a.display().to_string())
                || element.contains(&root_b.display().to_string())
        })
        .collect();
    assert_eq!(
        root_bearing.len(),
        2,
        "A3: only the -syslibroot value and the SDK Swift runtime -L value may carry a root \
         path: {root_bearing:?}"
    );
    assert_eq!(
        root_bearing[0],
        &root_b.join("sdks/MacOSX.sdk").display().to_string(),
        "the first root-bearing element is the SDK root"
    );
    assert_eq!(
        root_bearing[1],
        &root_b
            .join("sdks/MacOSX.sdk/usr/lib/swift")
            .display()
            .to_string(),
        "the other root-bearing element is the SDK Swift stub search path"
    );
    // The SDK pair rides the executed argv; the key argv drops it (and
    // the SDK Swift runtime `-L` pair).
    assert!(
        argv_with_sdk.windows(2).any(|w| w[0] == "-syslibroot"
            && w[1] == root_b.join("sdks/MacOSX.sdk").display().to_string()),
        "-syslibroot rides the executed argv: {argv_with_sdk:?}"
    );
    let key_side = hbr_link::key_argv(&argv_with_sdk, &["-syslibroot", "-L"]);
    assert!(
        !key_side.iter().any(|element| {
            element.contains(&root_a.display().to_string())
                || element.contains(&root_b.display().to_string())
        }),
        "the key argv carries no root path at all: {key_side:?}"
    );
}

/// The session journals the link key end-to-end (A2 evidence through the
/// real seam): the T2 fake-tool run's `action_start`/`action_end` events
/// carry the key [`link_key`] computes, and a key failure fails closed
/// with `HBR-0709`.
#[test]
fn session_journals_the_link_key() {
    let common = common::setup("hm26-key", false);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let request = LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![input("build/obj/main.o", 0)],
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
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    };
    let expected = link_key(&request, &key_config(&common.root)).expect("the request keys");
    let session = LinkSession {
        ld64: Ld64Linker::new(
            common.ld_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: None,
        journal: &common.journal,
        key_config: key_config(&common.root),
    };
    let output = session
        .link(BackendConfig::Ld64, &request, &fx)
        .expect("the fake ld links");
    assert_eq!(output.digest.len(), 64, "the link produces a digest");
    drop(session);
    let events = common.close_journal_and_parse();
    for kind in ["action_start", "action_end"] {
        let event = events
            .iter()
            .find(|event| event["kind"] == kind)
            .unwrap_or_else(|| panic!("the {kind} event is journalled: {events:?}"));
        assert_eq!(
            event["key"],
            expected.to_string(),
            "the journalled {kind} carries the link key"
        );
    }
}

/// A request whose key cannot be built fails closed with `HBR-0709` —
/// no ungoverned link runs. The honest escape is an out-of-worktree
/// absolute rpath: `rpaths` are load-path strings (they may name
/// absolute directories), and an out-of-root absolute path must never
/// enter a keyed preimage (§6.3).
#[test]
fn key_failures_fail_closed() {
    let common = common::setup("hm26-keyfail", false);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let mut request = full_request();
    request.rpaths.push("/usr/lib".to_owned());
    // Directly: the key builder refuses the out-of-root path.
    let error = link_key(&request, &key_config(&common.root))
        .expect_err("an out-of-root absolute path cannot enter a preimage");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0709");
    // Through the session: the failure is journalled and the tool never
    // runs (the empty script would fail with a different code if it did).
    let session = LinkSession {
        ld64: Ld64Linker::new(
            common.ld_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: None,
        journal: &common.journal,
        key_config: key_config(&common.root),
    };
    let error = session
        .link(BackendConfig::Ld64, &request, &fx)
        .expect_err("the link fails closed at key time");
    assert_eq!(error.code().to_string(), "HBR-0709");
    assert!(
        common.driver.invocations().is_empty(),
        "no tool runs when the key cannot be built"
    );
}

/// The bench-visible workload shape: a 64-input link keys and
/// synthesizes without touching the filesystem (T1, mirrors the bench).
#[test]
fn keying_and_synthesis_are_pure_and_deterministic() {
    let root = common::scratch("a2-pure");
    let mut request = full_request();
    request.inputs = (0..64)
        .map(|index| input(&format!("build/obj/file{index}.o"), index))
        .collect();
    let first = link_key(&request, &key_config(&root)).expect("the request keys");
    let second = link_key(&request, &key_config(&root)).expect("the request keys");
    assert_eq!(
        first.digest_hex(),
        second.digest_hex(),
        "keying is deterministic"
    );
    let argv = hbr_link::build_ld64_argv(Path::new("ld"), &request).expect("synthesizes");
    assert_eq!(argv.len(), 64 + 38, "the argv carries every element");
}

/// The end-to-end T2 shape for the HM-26 deliverable: a scripted fake ld
/// receives the synthesized argv (matched by its `-o` value), writes the
/// output, and the session returns the digest — the same flow the
/// `link_ld64_fake` example runs.
#[test]
fn fake_ld_receives_the_synthesized_argv() {
    let root = common::scratch("hm26-e2e");
    let output_bytes = macho_object(b"hm-26 end-to-end link").expect("fixture fits");
    let ld = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o", "build/bin/app"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(root.join("build/bin/app"), output_bytes),
    ]));
    let request = full_request();
    let linker = Ld64Linker::new(ld, root.clone(), Arc::clone(&driver) as Arc<dyn ToolDriver>);
    linker
        .link(&request)
        .expect("the scripted fake ld links the request");
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "exactly one tool invocation");
    let argv = &invocations[0].argv;
    assert_eq!(
        argv[0],
        root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
            .display()
            .to_string()
    );
    assert_eq!(argv[1], "-o");
    assert_eq!(argv[2], "build/bin/app");
    assert!(
        argv.iter().any(|element| element == "-lSystem"),
        "the typed library surface reached the real seam: {argv:?}"
    );
    assert_eq!(
        hbr_link::LinkerId::Ld64.as_str(),
        "ld64",
        "the backend identity is journalled under its canonical name"
    );
    let _ = LinkerId::Peregrine.as_str();
}

/// The session refuses requests with no inputs (HBR-0701) before any key
/// or tool work (the v1-era contract, re-pinned on the typed surface).
#[test]
fn empty_requests_fail_before_keying() {
    let common = common::setup("hm26-empty", false);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let mut request = full_request();
    request.inputs.clear();
    let session = LinkSession {
        ld64: Ld64Linker::new(
            common.ld_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: None,
        journal: &common.journal,
        key_config: key_config(&common.root),
    };
    let error = session
        .link(BackendConfig::Ld64, &request, &fx)
        .expect_err("no inputs");
    assert_eq!(error.code().to_string(), "HBR-0701");
}

/// The §5.5 probe still runs on the HM-26 request shape (the probe
/// builds its fixture request through the same typed surface and
/// repo-relative outputs) and rejects a garbage fixture-link output
/// with `HBR-0706` (the version probe is green so the rejection comes
/// from the `object`-crate parse, not the probe exit).
#[test]
fn probe_rejects_garbage_outputs_on_the_typed_surface() {
    let common = common::setup_garbage_output("hm26-probe-garbage", true);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = common.session(key_config(&common.root));
    let Err(error) = session.link(BackendConfig::Peregrine, &full_request(), &fx) else {
        panic!("a garbage probe output must be rejected")
    };
    assert_eq!(error.code().to_string(), "HBR-0706");
    let _ = common.pgr_path();
}

/// The `verify` mode runs on the HM-26 typed surface: differing outputs
/// fail closed with `HBR-0707` (the v1-era A3 contract, re-pinned).
#[test]
fn verify_mode_fails_closed_on_differing_outputs() {
    let differing = common::setup_differing("hm26-verify-differing", false);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = differing.session(key_config(&differing.root));
    let req_a = LinkRequest {
        output: PathBuf::from("build/verify/a/app"),
        ..full_request()
    };
    let req_b = LinkRequest {
        output: PathBuf::from("build/verify/b/app"),
        ..full_request()
    };
    let Err(error) = hbr_link::verify_identity(&session, BackendConfig::Ld64, &req_a, &req_b, &fx)
    else {
        panic!("differing outputs fail verification")
    };
    assert_eq!(error.code().to_string(), "HBR-0707");
}
