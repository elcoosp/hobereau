//! HM-108 pin contract tests (`hbr-mcp`: the MCP server for AI agents):
//! the protocol surface over the real seams (the CLI verb dispatch, the
//! real pipeline with the MCP-owned cancel token, the journal reader,
//! the registry). Every acceptance pin from `milestones/HM-108.md` that
//! is T2-provable is quoted verbatim above the test that encodes it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FixtureTree, golden_check_pretty_json};
use hbr_mcp::{McpConfig, McpSession, McpSessionConfig, Message, RequestId, tool_specs, validate};
use serde_json::Value;

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-mcp-hm108-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Places the pinned `SwiftPM` fixture package named `HelloApp` under
/// `root/hello` and returns its path.
fn hello_package(root: &FixtureGuard) -> PathBuf {
    let package = root.path("hello");
    FixtureTree::swiftpm_package("HelloApp")
        .place(&package)
        .expect("fixture tree places");
    package
}

/// The session env: the scratch cache dir and the registered fake secret
/// (the journal fixture's diagnostic message embeds the same literal, so
/// the redaction proof is end-to-end through a real reader).
fn session_env(root: &FixtureGuard) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_CACHE_DIR".to_owned(),
            root.path("cache").display().to_string(),
        ),
        (
            "HBR_ASC_AUTH_KEY".to_owned(),
            "hm108-secret-value".to_owned(),
        ),
    ])
}

/// A session over `package` with the given allow set and driver.
fn session_for(
    package: &Path,
    env: &BTreeMap<String, String>,
    allow: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
) -> McpSession {
    let mut allowed = std::collections::BTreeSet::new();
    for name in allow {
        allowed.insert((*name).to_owned());
    }
    let config = McpSessionConfig {
        root: package.to_path_buf(),
        env: env.clone(),
        driver,
        build_cancel: None,
        cache_dir: Some(
            env.get("HBR_CACHE_DIR")
                .map(PathBuf::from)
                .expect("cache env"),
        ),
        mcp_config: Some(McpConfig { allow: allowed }),
    };
    McpSession::open(&config).expect("session opens")
}

/// Sends `initialize` + `notifications/initialized` (the handshake every
/// session test needs).
fn handshake(session: &mut McpSession) {
    let init = parse_line(
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"hm108","version":"0"}}}"#,
    );
    let outcome = session.handle(&init);
    assert_eq!(outcome.replies.len(), 1, "initialize answers once");
    let initialized = parse_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let _ = session.handle(&initialized);
}

/// Parses one JSON line into a [`Message`].
fn parse_line(line: &str) -> Message {
    serde_json::from_str(line.trim()).expect("transcript line parses")
}

/// Calls one tool and returns `(response, parsed tool output)`.
fn call_tool(session: &mut McpSession, id: i64, name: &str, args: &Value) -> (Message, Value) {
    let message = Message::Request {
        jsonrpc: String::from("2.0"),
        id: RequestId::Number(id),
        method: String::from("tools/call"),
        params: serde_json::json!({ "name": name, "arguments": args }),
    };
    let outcome = session.handle(&message);
    assert_eq!(outcome.replies.len(), 1, "the tool call answers once");
    assert!(outcome.spawned.is_none(), "a non-build call answers inline");
    let response = outcome.replies.into_iter().next().expect("the reply");
    let Message::Response {
        result: Some(result),
        ..
    } = &response
    else {
        panic!("the tool call answers with a result: {response:?}");
    };
    let text = result["content"][0]["text"].as_str().expect("text content");
    let output: Value = serde_json::from_str(text).expect("the tool output parses");
    (response, output)
}

/// The schema of tool `name` from the served tool table.
fn tool_schema(name: &str, which: &str) -> Value {
    let specs = tool_specs();
    let spec = specs
        .iter()
        .find(|spec| spec.name == name)
        .unwrap_or_else(|| panic!("tool {name} is served"));
    match which {
        "input" => spec.input_schema.clone(),
        "output" => spec.output_schema.clone(),
        other => panic!("no schema kind {other}"),
    }
}

/// Unwraps a response into its result (panics with the response on a
/// mismatch).
fn result_of(response: &Message) -> &Value {
    let Message::Response {
        result: Some(result),
        ..
    } = response
    else {
        panic!("expected a result response: {response:?}");
    };
    result
}

// ---------------------------------------------------------------------------
// A1 — "Every tool's input and output validates against generated JSON
// Schemas (golden) and recorded MCP transcripts replay deterministically."
// ---------------------------------------------------------------------------

/// A1's schema half: the served tool table carries both schemas per tool
/// and is golden-stable, and the recorded outputs of the deterministic
/// tools validate against their declared output schemas.
#[test]
fn a1_tool_io_validates_against_the_generated_schemas_golden() {
    let root = FixtureGuard::new("a1-schemas");
    let package = hello_package(&root);
    let env = session_env(&root);
    let journals = root.path("cache").join("journals");
    std::fs::create_dir_all(&journals).expect("journals dir");
    std::fs::write(
        journals.join("hm108.ndjson"),
        include_str!("fixtures/hm108_journal_v1.ndjson"),
    )
    .expect("journal fixture");
    let mut session = session_for(&package, &env, &[], None);
    handshake(&mut session);

    // tools/list is the schema document: golden-stable.
    let list = Message::Request {
        jsonrpc: String::from("2.0"),
        id: RequestId::Number(2),
        method: String::from("tools/list"),
        params: Value::Null,
    };
    let outcome = session.handle(&list);
    let result = result_of(&outcome.replies.first().expect("tools/list answers"));
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm108_tools_list_v1.json");
    golden_check_pretty_json(&golden, result, hbr_fixtures::GoldenMode::from_env())
        .expect("A1: the tool table matches the golden");

    // Every output the deterministic tools produce validates against its
    // declared output schema (the live half of the pin).
    let cases: [(&str, Value); 3] = [
        ("list_targets", serde_json::json!({})),
        ("explain_code", serde_json::json!({ "code": "HBR-2402" })),
        (
            "diagnostics",
            serde_json::json!({ "build_id": "hm108", "page_size": 2 }),
        ),
    ];
    for (name, args) in cases {
        let (_, output) = call_tool(&mut session, 10, name, &args);
        let schema = tool_schema(name, "output");
        validate(&output, &schema)
            .unwrap_or_else(|error| panic!("A1: {name} output violates its schema: {error}"));
    }

    // A schema-invalid input refuses before anything runs (HBR-2409):
    // `why` requires `query`, so the schema gate answers the JSON-RPC
    // invalid-params error carrying the registry code.
    let missing = Message::Request {
        jsonrpc: String::from("2.0"),
        id: RequestId::Number(12),
        method: String::from("tools/call"),
        params: serde_json::json!({ "name": "why", "arguments": {} }),
    };
    let outcome = session.handle(&missing);
    let response = outcome.replies.first().expect("the gate answers");
    let Message::Response {
        error: Some(error), ..
    } = response
    else {
        panic!("the schema gate answers an error: {response:?}");
    };
    assert_eq!(error.code, -32602, "invalid params");
    let data = error.data.as_ref().expect("typed data");
    assert_eq!(data["code"], "HBR-2409", "the schema gate is typed: {data}");
}

/// A1's replay half: the recorded transcript replays through the session
/// deterministically — a second pass is byte-identical, the replay
/// matches the checked-in golden, and no reply carries the checkout
/// root or the registered secret (the A3 walk runs on every reply).
#[test]
fn a1_recorded_transcripts_replay_deterministically() {
    let root = FixtureGuard::new("a1-replay");
    let package = hello_package(&root);
    let env = session_env(&root);

    // The journals directory carries the pinned fixture journal (fixed
    // build id and stamps), so the diagnostics resource is static.
    let journals = root.path("cache").join("journals");
    std::fs::create_dir_all(&journals).expect("journals dir");
    std::fs::write(
        journals.join("hm108.ndjson"),
        include_str!("fixtures/hm108_journal_v1.ndjson"),
    )
    .expect("journal fixture");

    let transcript = include_str!("fixtures/hm108_transcript_v1.jsonl");
    let run = || {
        let mut session = session_for(&package, &env, &[], None);
        handshake(&mut session);
        let mut rendered: Vec<String> = Vec::new();
        for line in transcript.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let message = parse_line(line);
            let outcome = session.handle(&message);
            for reply in &outcome.replies {
                rendered.push(serde_json::to_string(reply).expect("serializes"));
            }
        }
        rendered
    };
    let first = run();
    let second = run();
    assert_eq!(first, second, "A1: the replay is deterministic");

    // The checked-in golden pins the whole exchange.
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm108_replay_v1.jsonl");
    let rendered = first.join("\n");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(&golden, &rendered).expect("golden dir writable");
    } else {
        let stored = std::fs::read_to_string(&golden)
            .expect("the replay golden exists; refresh with HBR_UPDATE_GOLDENS=1");
        assert_eq!(rendered, stored, "A1: the replay matches the golden");
    }

    // The redaction walk ran on every reply (the A3 contract over the
    // recorded transcript).
    let root_text = package.display().to_string();
    for line in &first {
        assert!(
            !line.contains(&root_text),
            "A3: no absolute checkout path in the replay: {line}"
        );
        assert!(
            !line.contains("hm108-secret-value"),
            "A3: no registered secret in the replay: {line}"
        );
    }
}

// ---------------------------------------------------------------------------
// A2 — "Write-capable tools are unavailable unless enabled in config;
// attempts return a typed denial."
// ---------------------------------------------------------------------------

/// A2: the default session is read-only — `clean`, `run` and `build`
/// answer the typed denial (`HBR-2402`, `isError: true`) without
/// executing, and enabling through the real config document
/// (`.hobereau/mcp.toml`) unlocks exactly the named tool.
#[test]
fn a2_write_tools_are_unavailable_unless_enabled_in_config() {
    let root = FixtureGuard::new("a2-deny");
    let package = hello_package(&root);
    let env = session_env(&root);
    let mut session = session_for(&package, &env, &[], None);
    handshake(&mut session);

    for name in ["clean", "run", "build"] {
        let args = match name {
            "run" => serde_json::json!({ "udid": "UDID", "bundle_id": "dev.example.app" }),
            _ => serde_json::json!({}),
        };
        let (response, output) = call_tool(&mut session, 20, name, &args);
        let result = result_of(&response);
        assert_eq!(
            result["isError"],
            Value::Bool(true),
            "{name} is denied by default"
        );
        assert_eq!(
            output["code"], "HBR-2402",
            "{name} denial is typed: {output}"
        );
        assert!(
            output["remediation"]
                .as_str()
                .expect("remediation")
                .contains("[mcp] allow"),
            "{name} denial names the config key"
        );
    }

    // Enabling through the config DOCUMENT (not a session override): the
    // file `.hobereau/mcp.toml` names clean; the run/build stay denied.
    let mcp_dir = package.join(".hobereau");
    std::fs::create_dir_all(&mcp_dir).expect("mcp dir");
    std::fs::write(mcp_dir.join("mcp.toml"), "[mcp]\nallow = [\"clean\"]\n")
        .expect("config written");
    let config = McpSessionConfig {
        root: package.clone(),
        env: env.clone(),
        driver: None,
        build_cancel: None,
        cache_dir: Some(root.path("cache")),
        mcp_config: None,
    };
    let mut session = McpSession::open(&config).expect("session opens over the config document");
    handshake(&mut session);
    assert!(
        session.allow().contains("clean"),
        "the config document enabled clean"
    );
    let (response, output) = call_tool(&mut session, 21, "clean", &serde_json::json!({}));
    let result = result_of(&response);
    assert_eq!(
        result["isError"],
        Value::Bool(false),
        "clean runs when allowed"
    );
    assert_eq!(output["tool"], "clean");
    assert_eq!(
        output["ok"],
        Value::Bool(true),
        "the real clean verb ran: {output}"
    );
    // build stays denied (not in the allow list).
    let (response, _) = call_tool(&mut session, 22, "build", &serde_json::json!({}));
    assert_eq!(
        result_of(&response)["isError"],
        Value::Bool(true),
        "build still denied"
    );
}

// ---------------------------------------------------------------------------
// A3 — "Tool outputs are bounded (paged) and contain no registered
// secrets or absolute checkout paths (property test)."
// ---------------------------------------------------------------------------

/// A3's paging half: the paged tools walk their arrays by page — the
/// diagnostics tool serves the pinned journal fixture page by page
/// (`next_page` walks to the end) and `list_targets` pages the target
/// table.
#[test]
fn a3_tool_outputs_are_bounded_and_paged() {
    let root = FixtureGuard::new("a3-paging");
    let package = hello_package(&root);
    let env = session_env(&root);
    let journals = root.path("cache").join("journals");
    std::fs::create_dir_all(&journals).expect("journals dir");
    std::fs::write(
        journals.join("hm108.ndjson"),
        include_str!("fixtures/hm108_journal_v1.ndjson"),
    )
    .expect("journal fixture");
    let mut session = session_for(&package, &env, &[], None);
    handshake(&mut session);

    // Three fixture diagnostics, page size 2: page 0 carries two and
    // names the next page; page 1 carries the last and closes the walk.
    let (_, page0) = call_tool(
        &mut session,
        30,
        "diagnostics",
        &serde_json::json!({ "build_id": "hm108", "page_size": 2 }),
    );
    assert_eq!(page0["diagnostics"].as_array().expect("array").len(), 2);
    assert_eq!(page0["paging"]["total"], 3);
    assert_eq!(page0["paging"]["next_page"], 1);
    let (_, page1) = call_tool(
        &mut session,
        31,
        "diagnostics",
        &serde_json::json!({ "build_id": "hm108", "page": 1, "page_size": 2 }),
    );
    assert_eq!(page1["diagnostics"].as_array().expect("array").len(), 1);
    assert_eq!(page1["paging"]["next_page"], Value::Null, "the walk ends");

    // The oversized page clamps to the hard bound (100).
    let (_, clamped) = call_tool(
        &mut session,
        32,
        "diagnostics",
        &serde_json::json!({ "build_id": "hm108", "page_size": 5000 }),
    );
    assert_eq!(
        clamped["paging"]["page_size"], 100,
        "the clamp bounds the output"
    );

    // The target table pages too.
    let (_, targets) = call_tool(
        &mut session,
        33,
        "list_targets",
        &serde_json::json!({ "page_size": 1 }),
    );
    assert_eq!(
        targets["output"]["targets"]
            .as_array()
            .expect("array")
            .len(),
        1
    );
    assert_eq!(targets["paging"]["total"], 1);
}

/// A3's redaction half, end-to-end: a `why` query carrying the absolute
/// checkout path surfaces inside the CLI's error object, and the served
/// output renders `@repo/` instead; the journal fixture's embedded fake
/// secret never reaches any output (every string form the redactor
/// registers is scrubbed).
#[test]
fn a3_outputs_contain_no_secrets_or_absolute_checkout_paths() {
    let root = FixtureGuard::new("a3-redaction");
    let package = hello_package(&root);
    let env = session_env(&root);
    let journals = root.path("cache").join("journals");
    std::fs::create_dir_all(&journals).expect("journals dir");
    std::fs::write(
        journals.join("hm108.ndjson"),
        include_str!("fixtures/hm108_journal_v1.ndjson"),
    )
    .expect("journal fixture");
    let mut session = session_for(&package, &env, &[], None);
    handshake(&mut session);

    // The absolute checkout path rides the query (the CLI error renders
    // it); the served output re-anchors it.
    let absolute = package.join("Sources").display().to_string();
    let (_, output) = call_tool(
        &mut session,
        40,
        "why",
        &serde_json::json!({ "query": absolute }),
    );
    let rendered = output.to_string();
    assert!(
        !rendered.contains(&package.display().to_string()),
        "A3: the checkout path is re-anchored: {rendered}"
    );
    assert!(
        rendered.contains("@repo"),
        "A3: the @repo anchor renders: {rendered}"
    );

    // The registered secret never appears — not in plain, and not in the
    // encoded forms the redactor registers alongside (the journal
    // fixture embeds the plain literal).
    let (_, diagnostics) = call_tool(
        &mut session,
        41,
        "diagnostics",
        &serde_json::json!({ "build_id": "hm108", "page_size": 100 }),
    );
    let rendered = diagnostics.to_string();
    assert!(
        !rendered.contains("hm108-secret-value"),
        "A3: the registered secret is scrubbed: {rendered}"
    );
    // base64 and hex forms of the secret (register_with_forms).
    let secret = b"hm108-secret-value";
    let base64 = hbr_mcp_test_base64(secret);
    assert!(
        !rendered.contains(base64.as_str()),
        "A3: the base64 form is scrubbed"
    );
    let hex = hbr_mcp_test_base64_hex(secret);
    assert!(
        !rendered.contains(hex.as_str()),
        "A3: the hex form is scrubbed"
    );

    // The resource half: the journal resource carries the same fixture
    // (its entries keep the embedded literal) and scrubs it too.
    let read = Message::Request {
        jsonrpc: String::from("2.0"),
        id: RequestId::Number(42),
        method: String::from("resources/read"),
        params: serde_json::json!({ "uri": "hobereau://journal/hm108" }),
    };
    let outcome = session.handle(&read);
    let rendered = result_of(&outcome.replies.first().expect("answers")).to_string();
    assert!(
        !rendered.contains("hm108-secret-value"),
        "A3: the resource scrubs: {rendered}"
    );
}

// ---------------------------------------------------------------------------
// A4 — "Cancelling an MCP build call cancels the scheduler run."
// ---------------------------------------------------------------------------

/// The slow compile driver: the swiftc-prefixed invocations block until
/// the shared token cancels (then fail, so the scheduler classifies the
/// run cancelled); everything else delegates to the scripted fake the
/// hbr-cli build tests use (the probes keep answering).
struct SlowCompileDriver {
    token: hbr_graph::CancelToken,
    invocations: Arc<AtomicUsize>,
    script: Arc<hbr_fixtures::FakeDriver>,
}

impl ToolDriver for SlowCompileDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        if req
            .argv
            .first()
            .is_some_and(|argv0| argv0.contains("swift"))
        {
            self.invocations.fetch_add(1, Ordering::SeqCst);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !self.token.is_cancelled() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            // A failed tool during cancellation is classified Cancelled
            // by the scheduler (HM-13), never Failed.
            return Ok(ToolResponse::plain(1, Vec::new(), Vec::new()));
        }
        self.script.run(req)
    }
}

/// A4: the build tool call spawns the real pipeline with the MCP-owned
/// token; cancelling the call (the same handler the
/// `notifications/cancelled` notification drives) cancels the scheduler
/// run — the report counts cancelled actions and the response says so.
#[test]
fn a4_cancelling_an_mcp_build_call_cancels_the_scheduler_run() {
    let root = FixtureGuard::new("a4-cancel");
    let package = hello_package(&root);

    // The fake toolchain layout the pipeline's probes read (the same
    // recipe the hbr-cli build tests use).
    let developer_dir = crate_fake_developer_dir(&root);
    let object = hbr_fixtures::macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = hbr_fixtures::macho_object(b"HelloApp linked binary").expect("fixture fits");
    let ld = developer_dir
        .join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
        .display()
        .to_string();
    let script = Arc::new(hbr_fixtures::FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        hbr_fixtures::ScriptStep::new(
            &[ld.as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]));

    let token = hbr_graph::CancelToken::new();
    let invocations = Arc::new(AtomicUsize::new(0));
    let driver: Arc<dyn ToolDriver> = Arc::new(SlowCompileDriver {
        token: token.clone(),
        invocations: Arc::clone(&invocations),
        script: Arc::clone(&script),
    });

    let mut env = session_env(&root);
    env.insert(
        "DEVELOPER_DIR".to_owned(),
        developer_dir.display().to_string(),
    );
    let mut allowed = std::collections::BTreeSet::new();
    allowed.insert("build".to_owned());
    let config = McpSessionConfig {
        root: package.clone(),
        env,
        driver: Some(driver),
        build_cancel: Some(token.clone()),
        cache_dir: Some(root.path("cache")),
        mcp_config: Some(McpConfig { allow: allowed }),
    };
    let mut session = McpSession::open(&config).expect("session opens");
    handshake(&mut session);

    // The build call spawns the worker (the session answers nothing
    // inline) and registers the token under the call id.
    let call = Message::Request {
        jsonrpc: String::from("2.0"),
        id: RequestId::Number(50),
        method: String::from("tools/call"),
        params: serde_json::json!({ "name": "build", "arguments": {} }),
    };
    let outcome = session.handle(&call);
    assert!(outcome.replies.is_empty(), "the build call spawns");
    let spawned = outcome.spawned.expect("the spawned build");

    // Wait until the first compile invocation is in flight, then cancel
    // the MCP call — the same path the `notifications/cancelled`
    // notification takes.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while invocations.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(invocations.load(Ordering::SeqCst) >= 1, "the compile ran");
    let request_id = serde_json::json!(50);
    assert!(
        session.cancel_request(&request_id),
        "the call was in flight"
    );

    // The response arrives (the cancellation shortened the run, it did
    // not hang it) and reports the cancelled scheduler run.
    let response = spawned
        .rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the build settles after the cancellation");
    let result = result_of(&response);
    let output: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().expect("text content"))
            .expect("the build output parses");
    assert_eq!(output["tool"], "build");
    assert_eq!(
        output["cancelled"],
        Value::Bool(true),
        "the call was cancelled: {output}"
    );
    assert_eq!(
        output["ok"],
        Value::Bool(false),
        "a cancelled build did not succeed"
    );
    assert!(
        output["report"]["cancelled"].as_u64().unwrap_or(0) >= 1
            || output["report"]["skipped"].as_u64().unwrap_or(0) >= 1,
        "A4: the scheduler run recorded the cancellation: {output}"
    );

    // The notification path drives the same handler: a cancelled
    // notification for the settled call is a no-op (typed, no panic).
    let note = Message::Notification {
        jsonrpc: String::from("2.0"),
        method: String::from("notifications/cancelled"),
        params: serde_json::json!({ "requestId": 50 }),
    };
    let outcome = session.handle(&note);
    assert!(outcome.replies.is_empty(), "notifications answer nothing");
}

/// The fake developer dir on real disk (the recipe hbr-cli's tests use,
/// local to this suite so the guard owns the cleanup).
/// The hex rendering of `bytes` (the encoded form the redactor
/// registers alongside the plain and base64 shapes).
fn hbr_mcp_test_base64_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// The base64 rendering of `bytes` (the standard RFC 4648 alphabet),
/// kept in one place for the scrub-form assertions.
fn hbr_mcp_test_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) as usize & 0x3f] as char);
        out.push(TABLE[(triple >> 12) as usize & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) as usize & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple as usize & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

fn crate_fake_developer_dir(root: &FixtureGuard) -> PathBuf {
    let dir = root.path("developer");
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("usr/bin");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("tool written");
    }
    let sdk = dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib");
    std::fs::create_dir_all(&sdk).expect("sdk dir");
    std::fs::write(sdk.join("libSystem.tbd"), b"fake tbd").expect("sdk file");
    std::fs::write(
        dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("sdk settings written");
    dir
}
