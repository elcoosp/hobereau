//! The HM-90 runnable demo (`examples/lldb_init.rs`): the debugging
//! path end to end on this host — the lldb init generates from the
//! hermetic build's `@repo` tokens, the VS Code documents generate and
//! validate against the recorded schema subsets, and the DAP adapter
//! drives the recorded client/debugger session through the real
//! handshake. Run with:
//!
//! ```sh
//! cargo run -p hbr-device --example lldb_init
//! ```

use std::path::Path;
use std::sync::{Arc, Mutex};

use hbr_device::{
    DapAdapter, LLDB_DAP_TYPE, LaunchConfiguration, ReplayDapTransport, ReplayDebuggerSpawn,
    TaskConfiguration, debug_launch_spec, generate_launch_json, generate_lldb_init,
    validate_against_schema, write_vscode_documents,
};
use serde_json::{Value, json};

/// The recorded schema subsets (see `fixtures/device/provenance.md`).
const LAUNCH_SCHEMA: &str =
    include_str!("../../../fixtures/device/vscode-launch-schema-subset.json");
const TASKS_SCHEMA: &str = include_str!("../../../fixtures/device/vscode-tasks-schema-subset.json");

fn main() {
    let checkout = Path::new("/fake/checkout");
    // 1. The lldb init: the @repo token maps onto the checkout so the
    //    DWARF paths resolve; the dSYM variant adds the symbol load.
    let init = generate_lldb_init(checkout, None);
    println!("the generated lldb init:");
    for line in init.lines() {
        println!("  {line}");
    }
    let with_dsym = generate_lldb_init(checkout, Some(Path::new("/fake/build/Runner.dSYM")));
    println!(
        "with a dSYM the init adds: {}",
        with_dsym.lines().last().unwrap_or_default()
    );

    // 2. The debug spec: the fixture-shaped binary (unstripped) debugs
    //    without a dSYM; the stripped variant refuses.
    let dir = std::env::temp_dir().join("hbr-lldb-init-example");
    std::fs::create_dir_all(&dir).expect("the temp dir creates");
    let binary = dir.join("Runner");
    std::fs::write(&binary, fixture_binary()).expect("the fixture writes");
    let spec = debug_launch_spec(&binary, checkout, None).expect("the unstripped binary debugs");
    println!(
        "the debug spec carries {} source-map pair(s) and the init ({} bytes)",
        spec.source_map.len(),
        spec.lldb_init.len()
    );

    // 3. The VS Code documents: generate and validate against the
    //    recorded schema subsets, then write under the fake checkout's
    //    .vscode/ (the fake path keeps the example side-effect-free on
    //    real checkouts).
    let launch_schema: Value = serde_json::from_str(LAUNCH_SCHEMA).expect("the schema parses");
    let tasks_schema: Value = serde_json::from_str(TASKS_SCHEMA).expect("the schema parses");
    let config = LaunchConfiguration {
        name: "Debug Runner (simulator)".to_owned(),
        program: "@repo/build/Runner.app/Runner".to_owned(),
        init_commands: vec!["command source /fake/checkout/build/lldb-init.txt".to_owned()],
        source_map: vec![("@repo".to_owned(), "/fake/checkout".to_owned())],
        stop_on_entry: true,
        console: Some("integratedTerminal".to_owned()),
        ..Default::default()
    };
    let task = TaskConfiguration {
        label: "hobereau build (hermetic)".to_owned(),
        task_type: "shell".to_owned(),
        command: "hobereau".to_owned(),
        args: vec!["build".to_owned()],
        group: Some("build".to_owned()),
        problem_matcher: None,
    };
    let vscode_dir = dir.join(".vscode");
    let written = write_vscode_documents(
        &vscode_dir,
        std::slice::from_ref(&config),
        std::slice::from_ref(&task),
        &launch_schema,
        &tasks_schema,
    )
    .expect("the documents write and validate");
    println!(
        "the .vscode documents validated and wrote: {}",
        written
            .iter()
            .map(|path| path.file_name().map(|n| n.to_string_lossy().to_string()))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
            .join(", ")
    );
    let launch_body = generate_launch_json(std::slice::from_ref(&config));
    let document: Value = serde_json::from_str(&launch_body).expect("the document parses");
    println!(
        "the launch configuration carries type={type}, request={request}, program={program}",
        type = document["configurations"][0]["type"],
        request = document["configurations"][0]["request"],
        program = document["configurations"][0]["program"]
    );
    validate_against_schema(&document, &launch_schema).expect("the generated doc validates");

    // 4. The DAP adapter: the recorded client/debugger session drives
    //    the real handshake (capabilities out, the spawn with the
    //    generated configuration, the relay back).
    let client_journal = Arc::new(Mutex::new(Vec::new()));
    let client = ReplayDapTransport::from_bodies(
        &[
            json!({"seq": 1, "type": "request", "command": "initialize",
                   "arguments": {"adapterID": "vscode"}}),
            json!({"seq": 2, "type": "request", "command": "launch",
                   "arguments": {}}),
        ],
        client_journal.clone(),
    );
    let spawn = ReplayDebuggerSpawn {
        argv: Arc::new(Mutex::new(Vec::new())),
        debugger_bodies: vec![
            json!({"seq": 1, "type": "response", "request_seq": 1, "success": true,
                   "command": "initialize", "body": {}}),
            json!({"seq": 2, "type": "response", "request_seq": 2, "success": true,
                   "command": "launch"}),
        ],
        journal: Arc::new(Mutex::new(Vec::new())),
    };
    let mut adapter = DapAdapter::new(client, spawn, config, Vec::new());
    let report = adapter.serve().expect("the replay session completes");
    println!(
        "the DAP session spawned {:?} and relayed {} debugger message(s)",
        report.debugger_argv, report.relayed_to_client
    );
    let to_client = client_journal.lock().expect("the journal drains").clone();
    for message in &to_client {
        println!(
            "  → client: {} {}",
            message["type"],
            message["command"].as_str().unwrap_or("(event)")
        );
    }
    println!("the lldb-dap type the launch configuration names: {LLDB_DAP_TYPE}");
}

/// The fixture-shaped Mach-O (unstripped): the 32-byte header, one
/// `LC_SEGMENT_64`, one `LC_SYMTAB` — the same shape the debug module's
/// unit tests ride.
fn fixture_binary() -> Vec<u8> {
    let mut bytes = Vec::from([
        0xCF, 0xFA, 0xED, 0xFE, // MH_MAGIC_64, little-endian
        0x01, 0x00, 0x00, 0x00, // cputype
        0x03, 0x00, 0x00, 0x00, // cpusubtype
        0x02, 0x00, 0x00, 0x00, // filetype = MH_EXECUTE
        0x02, 0x00, 0x00, 0x00, // ncmds = 2
        0x60, 0x00, 0x00, 0x00, // sizeofcmds = 96
        0x00, 0x00, 0x00, 0x00, // flags
        0x00, 0x00, 0x00, 0x00, // reserved
    ]);
    bytes.extend_from_slice(&[0x19, 0x00, 0x00, 0x00, 0x48, 0x00, 0x00, 0x00]);
    bytes.extend(std::iter::repeat_n(0u8, 64));
    bytes.extend_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00]);
    bytes.extend(std::iter::repeat_n(0u8, 16));
    bytes
}
