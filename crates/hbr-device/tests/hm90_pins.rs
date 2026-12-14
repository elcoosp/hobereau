//! The HM-90 pin suite (`hbr-device`, the debugging integration). The
//! pins ride the real interfaces: the generated lldb init renders the
//! documented `settings set target.source-map` command over the
//! hermetic `@repo` tokens, the DAP adapter speaks the base-protocol
//! framing and the initialize/launch handshake with the generated
//! configuration through the spawn seam, the VS Code documents
//! validate against the recorded schema subsets, and the Mach-O
//! symbol-table scan gates the stripped-binary debug launch.
//!
//! Plan pins, quoted verbatim from `milestones/HM-90.md`:
//!
//! > **A1** "The generated lldb init maps @repo source paths to the
//! > current checkout so breakpoints resolve in hermetic builds (golden
//! > init plus T4 sample)."
//!
//! > **A2** "hobereau dap speaks DAP to a client and spawns lldb-dap
//! > with the generated configuration (protocol replay test)."
//!
//! > **A3** "launch.json and tasks.json generated for VS Code validate
//! > against its schema."
//!
//! > **A4** "Debug launch of a stripped binary without a dSYM is
//! > refused with a diagnostic."

use std::path::Path;
use std::sync::{Arc, Mutex};

use hbr_device::{
    DapAdapter, DapTransport, DebugLaunchSpec, LLDB_DAP_TYPE, LaunchConfiguration,
    ReplayDapTransport, ReplayDebuggerSpawn, TaskConfiguration, debug_launch_spec, decode_frame,
    encode_frame, generate_launch_json, generate_lldb_init, generate_tasks_json, is_stripped,
    validate_against_schema, write_vscode_documents,
};
use serde_json::{Value, json};

/// The recorded schema subsets (see `fixtures/device/provenance.md`).
const LAUNCH_SCHEMA: &str =
    include_str!("../../../fixtures/device/vscode-launch-schema-subset.json");
const TASKS_SCHEMA: &str = include_str!("../../../fixtures/device/vscode-tasks-schema-subset.json");

/// A fixture-shaped Mach-O: the full 32-byte `mach_header_64`,
/// one `LC_SEGMENT_64` (72 bytes) and one `LC_SYMTAB` (24 bytes)
/// — unstripped.
fn with_symtab() -> Vec<u8> {
    let mut bytes = Vec::from([
        0xCF, 0xFA, 0xED, 0xFE, // MH_MAGIC_64, little-endian
        0x01, 0x00, 0x00, 0x00, // cputype
        0x03, 0x00, 0x00, 0x00, // cpusubtype
        0x02, 0x00, 0x00, 0x00, // filetype = MH_EXECUTE
        0x02, 0x00, 0x00, 0x00, // ncmds = 2
        0x60, 0x00, 0x00, 0x00, // sizeofcmds = 96 (72 + 24)
        0x00, 0x00, 0x00, 0x00, // flags
        0x00, 0x00, 0x00, 0x00, // reserved
    ]);
    bytes.extend_from_slice(&[0x19, 0x00, 0x00, 0x00, 0x48, 0x00, 0x00, 0x00]);
    bytes.extend(std::iter::repeat_n(0u8, 64)); // the segment body
    bytes.extend_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00]);
    bytes.extend(std::iter::repeat_n(0u8, 16)); // the symtab body
    bytes
}

/// The stripped form: the same image without the 24-byte `LC_SYMTAB`.
fn stripped() -> Vec<u8> {
    let mut bytes = with_symtab();
    bytes.truncate(bytes.len() - 24);
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    bytes[20..24].copy_from_slice(&72u32.to_le_bytes());
    bytes
}

fn write_fixture(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("hbr-hm90-pins");
    std::fs::create_dir_all(&dir).expect("the temp dir creates");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("the fixture writes");
    path
}

// ---------------------------------------------------------------------------
// A1 — the generated lldb init maps @repo source paths to the current
// checkout so breakpoints resolve in hermetic builds (golden init plus
// T4 sample).
// ---------------------------------------------------------------------------

/// A1: the generated init renders the documented source-map command
/// deterministically (the golden), and the debug spec carries the same
/// render for the unstripped and the dSYM-loaded products.
#[test]
fn a1_the_generated_lldb_init_maps_the_repo_token_to_the_checkout() {
    let golden = include_str!("goldens/hm90_lldb_init.txt");
    let rendered = generate_lldb_init(Path::new("/fake/checkout"), None);
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm90_lldb_init.txt");
        std::fs::write(path, &rendered).expect("the golden writes");
    }
    assert_eq!(rendered, golden, "the init renders deterministically");
    assert!(
        rendered.contains("settings set target.source-map @repo /fake/checkout"),
        "the @repo token maps onto the checkout"
    );

    // The dSYM variant rides the symbol load (the T4 sample: a real
    // toolchain run replays this against the HM-48 dSYM output).
    let with_dsym = generate_lldb_init(
        Path::new("/fake/checkout"),
        Some(Path::new("/fake/build/App.dSYM")),
    );
    assert!(with_dsym.contains("target symbols add /fake/build/App.dSYM"));
}

/// A1 (end to end): the debug spec for an unstripped fixture binary
/// carries the generated init and the source-map pair.
#[test]
fn a1_the_debug_spec_carries_the_init_and_the_source_map() {
    let binary = write_fixture("spec-unstripped", &with_symtab());
    let spec: DebugLaunchSpec = debug_launch_spec(&binary, Path::new("/fake/checkout"), None)
        .expect("the unstripped binary debugs");
    assert!(spec.dsym.is_none());
    assert_eq!(
        spec.source_map,
        vec![("@repo".to_owned(), "/fake/checkout".to_owned())]
    );
    assert!(
        spec.lldb_init
            .contains("settings set target.source-map @repo /fake/checkout")
    );
}

// ---------------------------------------------------------------------------
// A2 — hobereau dap speaks DAP to a client and spawns lldb-dap with the
// generated configuration (protocol replay test).
// ---------------------------------------------------------------------------

/// The recorded client session: initialize, then launch with a
/// client-chosen program and args.
fn recorded_client_session() -> Vec<Value> {
    vec![
        json!({
            "seq": 1, "type": "request", "command": "initialize",
            "arguments": {"adapterID": "vscode", "clientName": "Visual Studio Code"}
        }),
        json!({
            "seq": 2, "type": "request", "command": "launch",
            "arguments": {"program": "/client/chosen/App", "args": ["--flag"]}
        }),
    ]
}

/// The recorded debugger session: the initialize reply, then the
/// launch response.
fn recorded_debugger_session() -> Vec<Value> {
    vec![
        json!({
            "seq": 1, "type": "response", "request_seq": 1, "success": true,
            "command": "initialize", "body": {"supportsConfigurationDoneRequest": true}
        }),
        json!({
            "seq": 2, "type": "response", "request_seq": 2, "success": true,
            "command": "launch"
        }),
    ]
}

/// The generated configuration the debug flow produced.
fn generated_config() -> LaunchConfiguration {
    LaunchConfiguration {
        name: "hobereau debug (simulator)".to_owned(),
        program: "@repo/build/Runner.app/Runner".to_owned(),
        args: Vec::new(),
        cwd: None,
        env: std::collections::BTreeMap::default(),
        init_commands: vec!["command source /fake/checkout/build/lldb-init.txt".to_owned()],
        source_map: vec![("@repo".to_owned(), "/fake/checkout".to_owned())],
        stop_on_entry: true,
        console: Some("integratedTerminal".to_owned()),
        pre_run_commands: Vec::new(),
    }
}

/// A2: the replay session drives the real adapter — the initialize
/// handshake answers the documented capabilities, the launch spawns the
/// debugger with the planned argv and the merged configuration, and
/// the debugger's messages relay to the client.
#[test]
fn a2_the_dap_adapter_speaks_dap_and_spawns_lldb_dap_with_the_generated_config() {
    let client_journal = Arc::new(Mutex::new(Vec::new()));
    let client =
        ReplayDapTransport::from_bodies(&recorded_client_session(), client_journal.clone());
    let spawn = ReplayDebuggerSpawn {
        argv: Arc::new(Mutex::new(Vec::new())),
        debugger_bodies: recorded_debugger_session(),
        journal: Arc::new(Mutex::new(Vec::new())),
    };
    let mut adapter = DapAdapter::new(client, spawn, generated_config(), Vec::new());
    let report = adapter.serve().expect("the replay session completes");

    // The spawn: lldb-dap, no extra arguments.
    assert_eq!(report.debugger_argv, vec!["lldb-dap".to_owned()]);
    // The merged launch arguments: the client's program wins, the
    // generated source-map/init commands ride, the required trio keeps
    // the documented identity.
    assert_eq!(report.launch_arguments["type"], LLDB_DAP_TYPE);
    assert_eq!(report.launch_arguments["request"], "launch");
    assert_eq!(report.launch_arguments["program"], "/client/chosen/App");
    assert_eq!(report.launch_arguments["args"], json!(["--flag"]));
    assert_eq!(
        report.launch_arguments["sourceMap"],
        json!([["@repo", "/fake/checkout"]])
    );
    assert_eq!(
        report.launch_arguments["initCommands"],
        json!(["command source /fake/checkout/build/lldb-init.txt"])
    );
    assert_eq!(report.launch_arguments["stopOnEntry"], json!(true));
    // The client saw the capabilities response, the debugger's
    // initialize reply and the launch response.
    let to_client = client_journal.lock().expect("the journal drains").clone();
    assert_eq!(
        to_client.len(),
        3,
        "capabilities + relayed initialize + launch response"
    );
    assert_eq!(to_client[0]["command"], "initialize");
    assert_eq!(
        to_client[0]["body"]["supportsConfigurationDoneRequest"],
        json!(true)
    );
    assert_eq!(
        to_client[1]["command"], "initialize",
        "the debugger reply relays"
    );
    assert_eq!(
        to_client[2]["command"], "launch",
        "the launch response relays"
    );
    assert_eq!(report.client_messages, 2);
    assert_eq!(report.relayed_to_client, 2);
}

/// A2 (framing): the base-protocol frame round-trips and the
/// malformed frames refuse typed.
#[test]
fn a2_the_base_protocol_framing_round_trips_and_refuses() {
    let body = br#"{"seq":1,"type":"request"}"#;
    let frame = encode_frame(body);
    let header = String::from_utf8_lossy(&frame[..frame.len() - body.len()]).to_string();
    assert!(
        header.starts_with("Content-Length: "),
        "the documented header"
    );
    let (decoded, consumed) = decode_frame(&frame)
        .expect("the frame decodes")
        .expect("the frame is complete");
    assert_eq!(decoded, body.to_vec());
    assert_eq!(consumed, frame.len());
    // A partial header is not yet a frame.
    let partial = b"Content-Length: 5\r\n";
    assert!(
        decode_frame(partial)
            .expect("a partial buffer is not an error")
            .is_none()
    );
    // A complete header without Content-Length refuses typed.
    let malformed = b"X-Other: 1\r\n\r\n{}";
    let err = decode_frame(malformed).expect_err("the header without Content-Length refuses");
    assert!(matches!(
        err,
        hbr_device::DeviceError::DapFrameUnreadable { .. }
    ));
    assert_eq!(err.diagnostic().code().raw(), 1622);
}

/// A2 (handshake order): a launch before initialize refuses typed.
#[test]
fn a2_a_launch_before_initialize_refuses_typed() {
    let client_journal = Arc::new(Mutex::new(Vec::new()));
    let client = ReplayDapTransport::from_bodies(
        &[json!({"seq": 1, "type": "request", "command": "launch", "arguments": {}})],
        client_journal,
    );
    let spawn = ReplayDebuggerSpawn {
        argv: Arc::new(Mutex::new(Vec::new())),
        debugger_bodies: Vec::new(),
        journal: Arc::new(Mutex::new(Vec::new())),
    };
    let mut adapter = DapAdapter::new(client, spawn, generated_config(), Vec::new());
    let err = adapter
        .serve()
        .expect_err("the out-of-order launch refuses");
    assert!(matches!(
        err,
        hbr_device::DeviceError::DapHandshakeInvalid { .. }
    ));
    assert_eq!(err.diagnostic().code().raw(), 1623);
}

// ---------------------------------------------------------------------------
// A3 — launch.json and tasks.json generated for VS Code validate
// against its schema.
// ---------------------------------------------------------------------------

/// A3: the generated documents write under the checkout's `.vscode/`
/// only after validating against the recorded schema subsets; the
/// written bodies parse and re-validate.
#[test]
fn a3_the_generated_vscode_documents_validate_against_the_schema() {
    let launch_schema: Value = serde_json::from_str(LAUNCH_SCHEMA).expect("the schema parses");
    let tasks_schema: Value = serde_json::from_str(TASKS_SCHEMA).expect("the schema parses");
    let config = LaunchConfiguration {
        name: "Debug Runner (device, launch-stopped)".to_owned(),
        program: "/fake/checkout/build/Runner.app/Runner".to_owned(),
        args: Vec::new(),
        cwd: Some("/fake/checkout".to_owned()),
        env: std::collections::BTreeMap::default(),
        init_commands: vec!["command source /fake/checkout/build/lldb-init.txt".to_owned()],
        source_map: vec![("@repo".to_owned(), "/fake/checkout".to_owned())],
        stop_on_entry: true,
        console: Some("internalConsole".to_owned()),
        pre_run_commands: Vec::new(),
    };
    let task = TaskConfiguration {
        label: "hobereau build (hermetic)".to_owned(),
        task_type: "shell".to_owned(),
        command: "hobereau".to_owned(),
        args: vec!["build".to_owned()],
        group: Some("build".to_owned()),
        problem_matcher: None,
    };
    let dir = std::env::temp_dir().join("hbr-hm90-vscode/.vscode");
    let written = write_vscode_documents(
        &dir,
        std::slice::from_ref(&config),
        std::slice::from_ref(&task),
        &launch_schema,
        &tasks_schema,
    )
    .expect("the documents write");
    assert_eq!(written.len(), 2);
    let launch_body = std::fs::read_to_string(dir.join("launch.json")).expect("the launch reads");
    let tasks_body = std::fs::read_to_string(dir.join("tasks.json")).expect("the tasks read");
    let launch_doc: Value = serde_json::from_str(&launch_body).expect("the launch parses");
    let tasks_doc: Value = serde_json::from_str(&tasks_body).expect("the tasks parse");
    validate_against_schema(&launch_doc, &launch_schema).expect("the written launch validates");
    validate_against_schema(&tasks_doc, &tasks_schema).expect("the written tasks validate");
    assert_eq!(launch_doc["configurations"][0]["type"], LLDB_DAP_TYPE);
    assert_eq!(tasks_doc["tasks"][0]["label"], "hobereau build (hermetic)");

    // A structurally-invalid document refuses with the schema's own
    // path text (the validator is the pin's enforcement).
    let missing = json!({"version": "0.2.0", "configurations": [{"name": "x"}]});
    let err = validate_against_schema(&missing, &launch_schema)
        .expect_err("the config without type/request refuses");
    assert!(format!("{err}").contains("missing the required property"));
}

/// A3 (the generation itself is pinned): the launch and tasks renders
/// are deterministic and carry the documented versions.
#[test]
fn a3_the_generation_is_deterministic_with_the_documented_versions() {
    let config = LaunchConfiguration {
        name: "Debug Runner".to_owned(),
        program: "@repo/build/Runner.app/Runner".to_owned(),
        ..Default::default()
    };
    let task = TaskConfiguration {
        label: "hobereau build".to_owned(),
        task_type: "shell".to_owned(),
        command: "hobereau".to_owned(),
        args: Vec::new(),
        group: Some("build".to_owned()),
        problem_matcher: None,
    };
    let launch = generate_launch_json(std::slice::from_ref(&config));
    let tasks = generate_tasks_json(std::slice::from_ref(&task));
    assert!(launch.contains("\"version\": \"0.2.0\""));
    assert!(tasks.contains("\"version\": \"2.0.0\""));
    assert_eq!(launch, generate_launch_json(std::slice::from_ref(&config)));
    assert_eq!(tasks, generate_tasks_json(std::slice::from_ref(&task)));
}

// ---------------------------------------------------------------------------
// A4 — debug launch of a stripped binary without a dSYM is refused with
// a diagnostic.
// ---------------------------------------------------------------------------

/// A4: the stripped binary without a dSYM refuses typed; the same
/// binary with an explicit dSYM and the unstripped binary both pass.
#[test]
fn a4_a_stripped_binary_without_a_dsym_refuses_with_a_diagnostic() {
    let stripped = write_fixture("pins-stripped", &stripped());
    assert!(is_stripped(&stripped).expect("the stripped state reads"));
    let err = debug_launch_spec(&stripped, Path::new("/fake/checkout"), None)
        .expect_err("the stripped binary without a dSYM refuses");
    match &err {
        hbr_device::DeviceError::StrippedWithoutDsym { detail } => {
            assert!(detail.contains("no symbol table"));
        }
        other => panic!("expected StrippedWithoutDsym, got {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1620);
    assert!(
        !err.diagnostic().remediation().is_empty(),
        "the refusal carries its remediation"
    );
    // The same binary with an explicit dSYM passes the gate.
    let dsym = std::env::temp_dir().join("hbr-hm90-pins/Provided.dSYM");
    std::fs::create_dir_all(&dsym).expect("the dSYM bundle creates");
    let spec = debug_launch_spec(&stripped, Path::new("/fake/checkout"), Some(&dsym))
        .expect("the explicit dSYM satisfies the gate");
    assert_eq!(spec.dsym.as_deref(), Some(dsym.as_path()));
    // The unstripped binary needs no dSYM.
    let unstripped = write_fixture("pins-unstripped", &with_symtab());
    let spec = debug_launch_spec(&unstripped, Path::new("/fake/checkout"), None)
        .expect("the unstripped binary debugs");
    assert!(spec.dsym.is_none());
}

/// A DAP transport smoke check the module tests reuse: the replay
/// client transport journals what it receives (the adapter's own
/// responses) through the shared journal.
#[test]
fn the_replay_client_transport_journals_the_adapter_bodies() {
    let journal = Arc::new(Mutex::new(Vec::new()));
    let mut transport = ReplayDapTransport::from_bodies(
        &[json!({"seq": 1, "type": "response", "command": "initialize"})],
        journal.clone(),
    );
    transport
        .send(br#"{"ping": true}"#)
        .expect("the replay transport journals");
    let entries = journal.lock().expect("the journal drains").clone();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["ping"], json!(true));
    // The recorded body rides through recv.
    let body = transport
        .recv()
        .expect("the recorded body reads")
        .expect("present");
    let message: Value = serde_json::from_slice(&body).expect("the body parses");
    assert_eq!(message["command"], "initialize");
}
