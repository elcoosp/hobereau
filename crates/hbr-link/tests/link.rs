//! HM-10 link contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A1: "Explicit backend=peregrine never falls back to ld64; probe
//!   failure fails closed with remediation."
//! - A2: "backend=auto journals the chosen backend and, on fallback, an
//!   explicit reason event."
//! - A3: "verify mode double-links and compares digests; mismatch is an
//!   HBR error, equality sets `byte_identity=true`."
//! - A4: "Unknown linker flags are refused with a fix string, never
//!   silently dropped."

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_fixtures::FixtureSet;
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkRequest, LinkSession, Linker, LinkerId,
    OutputKind, PeregrineLinker, verify_identity,
};
use hbr_toolchain::ToolDriver;

/// The ld64-shaped argv carries `-o` right after the tool, so fake-driver
/// patterns can address one output per step.
fn request(root: &Path, output_rel: &str) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "0".repeat(64),
        }],
        libraries: vec!["-lSystem".to_owned()],
        sdk_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        output: root.join(output_rel),
        flags: LinkFlags::empty(),
    }
}

#[test]
fn a4_unknown_flags_are_refused_with_a_fix_string() {
    let error = LinkFlags::parse(&["-dead_strip".to_owned(), "-frobnicate".to_owned()])
        .expect_err("unknown flag");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0702");
    assert!(
        diagnostic.message().contains("-frobnicate"),
        "the message names the flag: {}",
        diagnostic.message()
    );
    assert!(
        !diagnostic.remediation().is_empty(),
        "the refusal carries a fix string (A4)"
    );

    let flags = LinkFlags::parse(&[
        "-dead_strip".to_owned(),
        "-ObjC".to_owned(),
        "-all_load".to_owned(),
    ])
    .expect("known flags parse");
    assert_eq!(flags.flags().len(), 3);
}

#[test]
fn a1_forced_peregrine_never_falls_back_on_probe_failure() {
    let fx = FixtureSet::build().expect("fixtures build");
    let common = common::setup("a1-red-probe", false);
    let req = request(&common.root, "build/bin/app");

    let session = LinkSession {
        ld64: Ld64Linker::new(
            common.ld_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: Some(PeregrineLinker::new(
            common.pgr_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        )),
        journal: &common.journal,
        build_id: "a1".to_owned(),
    };

    // The fake pgr's version probe exits 1 (red): forced peregrine fails
    // closed — the error is an HBR diagnostic with remediation, and the
    // journal carries no fallback event (A1).
    let error = session
        .link(BackendConfig::Peregrine, &req, &fx)
        .expect_err("red peregrine probe fails closed");
    assert_eq!(error.code().to_string(), "HBR-0703");
    assert!(!error.remediation().is_empty(), "remediation is present");
    let events = common.journal_events();
    assert!(
        !events.iter().any(|event| event["event"] == "fallback"),
        "forced peregrine never falls back (A1): {events:?}"
    );
    assert!(
        events.iter().any(|event| event["event"] == "diagnostic"),
        "the failure is journalled"
    );

    // Green probe: forced peregrine links through the pgr subprocess.
    let green = common::setup("a1-green-probe", true);
    let session = LinkSession {
        ld64: Ld64Linker::new(
            green.ld_path(),
            green.root.clone(),
            Arc::clone(&green.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: Some(PeregrineLinker::new(
            green.pgr_path(),
            green.root.clone(),
            Arc::clone(&green.driver) as Arc<dyn ToolDriver>,
        )),
        journal: &green.journal,
        build_id: "a1-green".to_owned(),
    };
    let req = request(&green.root, "build/bin/app");
    let output = session
        .link(BackendConfig::Peregrine, &req, &fx)
        .expect("green peregrine links");
    assert_eq!(
        output.byte_identity, None,
        "plain links do not claim identity"
    );
    let invocations = green.driver.invocations();
    assert!(
        invocations
            .iter()
            .any(|inv| inv.argv.first() == Some(&green.pgr_path().display().to_string())),
        "the link went through the pgr subprocess (§2)"
    );
}

#[test]
fn a2_auto_journals_the_chosen_backend_and_fallback_reason() {
    let fx = FixtureSet::build().expect("fixtures build");

    // Green peregrine: auto picks peregrine and journals it.
    let green = common::setup("a2-green", true);
    let session = LinkSession {
        ld64: Ld64Linker::new(
            green.ld_path(),
            green.root.clone(),
            Arc::clone(&green.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: Some(PeregrineLinker::new(
            green.pgr_path(),
            green.root.clone(),
            Arc::clone(&green.driver) as Arc<dyn ToolDriver>,
        )),
        journal: &green.journal,
        build_id: "a2-green".to_owned(),
    };
    let req = request(&green.root, "build/bin/app");
    session
        .link(BackendConfig::Auto, &req, &fx)
        .expect("auto links via peregrine");
    let events = green.journal_events();
    assert!(
        events
            .iter()
            .any(|event| event["event"] == "action_start" && event["backend"] == "peregrine"),
        "the chosen backend is journalled (A2): {events:?}"
    );
    assert!(!events.iter().any(|event| event["event"] == "fallback"));

    // Red peregrine: auto falls back to ld64 with an explicit reason event.
    let red = common::setup("a2-red", false);
    let session = LinkSession {
        ld64: Ld64Linker::new(
            red.ld_path(),
            red.root.clone(),
            Arc::clone(&red.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: Some(PeregrineLinker::new(
            red.pgr_path(),
            red.root.clone(),
            Arc::clone(&red.driver) as Arc<dyn ToolDriver>,
        )),
        journal: &red.journal,
        build_id: "a2-red".to_owned(),
    };
    let req = request(&red.root, "build/bin/app");
    session
        .link(BackendConfig::Auto, &req, &fx)
        .expect("auto falls back to ld64");
    let events = red.journal_events();
    let fallback = events
        .iter()
        .find(|event| event["event"] == "fallback")
        .expect("the fallback is journalled (A2)");
    assert_eq!(fallback["backend"], "ld64");
    assert!(
        !fallback["reason"]
            .as_str()
            .expect("reason present")
            .is_empty(),
        "the fallback carries an explicit reason (A2)"
    );
    assert!(
        events
            .iter()
            .any(|event| event["event"] == "action_end" && event["backend"] == "ld64"),
        "every link journals its backend (A2)"
    );
}

#[test]
fn a3_verify_double_links_and_compares_digests() {
    let fx = FixtureSet::build().expect("fixtures build");
    let common = common::setup("a3-equal", true);
    let session = common.session("a3");
    let req_a = request(&common.root, "build/verify/a/app");
    let req_b = request(&common.root, "build/verify/b/app");

    // Both passes produce identical bytes → byte_identity = Some(true).
    let output = verify_identity(&session, BackendConfig::Auto, &req_a, &req_b, &fx)
        .expect("identical outputs verify");
    assert_eq!(
        output.byte_identity,
        Some(true),
        "equality sets identity (A3)"
    );
    assert_eq!(output.digest.len(), 64);

    // Differing outputs → HBR error (A3).
    let differing = common::setup_differing("a3-differing", true);
    let session = differing.session("a3-differing");
    let req_a = request(&differing.root, "build/verify/a/app");
    let req_b = request(&differing.root, "build/verify/b/app");
    let Err(error) = verify_identity(&session, BackendConfig::Auto, &req_a, &req_b, &fx) else {
        panic!("differing outputs fail verification")
    };
    assert_eq!(error.code().to_string(), "HBR-0707");
}

#[test]
fn probe_reads_version_and_parses_the_macho_output() {
    let common = common::setup("probe", true);
    let fx = FixtureSet::build().expect("fixtures build");
    let peregrine = PeregrineLinker::new(
        common.pgr_path(),
        common.root.clone(),
        Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
    );
    let caps = peregrine.probe(&fx).expect("green probe");
    assert_eq!(caps.linker, LinkerId::Peregrine);
    assert!(caps.version.contains("peregrine"), "{}", caps.version);

    // A garbage fixture-link output is rejected by the object-crate parse.
    let garbage = common::setup_garbage_output("probe-garbage", true);
    let peregrine = PeregrineLinker::new(
        garbage.pgr_path(),
        garbage.root.clone(),
        Arc::clone(&garbage.driver) as Arc<dyn ToolDriver>,
    );
    let Err(error) = peregrine.probe(&fx) else {
        panic!("garbage output must be rejected")
    };
    assert_eq!(error.code().to_string(), "HBR-0706");
}

#[test]
fn ld64_argv_is_section_5_5_shaped() {
    let common = common::setup("argv", true);
    let ld64 = Ld64Linker::new(
        common.ld_path(),
        common.root.clone(),
        Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
    );
    let req = request(&common.root, "build/bin/app");
    ld64.link(&req).expect("fake ld links");
    let invocations = common.driver.invocations();
    assert_eq!(invocations.len(), 1);
    let argv = &invocations[0].argv;
    assert_eq!(argv[0], common.ld_path().display().to_string());
    assert_eq!(argv[1], "-o");
    assert!(argv.contains(&"-arch".to_owned()) && argv.contains(&"arm64".to_owned()));
    assert!(
        argv.windows(4).any(|w| w[0] == "-platform_version"
            && w[1] == "macos"
            && w[2] == "13.0"
            && w[3] == "13.0"),
        "platform + minos ride the argv: {argv:?}"
    );
    assert!(
        argv.contains(&common.root.join("build/obj/main.o").display().to_string()),
        "inputs resolve under the root"
    );
    assert!(argv.contains(&"-lSystem".to_owned()));
}

#[test]
fn peregrine_locate_prefers_config_then_env_then_path() {
    let driver: Arc<hbr_fixtures::FakeDriver> = Arc::new(hbr_fixtures::FakeDriver::new(Vec::new()));
    let root = common::scratch("locate");

    // 1. explicit config path wins.
    let explicit = root.join("tools/pgr");
    std::fs::create_dir_all(explicit.parent().expect("parent")).expect("tools dir");
    std::fs::write(&explicit, b"#!pgr").expect("pgr written");
    let linker = PeregrineLinker::locate(
        Some(&explicit),
        &BTreeMap::new(),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
        root.clone(),
    )
    .expect("explicit path");
    assert_eq!(linker.pgr_path(), &explicit);

    // 2. HBR_PGR env wins over PATH.
    let env_dir = root.join("env-bin");
    std::fs::create_dir_all(&env_dir).expect("env dir");
    std::fs::write(env_dir.join("pgr"), b"#!pgr").expect("env pgr");
    let linker = PeregrineLinker::locate(
        None,
        &BTreeMap::from([(
            "HBR_PGR".to_owned(),
            env_dir.join("pgr").display().to_string(),
        )]),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
        root.clone(),
    )
    .expect("HBR_PGR honored");
    assert_eq!(linker.pgr_path(), &env_dir.join("pgr"));

    // 3. PATH scan finds a pgr on the constructed PATH.
    let path_dir = root.join("path-bin");
    std::fs::create_dir_all(&path_dir).expect("path dir");
    std::fs::write(path_dir.join("pgr"), b"#!pgr").expect("path pgr");
    let linker = PeregrineLinker::locate(
        None,
        &BTreeMap::from([("PATH".to_owned(), path_dir.display().to_string())]),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
        root.clone(),
    )
    .expect("PATH honored");
    assert_eq!(linker.pgr_path(), &path_dir.join("pgr"));

    // 4. Nothing found → HBR-0704, never a silent default.
    let Err(error) = PeregrineLinker::locate(
        None,
        &BTreeMap::new(),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
        root.clone(),
    ) else {
        panic!("missing pgr must fail closed")
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0704");
}

#[test]
fn empty_requests_fail_closed_and_flags_ride_the_argv() {
    let common = common::setup("validate", true);
    let ld64 = Ld64Linker::new(
        common.ld_path(),
        common.root.clone(),
        Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
    );
    let mut req = request(&common.root, "build/bin/app");
    req.inputs.clear();
    let error = ld64.link(&req).expect_err("no inputs");
    assert_eq!(error.code().to_string(), "HBR-0701");

    // Validated flags land in the argv in order.
    let mut req = request(&common.root, "build/bin/app");
    req.flags = LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag");
    ld64.link(&req).expect("links");
    let argv = &common.driver.invocations()[0].argv;
    assert!(argv.contains(&"-dead_strip".to_owned()), "{argv:?}");
}
