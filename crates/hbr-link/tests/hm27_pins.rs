//! HM-27 pin tests (milestones/HM-27.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, on the real seams — the pgr
//! subprocess argv synthesis, the §5.5 backend policy through the
//! [`hbr_events::Journal`], the `--time-json`/`--trace` parsers and the
//! `-dependency_info` decoder (T1 for the pure logic, T2 for the
//! journaled session over the [`hbr_fixtures::FakeDriver`] script).
//!
//! Plan pins (milestones/HM-27.md, Acceptance pins):
//! - A1: "Explicit backend=peregrine never falls back to ld64; probe
//!   failure fails closed with remediation."
//! - A2: "backend=auto journals the chosen backend and, on fallback, an
//!   explicit reason event."
//! - A3: "Verify mode double-links and compares digests; mismatch is an
//!   HBR error, equality sets `byte_identity`=true."
//! - A4: "pgr --time-json output parses into link phase events (golden
//!   from recorded real output)."
//! - A5: "The `-dependency_info` output decodes and its input list equals
//!   the declared link inputs."

mod common;

#[path = "common/hm27.rs"]
mod common_hm27;

use std::path::PathBuf;

use hbr_fixtures::golden_check_str;
use hbr_link::{
    BackendConfig, PeregrinePin, PgrLinkOptions, build_pgr_argv, decode_dependency_info,
};
use hbr_link::{
    LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest, OutputKind, verify_identity,
};

use common_hm27::{PgrArtifacts, session_with_options};

/// The HM-27 link key config for a test root (backend part of the cache
/// identity, HM-26 A2).
fn key_config(root: &std::path::Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "link-test-toolchain".to_owned(),
        sdk_fingerprint: Some("link-test-sdk".to_owned()),
        backend: BackendConfig::Auto,
    }
}

/// One archive input with a per-index digest.
fn input(rel: &str, index: usize) -> LinkInput {
    LinkInput {
        token: hbr_fs::PathToken::new(rel).expect("valid token"),
        digest: format!("{index:064}"),
    }
}

/// The HM-27 request: the declared inputs the A5 decoder equality check
/// is pinned against, the typed flags. The dependency-info output path
/// rides only the artifact flows ([`request_with_dependency_info`]).
fn request() -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![
            input("build/obj/main.o", 0),
            input("build/obj/libfootbar.a", 1),
        ],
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
        flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// The request with the `-dependency_info` output path set (the A5
/// decode flow; the fake pgr writes the record at that path).
fn request_with_dependency_info() -> LinkRequest {
    LinkRequest {
        dependency_info: Some(PathBuf::from("build/bin/app.depend-info")),
        ..request()
    }
}

/// The full-option HM-27 surface: the peregrine cache lane under
/// `<cache>/pgr-cache`, the `-verify` gate, the bare `--time-json`
/// stdout face and the `--trace` machine output and the
/// `peregrine.lock` pin.
fn pgr_options(root: &std::path::Path, artifacts: bool) -> PgrLinkOptions {
    let pin = PeregrinePin::load(root).expect("the pin loads");
    PgrLinkOptions {
        cache_dir: Some(PathBuf::from("cache/pgr-cache")),
        verify_gate: true,
        time_json: artifacts,
        trace: artifacts.then(|| PathBuf::from("build/pgr/trace.json")),
        pin,
        ..PgrLinkOptions::default()
    }
}

/// HM-27 A1: "Explicit backend=peregrine never falls back to ld64; probe
/// failure fails closed with remediation."
///
/// The scripted pgr version probe exits non-zero: the forced backend
/// returns the probe diagnostic (`HBR-0703`) with its remediation text,
/// journals no fallback event and never invokes ld.
#[test]
fn a1_explicit_peregrine_never_falls_back_and_fails_closed() {
    let common = common::setup("hm27-a1", false);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, false),
    );
    let error = session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a red probe fails closed under backend=peregrine");
    assert_eq!(
        error.code().to_string(),
        "HBR-0703",
        "probe failure surfaces as the fail-closed code"
    );
    assert!(
        !error.remediation().is_empty(),
        "A1: the refusal carries remediation"
    );
    let events = common.close_journal_and_parse();
    assert!(
        events.iter().all(|event| event["kind"] != "fallback"),
        "A1: no fallback event under an explicit peregrine backend: {events:?}"
    );
}

/// The A1 evidence at the later probe stage, kept separate so the
/// journal is consumed once: a garbage fixture-link output fails the
/// probe at the object-parse stage (`HBR-0706`) — still no fallback
/// event and ld never ran. Fail closed covers every probe stage.
#[test]
fn a1_probe_failure_never_invokes_ld64() {
    let common = common::setup_garbage_output("hm27-a1-nold", true);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = common.session(key_config(&common.root));
    let error = session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a garbage probe output fails closed");
    assert_eq!(error.code().to_string(), "HBR-0706");
    let ld_prefix = common.ld_path().display().to_string();
    assert!(
        common
            .driver
            .invocations()
            .iter()
            .all(|invocation| !invocation.argv[0].starts_with(&ld_prefix)),
        "A1: ld64 never runs under an explicit peregrine backend"
    );
    let events = common.close_journal_and_parse();
    assert!(
        events.iter().all(|event| event["kind"] != "fallback"),
        "A1: no fallback event at the parse-probe stage either: {events:?}"
    );
}

/// HM-27 A2: "backend=auto journals the chosen backend and, on fallback,
/// an explicit reason event."
///
/// Green probe (the default session surface): the start/end backend
/// evidence names `peregrine`. Red probe: the `fallback` event names
/// `ld64` and carries the probe failure as its explicit reason, and the
/// link still succeeds through ld64.
#[test]
fn a2_auto_journals_the_chosen_backend_and_the_fallback_reason() {
    let green = common::setup("hm27-a2-green", true);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = green.session(key_config(&green.root));
    let output = session
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("auto chooses a green peregrine");
    assert_eq!(
        output.digest.len(),
        64,
        "the peregrine link produced output"
    );
    let events = green.close_journal_and_parse();
    for phase in ["start", "end"] {
        let event = events
            .iter()
            .find(|event| event["kind"] == "link_backend" && event["phase"] == phase)
            .unwrap_or_else(|| panic!("the chosen backend is journalled at {phase}: {events:?}"));
        assert_eq!(
            event["backend"], "peregrine",
            "A2: the chosen backend is journalled"
        );
    }

    let red = common::setup("hm27-a2-red", false);
    let session = session_with_options(&red, key_config(&red.root), pgr_options(&red.root, false));
    let output = session
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("auto falls back to ld64 on a red probe");
    assert_eq!(output.digest.len(), 64, "the ld64 fallback linked");
    let events = red.close_journal_and_parse();
    let fallback = events
        .iter()
        .find(|event| event["kind"] == "fallback")
        .unwrap_or_else(|| panic!("A2: the fallback is journalled: {events:?}"));
    assert_eq!(
        fallback["backend"], "ld64",
        "the fallback names its backend"
    );
    let reason = fallback["reason"].as_str().unwrap_or_default().to_owned();
    assert!(
        !reason.is_empty(),
        "A2: the fallback carries an explicit reason event"
    );
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "link_backend" && event["backend"] == "ld64"),
        "the post-fallback link journals its own backend evidence"
    );
}

// HM-27 A3: "Verify mode double-links and compares digests; mismatch is
// an HBR error, equality sets byte_identity=true."
//
/// Equality case through the peregrine backend: `byte_identity = Some(true)`.
/// The mismatch case (an HBR-0707 error) is pinned by
/// `verify_mode_fails_closed_on_differing_outputs` (HM-26 file) and
/// re-pinned here through the peregrine backend.
#[test]
fn a3_verify_mode_double_links_and_sets_byte_identity() {
    let common = common::setup("hm27-a3-equal", true);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, false),
    );
    let req_a = LinkRequest {
        output: PathBuf::from("build/verify/a/app"),
        ..request()
    };
    let req_b = LinkRequest {
        output: PathBuf::from("build/verify/b/app"),
        ..request()
    };
    let output = verify_identity(&session, BackendConfig::Auto, &req_a, &req_b, &fx)
        .expect("the double link verifies");
    assert_eq!(
        output.byte_identity,
        Some(true),
        "A3: equality sets byte_identity=true"
    );
}

/// The A3 mismatch half through the peregrine backend: differing verify
/// outputs are an `HBR-0707` error.
#[test]
fn a3_verify_mismatch_is_an_hbr_error_through_peregrine() {
    let common = common::setup_differing("hm27-a3-differ", true);
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, false),
    );
    let req_a = LinkRequest {
        output: PathBuf::from("build/verify/a/app"),
        ..request()
    };
    let req_b = LinkRequest {
        output: PathBuf::from("build/verify/b/app"),
        ..request()
    };
    let error = verify_identity(&session, BackendConfig::Auto, &req_a, &req_b, &fx)
        .expect_err("differing outputs fail verification");
    assert_eq!(error.code().to_string(), "HBR-0707");
}

/// HM-27 A4: "pgr --time-json output parses into link phase events
/// (golden from recorded real output)."
///
/// The scripted fake pgr carries the recorded `--time-json` interchange
/// line on its STDOUT (`tests/goldens/pgr_time_json_v1.json` — the
/// recorded REAL stdout line); the journaled session turns the parsed
/// rows into `link_phase` events (plus one `link_phase_note` event per
/// recorded note) whose payload rendering is golden-pinned.
#[test]
fn a4_time_json_parses_into_link_phase_events() {
    let common = common_hm27::setup_artifacts("hm27-a4", true, &PgrArtifacts::recorded());
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, true),
    );
    let output = session
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("the pgr link runs");
    assert_eq!(
        output
            .time_report
            .as_ref()
            .expect("the report parses")
            .phases
            .len(),
        9,
        "the parsed recorded rows ride the output"
    );
    let events = common.close_journal_and_parse();
    let rendered = common_hm27::render_payload_events(&events, &["link_phase", "link_phase_note"]);
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_time_json_events_v1.txt");
    golden_check_str(&golden, &rendered).expect("the phase events match the golden");
}

/// The A4 failure half: a `--time-json` output that does not decode is a
/// typed `HBR-0710` refusal — never silently skipped (§5.5 P2).
#[test]
fn a4_malformed_time_json_fails_closed() {
    let common = common_hm27::setup_artifacts("hm27-a4-bad", true, &PgrArtifacts::garbage());
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, true),
    );
    let error = session
        .link(BackendConfig::Auto, &request(), &fx)
        .expect_err("an unparseable time-json fails the link");
    assert_eq!(error.code().to_string(), "HBR-0710");
}

// HM-27 A5: "The -dependency_info output decodes and its input list
// equals the declared link inputs."
//
/// The scripted fake pgr writes the dependency-info record the decoder
/// consumes; the decoded input list equals the request's declared input
/// tokens in order.
#[test]
fn a5_dependency_info_input_list_equals_the_declared_inputs() {
    let common = common_hm27::setup_artifacts("hm27-a5", true, &PgrArtifacts::recorded());
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, true),
    );
    let output = session
        .link(BackendConfig::Auto, &request_with_dependency_info(), &fx)
        .expect("the pgr link runs");
    let dep_info = output
        .dependency_info
        .expect("the decoded record rides the output");
    let mut declared: Vec<String> = request()
        .inputs
        .iter()
        .map(|input| input.token.as_path().display().to_string())
        .collect();
    declared.sort();
    assert_eq!(
        dep_info.inputs, declared,
        "A5: the decoded input list equals the declared link inputs (the record's rows are \
         sorted by opcode and path per the peregrine contract)"
    );
    assert_eq!(
        dep_info.outputs,
        vec!["build/bin/app"],
        "the output rides 0x40"
    );
    assert!(
        dep_info.linker_version.contains("pgr"),
        "the linker-version row leads the record"
    );
}

/// The A5 failure half: a broken dependency-info shape is refused with
/// the byte position named (the strict-reader contract peregrine
/// documents for the record).
#[test]
fn a5_broken_dependency_info_names_the_byte_position() {
    let mut record = common_hm27::dependency_info_record(
        "pgr (Peregrine) 1.2.3",
        &["build/obj/main.o"],
        &[],
        &["build/bin/app"],
    );
    record.truncate(record.len() - 3);
    let error = decode_dependency_info(&record)
        .expect_err("a truncated record is refused")
        .diagnostic();
    assert_eq!(error.code().to_string(), "HBR-0711");
    assert!(
        error.message().contains("byte"),
        "the refusal names the byte position: {}",
        error.message()
    );
}

/// The pgr argv synthesis: the ld64-shaped body in the canonical HM-26
/// order, then the pgr tail `-cache`, `-verify`, `--time-json`, `--trace`
/// in the documented order — repo-relative (root-independent), golden-
/// pinned.
#[test]
fn pgr_argv_carries_the_pgr_flags_in_the_canonical_order() {
    let root = common::scratch("hm27-argv");
    let options = pgr_options(&root, true);
    let req = request();
    let argv = build_pgr_argv(std::path::Path::new("pgr"), &req, &options).expect("synthesizes");
    let position = |element: &str| {
        argv.iter()
            .position(|item| item == element)
            .unwrap_or_else(|| panic!("{element} rides the argv: {argv:?}"))
    };
    let cache = position("-cache");
    let verify = position("-verify");
    let time_json = position("--time-json");
    let trace = position("--trace");
    assert!(
        cache < verify && verify < time_json && time_json < trace,
        "the pgr tail is in the documented order: {argv:?}"
    );
    let cache_dir = argv[cache + 1].clone();
    assert_eq!(cache_dir, "cache/pgr-cache", "the cache lane rides -cache");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_argv_v1.txt");
    golden_check_str(&golden, &format!("{}\n", argv.join("\n"))).expect("the golden matches");

    // Root independence: the same options built under another root render
    // the same argv, and no element carries the scratch root.
    let other = common::scratch("hm27-argv-b");
    let other_options = pgr_options(&other, true);
    let other_argv =
        build_pgr_argv(std::path::Path::new("pgr"), &req, &other_options).expect("synthesizes");
    assert_eq!(argv, other_argv, "the pgr argv is root-independent");
    assert!(
        !argv
            .iter()
            .any(|element| element.contains(&root.display().to_string())),
        "no element carries a checkout root: {argv:?}"
    );
}

/// With empty options the pgr argv is exactly the ld64-shaped body (the
/// two backends share the request surface; the pgr tail rides only
/// configured options).
#[test]
fn empty_options_render_the_ld64_shaped_argv() {
    let options = PgrLinkOptions::default();
    let req = request();
    let pgr_argv =
        build_pgr_argv(std::path::Path::new("pgr"), &req, &options).expect("synthesizes");
    let ld64_argv =
        hbr_link::build_ld64_argv(std::path::Path::new("pgr"), &req).expect("synthesizes");
    assert_eq!(pgr_argv, ld64_argv, "empty options change nothing");
    assert!(
        !pgr_argv.iter().any(|element| element == "-verify"),
        "the verify gate is opt-in"
    );
}

/// The `peregrine.lock` pin (HM-27 scope): a matching pin probes green,
/// a drifted pin fails closed under the forced backend (`HBR-0712`) and
/// becomes the auto fallback's explicit reason, and a malformed pin file
/// is refused at load time.
#[test]
fn the_peregrine_pin_gates_the_probe() {
    let green = common_hm27::setup_with_pin("hm27-pin-green", true, "0.22.0");
    let pin = PeregrinePin::load(&green.root)
        .expect("the pin loads")
        .expect("a pin file exists");
    assert_eq!(pin.version, "0.22.0", "the pinned version is loaded");
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let options = PgrLinkOptions {
        pin: Some(pin),
        ..PgrLinkOptions::default()
    };
    let session = session_with_options(&green, key_config(&green.root), options);
    session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect("a matching pin probes green");

    let drifted = common_hm27::setup_with_pin("hm27-pin-drift", true, "9.9.9");
    let pin = PeregrinePin::load(&drifted.root)
        .expect("the pin loads")
        .expect("a pin file exists");
    let options = PgrLinkOptions {
        pin: Some(pin),
        ..PgrLinkOptions::default()
    };
    let forced = session_with_options(&drifted, key_config(&drifted.root), options.clone());
    let error = forced
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a drifted pin fails closed");
    assert_eq!(error.code().to_string(), "HBR-0712");
    let auto = session_with_options(&drifted, key_config(&drifted.root), options);
    let _ = auto
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("auto falls back on pin drift");
    let events = drifted.close_journal_and_parse();
    let fallback = events
        .iter()
        .find(|event| event["kind"] == "fallback")
        .unwrap_or_else(|| panic!("the drift fallback is journalled: {events:?}"));
    assert!(
        fallback["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("peregrine.lock"),
        "the drift reason names the pin: {fallback:?}"
    );

    let malformed = common::scratch("hm27-pin-bad");
    std::fs::write(malformed.join("peregrine.lock"), "9.9.9\nnot-a-version\n")
        .expect("pin writable");
    let error = PeregrinePin::load(&malformed)
        .expect_err("a malformed pin is refused")
        .diagnostic();
    assert_eq!(error.code().to_string(), "HBR-0712");
}

/// The upstream-gap register (HM-27 scope): peregrine gaps are recorded
/// as typed data — stable ids, non-empty notes — and a probed pgr older
/// than the contract minimum fails closed with `HBR-0714` naming the gap
/// (never a silent attempt, never a peregrine patch).
#[test]
fn upstream_gaps_are_registered_and_an_old_pgr_fails_closed() {
    let gaps = hbr_link::upstream_gaps();
    assert!(
        gaps.len() >= 2,
        "the register records the v0.22 documentation gaps"
    );
    let mut ids: Vec<&str> = gaps.iter().map(|gap| gap.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), gaps.len(), "gap ids are unique");
    assert!(
        gaps.iter().all(|gap| !gap.note.is_empty()),
        "every gap carries its note"
    );

    let common = common_hm27::setup_with_version("hm27-gap", true, "pgr (Peregrine) 0.21.0\n");
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let options = PgrLinkOptions::default();
    let forced = session_with_options(&common, key_config(&common.root), options.clone());
    let error = forced
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a below-contract pgr fails closed");
    assert_eq!(error.code().to_string(), "HBR-0714");
    assert!(
        error.message().contains("pgr-min-version"),
        "the refusal names the gap id: {}",
        error.message()
    );
    let auto = session_with_options(&common, key_config(&common.root), options);
    let _ = auto
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("auto falls back on the upstream gap");
    let events = common.close_journal_and_parse();
    let fallback = events
        .iter()
        .find(|event| event["kind"] == "fallback")
        .unwrap_or_else(|| panic!("the gap fallback is journalled: {events:?}"));
    assert!(
        fallback["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("pgr-min-version"),
        "the gap rides the fallback reason: {fallback:?}"
    );
}

/// The optional strict probe face (HM-27 scope: "probe by version,
/// fixture link, object-crate parse, optional pgr-verify --strict"): a
/// missing verifier or a failing strict run fails the probe closed
/// (`HBR-0703`); a green strict run probes through.
#[test]
fn the_strict_probe_gate_fails_closed() {
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let options = |pin: bool| PgrLinkOptions {
        strict_probe: true,
        pin: pin.then_some(PeregrinePin {
            version: "0.22.0".to_owned(),
            proto_version: None,
            checksum: None,
        }),
        ..PgrLinkOptions::default()
    };

    // No pgr-verify sibling: the strict gate cannot run — fail closed.
    let missing = common::setup("hm27-strict-missing", true);
    let session = session_with_options(&missing, key_config(&missing.root), options(true));
    let error = session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a missing verifier fails the strict probe");
    assert_eq!(error.code().to_string(), "HBR-0703");

    // A scripted failing strict run: probe failure, fail closed.
    let failing = common_hm27::setup_strict("hm27-strict-fail", true, 1);
    let session = session_with_options(&failing, key_config(&failing.root), options(true));
    let error = session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect_err("a failing strict run fails the probe");
    assert_eq!(error.code().to_string(), "HBR-0703");

    // A scripted green strict run: the probe goes through and links.
    let green = common_hm27::setup_strict("hm27-strict-green", true, 0);
    let session = session_with_options(&green, key_config(&green.root), options(true));
    let output = session
        .link(BackendConfig::Peregrine, &request(), &fx)
        .expect("a green strict run probes through");
    assert_eq!(output.digest.len(), 64);
}

/// `--trace` parses into `link_trace_span` events; a broken timeline is
/// a typed `HBR-0713` refusal.
#[test]
fn trace_parses_into_link_trace_span_events() {
    let common = common_hm27::setup_artifacts("hm27-trace", true, &PgrArtifacts::recorded());
    let fx = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let session = session_with_options(
        &common,
        key_config(&common.root),
        pgr_options(&common.root, true),
    );
    let output = session
        .link(BackendConfig::Auto, &request(), &fx)
        .expect("the pgr link runs");
    assert_eq!(
        output.trace_spans.len(),
        11,
        "the parsed recorded spans ride the output (the real timeline carries the \
         per-input task spans beside the phase spans)"
    );
    let events = common.close_journal_and_parse();
    let rendered = common_hm27::render_payload_events(&events, &["link_trace_span"]);
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_trace_events_v1.txt");
    golden_check_str(&golden, &rendered).expect("the trace events match the golden");

    let garbage = common_hm27::setup_artifacts("hm27-trace-bad", true, &PgrArtifacts::garbage());
    let options = PgrLinkOptions {
        trace: Some(PathBuf::from("build/pgr/trace.json")),
        ..PgrLinkOptions::default()
    };
    let error = session_with_options(&garbage, key_config(&garbage.root), options)
        .link(BackendConfig::Auto, &request(), &fx)
        .expect_err("an unparseable trace fails the link");
    assert_eq!(error.code().to_string(), "HBR-0713");
}
