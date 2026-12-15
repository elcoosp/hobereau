//! The HM-96 slice-b pin suite (`hbr-device`): the socket transport
//! and the recompile-deliver loop over the `hot-reload-v1` protocol
//! with the fake agent. The agent is the fake the pin names; the
//! socket is real — the [`FakeAgent`] binds a Unix-domain listener in
//! the test's temp tree and [`hbr_device::reload::AgentSocketLink`]
//! connects to it with the same `connect(2)` the simulator/macOS lane
//! runs, so the T2 lane exercises the real framing bytes end to end.
//!
//! Plan pins, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A2** "hobereau hot recompiles a changed file into a replacement
//! > dylib and delivers it to the agent over the socket protocol (fake
//! > agent test)."

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use hbr_device::DeviceError;
use hbr_device::fake_agent::{AgentFault, FakeAgent};
use hbr_device::reload::{
    AgentSocketLink, HotReloadRunner, ReloadPlan, frame, hello_body, load_body,
};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_model::DestinationSpec;

/// The golden wire transcript (update with `HBR_UPDATE_GOLDENS=1`).
const FRAMES_GOLDEN: &str = include_str!("goldens/hm96_reload_frames.txt");

/// The replacement dylib body the fake link produces (deterministic —
/// the same bytes the delivery must carry and the report must digest).
const DYLIB_BYTES: &[u8] = b"the replacement dylib body the fake ld link writes";

fn rewrite_golden(name: &str, body: &str) {
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/").to_owned() + name;
        std::fs::write(path, body).expect("the golden rewrites");
    }
}

fn sim_spec(platform: &str) -> DestinationSpec {
    DestinationSpec {
        platform: Some(platform.to_owned()),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some("iPhone 15".to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    }
}

/// The per-test scratch root and agent socket (distinct per tag — the
/// suite runs its tests in parallel).
fn scratch(tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join("hbr-hm96-slice-b").join(tag);
    std::fs::create_dir_all(&dir).expect("the scratch tree creates");
    (dir.clone(), dir.join("agent.sock"))
}

fn reload_plan(root: &Path, socket: &Path) -> ReloadPlan {
    let mut settings = BTreeMap::new();
    // The ADR's supported constructs lower through the settings catalog
    // (the two frontend flags the Previews engine builds with ride
    // `OTHER_SWIFT_FLAGS` — the same way every other setting lowers).
    settings.insert(
        "OTHER_SWIFT_FLAGS".to_owned(),
        "-enable-implicit-dynamic -enable-private-imports".to_owned(),
    );
    ReloadPlan {
        root: root.to_path_buf(),
        spec: sim_spec("iOS Simulator"),
        configuration: "Debug".to_owned(),
        product_name: "OvernightTextEditor".to_owned(),
        changed_file: "Sources/OvernightTextEditor/View.swift".to_owned(),
        sources: vec![
            "Sources/OvernightTextEditor/main.swift".to_owned(),
            "Sources/OvernightTextEditor/View.swift".to_owned(),
        ],
        module_dir: "build/iphonesimulator/OvernightTextEditor".to_owned(),
        triple: "arm64-apple-ios13.0-simulator".to_owned(),
        min_os: "13.0".to_owned(),
        arch: "arm64".to_owned(),
        platform: "ios-simulator".to_owned(),
        sdk_root: None,
        toolchain_fingerprint: "fp-hm96-slice-b".to_owned(),
        settings,
        ld_path: PathBuf::from("ld"),
        agent_socket: socket.to_path_buf(),
    }
}

/// The scripted build: the compile produces the module's objects (the
/// output-file-map convention's paths), the link produces the
/// replacement dylib (the bytes the assertions carry).
fn build_driver() -> FakeDriver {
    let module_dir = "build/iphonesimulator/OvernightTextEditor";
    FakeDriver::new(vec![
        ScriptStep::new(&["swiftc", "-module-name"], ToolResponse::plain(0, "", ""))
            .creates(
                format!("{module_dir}/Sources/OvernightTextEditor/main.o"),
                b"obj-main".to_vec(),
            )
            .creates(
                format!("{module_dir}/Sources/OvernightTextEditor/View.o"),
                b"obj-view".to_vec(),
            ),
        ScriptStep::new(&["ld", "-o"], ToolResponse::plain(0, "", "")).creates(
            format!("{module_dir}/OvernightTextEditor.debug.dylib"),
            DYLIB_BYTES.to_vec(),
        ),
    ])
}

// ---------------------------------------------------------------------------
// A2 — the pin test: recompile → replacement dylib → deliver over the
// real socket to the fake agent.
// ---------------------------------------------------------------------------

/// **A2** "hobereau hot recompiles a changed file into a replacement
/// dylib and delivers it to the agent over the socket protocol (fake
/// agent test)." (T2): the loop gates, recompiles through the real
/// seams (the compile argv rides `swift_compile_argv` with the two
/// frontend flags lowered from the settings catalog; the link rides
/// hbr-link's `Ld64Linker` with the `@rpath/<name>.debug.dylib`
/// install name), delivers the dylib bytes over the real Unix socket
/// to the fake agent, and the agent's journal shows the `hello`
/// announcement (product, dylib name, byte size), the byte-identical
/// body and the `load` op.
#[test]
fn a2_hobereau_hot_recompiles_a_changed_file_into_a_replacement_dylib_and_delivers_it_to_the_agent_over_the_socket_protocol()
 {
    let (root, socket) = scratch("pin");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || agent.serve(AgentFault::None)
    });

    let driver = Arc::new(build_driver());
    let driver_dyn: Arc<dyn ToolDriver> = driver.clone();
    let runner = HotReloadRunner::new(driver_dyn);
    let mut link = AgentSocketLink::connect(&socket).expect("the real link connects");
    let report = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect("the recompile-deliver loop delivers");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    // The report names the replacement dylib and the delivered bytes.
    assert_eq!(
        report.dylib_name, "OvernightTextEditor.debug.dylib",
        "the layout names the sibling debug dylib"
    );
    assert_eq!(
        report.dylib_install_name, "@rpath/OvernightTextEditor.debug.dylib",
        "the install name is the rpath form"
    );
    assert_eq!(
        report.delivered_bytes,
        DYLIB_BYTES.len(),
        "the delivery carries the whole dylib"
    );
    assert_eq!(
        report.digest,
        blake3::hash(DYLIB_BYTES).to_hex().to_string(),
        "the digest is the link output's BLAKE3"
    );

    // The fake agent's journal: the announcement, the byte-identical
    // body, the load op.
    let hello = agent.hello().expect("the agent received the hello");
    assert_eq!(hello.app, "OvernightTextEditor");
    assert_eq!(hello.dylib, "OvernightTextEditor.debug.dylib");
    assert_eq!(hello.size, DYLIB_BYTES.len());
    assert_eq!(
        agent.body().as_deref(),
        Some(DYLIB_BYTES),
        "the delivered bytes are byte-identical"
    );
    assert_eq!(agent.ops(), vec!["hello", "body", "load"]);

    // The real seams rode: the compile argv carries the two frontend
    // flags (lowered from the settings catalog) and the module name;
    // the link argv carries the install name and the dylib output.
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 2, "one compile and one link spawn");
    let compile = &invocations[0].argv;
    assert_eq!(compile[0], "swiftc");
    assert!(
        compile.contains(&"-enable-implicit-dynamic".to_owned())
            && compile.contains(&"-enable-private-imports".to_owned()),
        "the replacement compile lowers the supported constructs: {compile:?}"
    );
    assert!(
        compile.contains(&"-output-file-map".to_owned()),
        "the compile plans through the output-file-map seam"
    );
    let link_argv = &invocations[1].argv;
    assert_eq!(link_argv[0], "ld");
    let install = link_argv
        .iter()
        .position(|a| a == "-install_name")
        .map(|i| link_argv[i + 1].as_str())
        .expect("the link spells the install name");
    assert_eq!(install, "@rpath/OvernightTextEditor.debug.dylib");
}

// ---------------------------------------------------------------------------
// A2 — the typed refusals around the loop.
// ---------------------------------------------------------------------------

/// A2 (refusal half): the agent's `error` reply refuses the delivery
/// typed [`DeviceError::HotReloadAgentRefused`] (HBR-1633) carrying
/// the agent's own code and detail.
#[test]
fn a2_the_agent_refusal_refuses_the_delivery_typed() {
    let (root, socket) = scratch("refuse");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || {
            agent.serve(AgentFault::Refuse {
                code: "staging-full",
                detail: "the agent staging area is full",
            })
        }
    });

    let runner = HotReloadRunner::new(Arc::new(build_driver()));
    let mut link = AgentSocketLink::connect(&socket).expect("the real link connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the agent refusal refuses");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    assert!(
        matches!(err, DeviceError::HotReloadAgentRefused { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1633);
    assert!(
        err.to_string().contains("staging-full"),
        "the diagnostic carries the agent's code: {err}"
    );
}

/// A2 (protocol half): a wrong protocol version refuses BEFORE any
/// payload or op read — the version gate is the first field the host
/// checks on every agent message ([`DeviceError::
/// HotReloadProtocolInvalid`], HBR-1632).
#[test]
fn a2_a_wrong_protocol_version_refuses_before_any_payload() {
    let (root, socket) = scratch("version");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || agent.serve(AgentFault::WrongVersion(2))
    });

    let runner = HotReloadRunner::new(Arc::new(build_driver()));
    let mut link = AgentSocketLink::connect(&socket).expect("the real link connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the version mismatch refuses");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    assert!(
        matches!(err, DeviceError::HotReloadProtocolInvalid { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1632);
}

/// A2 (protocol half): a frame that does not read as the protocol's
/// JSON refuses typed (HBR-1632).
#[test]
fn a2_a_malformed_frame_refuses_typed() {
    let (root, socket) = scratch("garbage");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || agent.serve(AgentFault::Garbage)
    });

    let runner = HotReloadRunner::new(Arc::new(build_driver()));
    let mut link = AgentSocketLink::connect(&socket).expect("the real link connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the garbage frame refuses");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    assert!(
        matches!(err, DeviceError::HotReloadProtocolInvalid { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1632);
}

/// A2 (protocol half): the agent's `staged` echo must name the size
/// the host announced; a mismatch refuses typed (HBR-1632) — the
/// delivery is never assumed complete.
#[test]
fn a2_a_staged_size_mismatch_refuses_typed() {
    let (root, socket) = scratch("staged");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || agent.serve(AgentFault::OversizeStaged)
    });

    let runner = HotReloadRunner::new(Arc::new(build_driver()));
    let mut link = AgentSocketLink::connect(&socket).expect("the real link connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the staged mismatch refuses");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    assert!(
        matches!(err, DeviceError::HotReloadProtocolInvalid { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1632);
}

/// A2 (gate half): the slice-a gate rides FIRST — a device
/// destination refuses typed (HBR-1630) before any compile spawn and
/// before any agent contact (the driver journal stays empty and the
/// agent is never connected).
#[test]
fn a2_the_gate_rides_before_any_compile_or_delivery() {
    let (root, socket) = scratch("gate");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));

    let driver = Arc::new(build_driver());
    let driver_dyn: Arc<dyn ToolDriver> = driver.clone();
    let mut plan = reload_plan(&root, &socket);
    plan.spec = sim_spec("iOS");
    let runner = HotReloadRunner::new(driver_dyn);
    let err = runner
        .reload(
            &plan,
            &mut AgentSocketLink::connect(&socket).expect("connects"),
        )
        .expect_err("the device destination refuses");

    assert!(
        matches!(err, DeviceError::HotReloadDeviceRefused { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1630);
    assert!(
        driver.invocations().is_empty(),
        "no spawn rides a gated-out reload"
    );
    assert!(agent.ops().is_empty(), "the agent was never contacted");
}

/// A2 (build half): a failed recompile refuses typed
/// ([`DeviceError::HotReloadRecompileFailed`], HBR-1634) — the
/// compile's non-zero exit maps with the captured stderr in the
/// detail; a failed link maps through the same refusal.
#[test]
fn a2_a_failed_recompile_refuses_typed() {
    let (root, socket) = scratch("compile-fail");
    // A bound socket so the link connects — the compile fails before
    // the delivery ever rides it.
    let _idle = FakeAgent::listen(&socket).expect("the idle agent listens");
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["swiftc", "-module-name"],
        ToolResponse::plain(
            1,
            "",
            "View.swift:1:1: error: cannot find 'NotAThing' in scope",
        ),
    )]);
    let runner = HotReloadRunner::new(Arc::new(failing));
    let mut link = AgentSocketLink::connect(&socket).expect("connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the failed compile refuses");

    assert!(
        matches!(err, DeviceError::HotReloadRecompileFailed { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1634);
    assert!(
        err.to_string().contains("cannot find 'NotAThing'"),
        "the diagnostic carries the compile's stderr: {err}"
    );

    // The link half: the compile succeeds, the link exits non-zero.
    let (root, socket) = scratch("link-fail");
    let _idle = FakeAgent::listen(&socket).expect("the idle agent listens");
    let failing_link = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc", "-module-name"], ToolResponse::plain(0, "", "")).creates(
            "build/iphonesimulator/OvernightTextEditor/Sources/OvernightTextEditor/main.o",
            b"obj-main".to_vec(),
        ),
        ScriptStep::new(
            &["ld", "-o"],
            ToolResponse::plain(1, "", "ld: undefined symbol: _main"),
        ),
    ]);
    let failing_dyn: Arc<dyn ToolDriver> = Arc::new(failing_link);
    let runner = HotReloadRunner::new(failing_dyn);
    let mut link = AgentSocketLink::connect(&socket).expect("connects");
    let err = runner
        .reload(&reload_plan(&root, &socket), &mut link)
        .expect_err("the failed link refuses");

    assert!(
        matches!(err, DeviceError::HotReloadRecompileFailed { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1634);
}

/// A2 (transport half): connecting to a socket no agent listens on
/// refuses typed ([`DeviceError::HotReloadAgentRefused`], HBR-1633) —
/// the real link's syscall failure is the honest "not runnable here".
#[test]
fn a2_an_absent_agent_refuses_the_link_typed() {
    let (_root, socket) = scratch("absent");
    let connect_err = AgentSocketLink::connect(&socket).expect_err("no listener refuses");

    assert!(
        matches!(connect_err, DeviceError::HotReloadAgentRefused { .. }),
        "got: {connect_err:?}"
    );
    assert_eq!(connect_err.diagnostic().code().raw(), 1633);

    // The loop-side caller sees the same refusal: the connect happens
    // before `reload` may run, so nothing spawns and nothing delivers.
    // The gate and the recompile never ride a dead link.
}

// ---------------------------------------------------------------------------
// A2 — the wire contract (golden).
// ---------------------------------------------------------------------------

/// A2 (wire golden): the host's two JSON frames — the `hello`
/// announcement and the `load` request — render the documented
/// `hot-reload-v1` shapes; the framing prefixes the 4-byte
/// big-endian length. The transcript compares against the checked-in
/// golden (update with `HBR_UPDATE_GOLDENS=1`).
#[test]
fn a2_the_wire_frames_match_the_golden() {
    let hello = frame(&hello_body(
        "OvernightTextEditor",
        "OvernightTextEditor.debug.dylib",
        42,
    ));
    let load = frame(&load_body());
    let mut transcript = String::new();
    transcript.push_str("# The hot-reload-v1 host frames (HM-96 slice b): the 4-byte\n");
    transcript.push_str("# big-endian length prefix, then the UTF-8 JSON body. The\n");
    transcript.push_str("# dylib body rides its own raw frame of exactly the announced\n");
    transcript.push_str("# size between `hello` and `load`.\n");
    for (name, frame) in [("hello", hello), ("load", load)] {
        let (len, body) = frame.split_at(4);
        let mut hex = String::new();
        for b in len {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        transcript.push_str(name);
        transcript.push_str(": ");
        transcript.push_str(&hex);
        transcript.push_str(" | ");
        let text = String::from_utf8_lossy(body);
        transcript.push_str(&text);
        transcript.push('\n');
    }
    rewrite_golden("hm96_reload_frames.txt", &transcript);
    assert_eq!(transcript, FRAMES_GOLDEN, "the wire transcript is pinned");
}
