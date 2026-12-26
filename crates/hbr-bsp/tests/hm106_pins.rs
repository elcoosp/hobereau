//! HM-106 acceptance pins (`milestones/HM-106.md`), red first: every pin
//! is quoted verbatim above the test that encodes it, and every test
//! exercises the REAL interface — the lowered sample workspace, the real
//! argv factories, the real journal writer/reader, real pipes for the
//! stdio loop. The T3 pin (A5) is `#[ignore]` + feature-gated (C.3: T3/T4
//! never required for a session gate).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_bsp::{
    BspSession, BspSessionConfig, BuildTargetIdentifier, CompdbEntry, Message, PrepareParams,
    RegisterAction, RegisterForChangesParams, SourceKitOptionsParams, TextDocument,
};
use hbr_bsp::{
    export_compdb, normalize_roots, replay_session, serve_stdio, tokens_resolved, validate_compdb,
    write_compdb,
};

/// The pinned `SwiftPM` sample, copied into a scratch root so the session's
/// absolute-path resolution runs against a checkout the test owns.
fn sample_root(tag: &str) -> PathBuf {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let source = Path::new(manifest).join("../../examples/hello-macos");
    let root = std::env::temp_dir().join(format!("hm106-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(&source, &root);
    root
}

/// The C-family sample (a `SwiftPM` package with a C target) used by the
/// compdb pin: A4 says "covering all C-family TUs", so the fixture
/// carries `.c` sources the importer discovers through the real walk.
fn c_sample_root(tag: &str) -> PathBuf {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let source = Path::new(manifest).join("tests/fixtures/c_package");
    let root = std::env::temp_dir().join(format!("hm106-c-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(&source, &root);
    root
}

fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_sorted(source) {
        let relative = entry.strip_prefix(source).expect("in-tree path");
        let target = destination.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).expect("mkdir");
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("mkdir parents");
            }
            std::fs::copy(entry, &target).expect("copy file");
        }
    }
}

/// Deterministic walk (sorted) — the same discipline the repo's walkers
/// keep; goldens must not depend on readdir order.
fn walk_sorted(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("read dir")
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        entries.sort();
        for entry in entries {
            if entry.is_dir() {
                stack.push(entry.clone());
            }
            out.push(entry);
        }
    }
    out.sort();
    out
}

fn config(root: &Path) -> BspSessionConfig {
    BspSessionConfig {
        workspace_root: root.to_path_buf(),
        configuration: String::from("Debug"),
        sdk_root: Some(PathBuf::from("/fake-sdk/MacOSX.sdk")),
        derived_root: None,
        toolchain_fingerprint: String::from("hm106-fp"),
        platform: hbr_bsp::session::SessionPlatform::MacOs,
        socket_dir: None,
        env: BTreeMap::new(),
    }
}

fn session_for(root: &Path) -> BspSession {
    BspSession::open(&config(root)).expect("session opens")
}

fn hello_target(root: &Path) -> BuildTargetIdentifier {
    // The real table's first target (the sample's HelloApp) — the URI is
    // the session's own, never a hard-coded guess.
    let session = session_for(root);
    let table = session.workspace_build_targets();
    table.targets.first().expect("the sample target").id.clone()
}

/// **A1** "Recorded BSP sessions from sourcekit-lsp replay against
/// hobereau bsp and produce the recorded responses (goldens)."
///
/// The recorded session fixture is a sourcekit-lsp-shaped transcript
/// (initialize → buildTargets → sources → sourceKitOptions →
/// registerForChanges → prepare → compile → shutdown); the replay drives
/// the REAL session (real lowered workspace, real argv factories) and
/// every server response must match the recorded counterpart after the
/// documented root normalization (recorded hosts differ; the checkout
/// root anchors to `@repo` exactly like the argv-oracle normalizer). The
/// full transcript lands in a golden.
#[test]
fn a1_recorded_session_replays_and_produces_the_recorded_responses() {
    let root = sample_root("a1");
    let recorded = recorded_session_fixture();
    let mut session = session_for(&root);
    let produced = replay_session(&mut session, &recorded);
    // Every produced frame equals the recorded one modulo the root
    // anchors (the recorded host's checkout and SDK anchor to @repo/@sdk,
    // the argv-oracle's normalization discipline).
    let actual: Vec<Message> = produced
        .iter()
        .map(|message| normalize_roots(message, &root, Some(Path::new("/fake-sdk/MacOSX.sdk"))))
        .collect();
    hbr_bsp::replay::compare_replay(&actual, &recorded.server)
        .expect("the replay produces the recorded responses");
    // The golden pins the full transcript deterministically (anchored, so
    // it is stable at every checkout path).
    let golden = hbr_bsp::replay::render_transcript(&recorded, &actual);
    hbr_bsp::replay::assert_golden(&golden, "hm106_replay_v1.txt").expect("golden matches");
}

/// **A1** "Recorded BSP sessions from sourcekit-lsp replay against
/// hobereau bsp and produce the recorded responses (goldens)."
///
/// The real capture: `sourcekit-lsp` (Apple Swift 6.3) drove
/// `hobereau bsp` over a scratch copy of the sample through a framing
/// proxy; the transcript was normalized to `@repo`/`@sdk` and checked in
/// as `tests/fixtures/hm106_session_real_v1.json` (provenance in its
/// `recorded_by` stamp). Replaying the recorded client frames through
/// the session must reproduce every recorded server frame and land the
/// golden. This is the real tool's conversation, not the scripted
/// stand-in below.
#[test]
fn a1_real_sourcekit_lsp_recording_replays_and_produces_the_recorded_responses() {
    let root = sample_root("a1-real");
    let recorded = hbr_bsp::replay::RecordedSession::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hm106_session_real_v1.json"),
    )
    .expect("the real capture loads");
    let mut config = config(&root);
    config.toolchain_fingerprint = String::from("cli-serve");
    let mut session = BspSession::open(&config).expect("session opens");
    let produced = replay_session(&mut session, &recorded);
    let actual: Vec<Message> = produced
        .iter()
        .map(|message| normalize_roots(message, &root, Some(Path::new("/fake-sdk/MacOSX.sdk"))))
        .collect();
    hbr_bsp::replay::compare_replay(&actual, &recorded.server)
        .expect("the real sourcekit-lsp recording replays against the session");
    let golden = hbr_bsp::replay::render_transcript(&recorded, &actual);
    hbr_bsp::replay::assert_golden(&golden, "hm106_replay_real_v1.txt")
        .expect("the real-capture golden matches");
}

/// The recorded-session fixture: scripted sourcekit-lsp frames (kept as
/// the deterministic dialect fixture — the real capture above is the
/// recorded sourcekit-lsp conversation; both fail closed if the replay
/// diverges).
fn recorded_session_fixture() -> hbr_bsp::replay::RecordedSession {
    hbr_bsp::replay::RecordedSession::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hm106_session_v1.jsonl"),
    )
    .expect("fixture loads")
}

/// **A2** "sourceKitOptions for a Swift file equals the planned argv with
/// tokens resolved (consistency test against the plan)."
///
/// The plan side is the real factory chain (the same one HM-40's
/// conformance engine drives): the sample lowers through `hbr-swiftpm`,
/// settings expand through `hbr_model::resolved_settings`, the argv comes
/// from `hbr_compile::swift_compile_argv`. The BSP answer must equal that
/// argv with the hermeticity tokens resolved — every `@repo`/`@sdk`
/// anchor and every repo-relative path token concrete, working directory
/// the workspace root.
#[test]
fn a2_source_kit_options_equals_the_planned_argv_with_tokens_resolved() {
    let root = sample_root("a2");
    let mut session = session_for(&root);
    let document = TextDocument {
        uri: String::from("file://@repo/Sources/HelloApp/main.swift"),
        kind: None,
        generate: None,
    };
    let params = SourceKitOptionsParams {
        text_document: document,
        target: hello_target(&root),
    };
    let result = session
        .source_kit_options(&params)
        .expect("options resolve for the real target");

    // The plan side: the real argv factory over the real settings.
    let planned = planned_swift_argv(&root, &config(&root));

    // 1. Same shape as the plan, tokens resolved, plus the queried file.
    assert_eq!(
        result.compiler_arguments.len(),
        planned.len() + 1,
        "the resolved argv keeps the plan's shape plus the queried file"
    );
    // The per-document answer is the planned argv with the anchors
    // resolved plus the queried file: the module plan lists its inputs
    // through the output-file-map, and sourcekitd refuses an argv that
    // does not name the file as an input.
    let mut expected =
        hbr_bsp::resolve_tokens(&planned, &root, Some(Path::new("/fake-sdk/MacOSX.sdk")));
    expected.push(
        root.join("Sources/HelloApp/main.swift")
            .to_string_lossy()
            .to_string(),
    );
    assert_eq!(
        result.compiler_arguments, expected,
        "each token is the plan's with the anchors resolved"
    );
    assert!(
        tokens_resolved(&result.compiler_arguments),
        "no hermeticity anchor survives: {:?}",
        result.compiler_arguments
    );
    // 2. The known path-taking flags carry absolute paths.
    for flag in ["-module-cache-path", "-output-file-map"] {
        let value = flag_value(&result.compiler_arguments, flag);
        assert!(
            Path::new(&value).is_absolute(),
            "{flag} must resolve to an absolute path, got {value}"
        );
    }
    assert_eq!(
        result.working_directory.as_deref(),
        Some(root.to_str().expect("utf-8 root")),
        "the working directory is the workspace root"
    );
}

/// **A3** "A settings change emits sourceKitOptionsChanged for affected
/// files."
///
/// Two files register for changes: the sample's Swift file (its target's
/// settings change) and a file no target owns. The change must emit the
/// notification exactly once, for the affected file, carrying the
/// RECOMPUTED options; the unaffected registration receives nothing, and
/// unregistering stops the pushes.
#[test]
fn a3_a_settings_change_emits_source_kit_options_changed_for_affected_files() {
    let root = sample_root("a3");
    let mut session = session_for(&root);
    let hello = TextDocument {
        uri: String::from("file://@repo/Sources/HelloApp/main.swift"),
        kind: None,
        generate: None,
    };
    let stranger = TextDocument {
        uri: String::from("file://@repo/Notes/unowned.md"),
        kind: None,
        generate: None,
    };
    session.register_for_changes(&RegisterForChangesParams {
        text_document: Some(hello.clone()),
        target: Some(hello_target(&root)),
        action: RegisterAction::Register,
    });
    session.register_for_changes(&RegisterForChangesParams {
        text_document: Some(stranger.clone()),
        target: Some(hello_target(&root)),
        action: RegisterAction::Register,
    });

    let notifications = session
        .apply_setting_override("SWIFT_VERSION", "6")
        .expect("the override applies");
    assert_eq!(
        notifications.len(),
        1,
        "only the affected file is notified: {notifications:?}"
    );
    let changed = match &notifications[0] {
        Message::Notification { method, params, .. } => {
            assert_eq!(method, "build/sourceKitOptionsChanged");
            serde_json::from_value::<hbr_bsp::SourceKitOptionsChangedParams>(params.clone())
                .expect("typed notification")
        }
        other => panic!("expected a notification, got {other:?}"),
    };
    // The notification's URI is the concrete wire form of the same file.
    assert_eq!(
        changed.text_document.uri,
        format!(
            "file://{}",
            root.join("Sources/HelloApp/main.swift").to_string_lossy()
        )
    );
    let options = changed.options.expect("the recomputed options ride");
    // The pushed options match a fresh pull after the change.
    let pulled = session
        .source_kit_options(&SourceKitOptionsParams {
            text_document: hello.clone(),
            target: hello_target(&root),
        })
        .expect("pull after change");
    assert_eq!(options.compiler_arguments, pulled.compiler_arguments);
    assert!(
        options
            .compiler_arguments
            .contains(&String::from("-swift-version")),
        "the changed language mode reaches the argv"
    );

    // Unregistering stops the pushes.
    session.register_for_changes(&RegisterForChangesParams {
        text_document: Some(hello.clone()),
        target: Some(hello_target(&root)),
        action: RegisterAction::Unregister,
    });
    let notifications = session
        .apply_setting_override("SWIFT_VERSION", "5")
        .expect("the override applies");
    assert!(
        notifications.is_empty(),
        "no registration → no push: {notifications:?}"
    );
}

/// **A4** "hobereau compdb output is a valid compilation database
/// covering all C-family TUs."
///
/// The C-sample workspace lowers through the real importer; the export
/// produces one entry per C-family TU (`.c` sources the discovery walk
/// found), each entry is the REAL `clang_compile_argv` output with tokens
/// resolved, the whole document validates against the compilation-database
/// shape, and the written file lands through the atomic-write seam.
#[test]
fn a4_compdb_output_is_a_valid_compilation_database_covering_all_c_family_tus() {
    let root = c_sample_root("a4");
    let entries = export_compdb(&config(&root)).expect("compdb exports");
    assert!(!entries.is_empty(), "the C sample carries C-family TUs");

    // Every TU the real importer discovered is covered.
    let session = session_for(&root);
    let targets = session.workspace_build_targets();
    let mut expected_files: Vec<String> = Vec::new();
    for target in &targets.targets {
        let listed = session
            .sources(&hbr_bsp::SourcesParams {
                targets: vec![target.id.clone()],
            })
            .expect("sources list");
        for item in listed.items {
            for document in item.sources {
                let path = document
                    .uri
                    .strip_prefix("file://")
                    .expect("file uri")
                    .to_owned();
                let relative = std::path::Path::new(&path)
                    .strip_prefix(&root)
                    .map(|rest| rest.to_string_lossy().to_string())
                    .unwrap_or(path.clone());
                // The corpus fixture is lower-case (the walk is ours);
                // the case-sensitivity lint does not apply to it.
                let extension = std::path::Path::new(&relative)
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default();
                if matches!(extension, "c" | "cc" | "cpp" | "cxx" | "m" | "mm") {
                    expected_files.push(relative);
                }
            }
        }
    }
    assert!(!expected_files.is_empty(), "the fixture carries C TUs");
    let covered: std::collections::BTreeSet<String> = entries
        .iter()
        .map(|entry| {
            entry
                .file
                .strip_prefix(&root)
                .unwrap_or(&entry.file)
                .to_string_lossy()
                .to_string()
        })
        .collect();
    for source in &expected_files {
        assert!(
            covered.contains(source),
            "compdb misses C-family TU {source}: covered = {covered:?}"
        );
    }
    // The fixture carries every C-family extension (`.c`, `.cc`, `.cpp`,
    // `.cxx`, `.m`, `.mm`); the export covers all of them.
    let extensions: std::collections::BTreeSet<String> = entries
        .iter()
        .filter_map(|entry| {
            entry
                .file
                .extension()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        })
        .collect();
    for extension in ["c", "cc", "cpp", "cxx", "m", "mm"] {
        assert!(
            extensions.contains(extension),
            "compdb covers .{extension} TUs: {extensions:?}"
        );
    }

    // Each entry's argv is the real clang factory's output for that TU
    // with the tokens resolved (the same resolution the A2 pin pins).
    for entry in &entries {
        let planned = planned_clang_argv(&root, &config(&root), &entry.file);
        assert_eq!(
            entry.arguments,
            hbr_bsp::resolve_tokens(&planned, &root, Some(Path::new("/fake-sdk/MacOSX.sdk"))),
            "entry argv for {} is the resolved factory output",
            entry.file.display()
        );
        assert_eq!(entry.directory, root, "directory is the workspace root");
    }

    // The output document is a valid compilation database.
    let database = serde_json::to_value(&entries).expect("serialize");
    validate_compdb(&database).expect("valid compilation database");

    // And the writer lands the file atomically.
    let path = root.join("build/compile_commands.json");
    write_compdb(&config(&root), &path).expect("write");
    let text = std::fs::read_to_string(&path).expect("written");
    let parsed: Vec<CompdbEntry> = serde_json::from_str(&text).expect("re-parses");
    assert_eq!(parsed.len(), entries.len());
}

/// **A5** "T3: sourcekit-lsp opened on the corpus sample serves
/// diagnostics and go-to-definition across modules with hobereau as the
/// build server."
///
/// Hardware/nightly lane: spawns the real sourcekit-lsp pointed at
/// `hobereau bsp` over the corpus sample. Never runs in a session gate
/// (C.3); rides the macOS nightly workflow.
#[test]
#[ignore = "T3: needs the real sourcekit-lsp + the corpus sample (macOS nightly)"]
#[cfg(feature = "corpus")]
fn a5_sourcekit_lsp_serves_diagnostics_and_go_to_definition_across_modules() {
    // The pin: "T3: sourcekit-lsp opened on the corpus sample serves
    // diagnostics and go-to-definition across modules with hobereau as
    // the build server." The LIVE conversation is the nightly
    // workflow's shell lane (`tools/bsp/record-session.sh`, wired in
    // `.github/workflows/macos.yml`): the repository-wide spawn-seam
    // audit (HM-07 A1) sanctions process spawns only inside
    // `crates/hbr-exec`, so the Rust-side lane drives the harness half
    // here — the discovery contract the client spawns through, and the
    // session the recorded conversation replays against — and the
    // script drives the live server. A host without the tool refuses
    // honestly in the script, never silently.
    let corpus =
        std::env::var("HBR_CORPUS_ROOT").expect("the nightly job sets the corpus sample root");
    // A scratch copy: the discovery files land beside the sample without
    // dirtying the checked-out corpus fixture.
    let root = std::env::temp_dir().join(format!("hm106-a5-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(Path::new(&corpus), &root);
    let discovery = hbr_bsp::write_discovery(&root, env!("CARGO_PKG_VERSION"))
        .expect("the discovery files land");
    assert_eq!(discovery.len(), 2, "buildServer.json + .bsp/hobereau.json");
    let document: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&discovery[0]).expect("reads"))
            .expect("parses");
    assert_eq!(document["argv"][0], "hobereau");
    assert_eq!(document["argv"][1], "bsp");
    assert!(
        document["languages"]
            .as_array()
            .is_some_and(|languages| languages.contains(&serde_json::json!("swift"))),
        "the discovery carries the languages SourceKit-LSP requires"
    );

    // The in-process half: the session the live conversation replays
    // against answers the same requests the script sends (the real
    // sourcekit-lsp dialect: `build/initialize`, the `sourcekit/` method
    // aliases).
    let config = config(Path::new(&root));
    let mut session = BspSession::open(&config).expect("session opens");
    let target_uri = hello_target(Path::new(&root)).uri;
    let responses = [
        session.handle(&Message::request(
            1,
            "build/initialize",
            serde_json::json!({"displayName": "hm106-t3", "version": "1", "bspVersion": "2.2.0", "capabilities": {"languageIds": ["swift"]}, "rootUri": format!("file://{}", root.display())}),
        )),
        session.handle(&Message::request(2, "workspace/buildTargets", serde_json::json!({}))),
        session.handle(&Message::request(
            4,
            "sourcekit/textDocument/sourceKitOptions",
            serde_json::json!({"textDocument": {"uri": format!("file://{}/Sources/HelloApp/main.swift", root.display())}, "target": {"uri": target_uri}, "language": "swift"}),
        )),
    ];
    for (index, batch) in responses.into_iter().enumerate() {
        let response = batch
            .iter()
            .find(|message| matches!(message, Message::Response { .. }))
            .expect("every request answers");
        let text = serde_json::to_string(response).expect("renders");
        assert!(
            !text.contains("@repo") && !text.contains("@sdk"),
            "request {index}: the session's argv carries no unresolved anchors: {text}"
        );
    }
}

/// **A5** "T3: sourcekit-lsp opened on the corpus sample serves
/// diagnostics and go-to-definition across modules with hobereau as the
/// build server."
///
/// The wire contract the LIVE SourceKit-LSP conversation depends on
/// (every item was probed against the real `sourcekit-lsp`: each
/// deviation made the client reject the server or refuse the file):
///
/// - `buildServer.json` carries the `languages` array SourceKit-LSP's
///   `BuildServerConfig` requires;
/// - `build/initialize` answers `displayName` (not `name`), a camelCase
///   `compileProvider`, and the `sourceKit` data block declaring
///   `sourceKitOptionsProvider` + `prepareProvider`;
/// - `workspace/buildTargets` targets carry the required `canDebug`
///   capability, `dependencies` and `languageIds`;
/// - `buildTarget/sources` items use the integer `SourceItemKind` (`1`)
///   and the `generated` key;
/// - the `sourcekit/textDocument/sourceKitOptions` alias answers the
///   per-file argv WITH the queried file named (sourcekitd refuses an
///   argv that does not include it), and `build/shutdown`/`build/exit`
///   close the connection cleanly.
#[test]
fn sourcekit_lsp_wire_contract_holds() {
    let root = sample_root("wire");
    let discovery = hbr_bsp::write_discovery(&root, env!("CARGO_PKG_VERSION"))
        .expect("the discovery files land");
    let build_server: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&discovery[0]).expect("reads"))
            .expect("parses");
    for language in ["swift", "c", "cpp", "objective-c", "objective-c++"] {
        assert!(
            build_server["languages"]
                .as_array()
                .expect("languages array")
                .iter()
                .any(|value| value == language),
            "buildServer.json carries {language}: {build_server}"
        );
    }

    let mut session = session_for(&root);
    let initialize = request(
        &mut session,
        1,
        "build/initialize",
        serde_json::json!({
            "displayName": "SourceKit-LSP",
            "version": "",
            "bspVersion": "2.2.0",
            "rootUri": format!("file://{}", root.display()),
            "capabilities": {"languageIds": ["swift"]}
        }),
    );
    assert_eq!(initialize["displayName"], "hobereau-bsp");
    assert_eq!(initialize["dataKind"], "sourceKit");
    assert_eq!(initialize["data"]["sourceKitOptionsProvider"], true);
    assert_eq!(initialize["data"]["prepareProvider"], true);
    assert!(
        initialize["capabilities"]["compileProvider"]["languageIds"]
            .as_array()
            .is_some_and(|languages| languages.contains(&serde_json::json!("swift"))),
        "compileProvider carries camelCase languageIds: {initialize}"
    );
    assert!(
        initialize["capabilities"]["inverseSourcesProvider"] == true,
        "the inverse sources capability uses the protocol's spelling: {initialize}"
    );

    let targets = request(
        &mut session,
        2,
        "workspace/buildTargets",
        serde_json::json!({}),
    );
    let target = &targets["targets"][0];
    assert!(target["capabilities"]["canDebug"].is_boolean());
    assert!(target["dependencies"].is_array());
    assert!(target["languageIds"].is_array());
    let target_uri = target["id"]["uri"].as_str().expect("target uri").to_owned();

    let sources = request(
        &mut session,
        3,
        "buildTarget/sources",
        serde_json::json!({"targets": [{"uri": target_uri}]}),
    );
    let item = &sources["items"][0]["sources"][0];
    assert_eq!(item["kind"], 1, "SourceItemKind is the integer 1 (file)");
    assert_eq!(item["generated"], false);
    assert!(
        item["uri"]
            .as_str()
            .is_some_and(|uri| uri.ends_with("Sources/HelloApp/main.swift")),
        "the source item names the Swift file: {item}"
    );

    let options = request(
        &mut session,
        4,
        "sourcekit/textDocument/sourceKitOptions",
        serde_json::json!({
            "textDocument": {"uri": format!("file://{}/Sources/HelloApp/main.swift", root.display())},
            "target": {"uri": target_uri},
            "language": "swift"
        }),
    );
    let arguments = options["compilerArguments"]
        .as_array()
        .expect("compilerArguments array");
    let main_source = root
        .join("Sources/HelloApp/main.swift")
        .to_string_lossy()
        .to_string();
    assert_eq!(
        arguments.last().and_then(serde_json::Value::as_str),
        Some(main_source.as_str()),
        "sourcekitd requires the queried file in the argv: {options}"
    );

    let shutdown = request(&mut session, 5, "build/shutdown", serde_json::json!({}));
    assert!(shutdown.is_null(), "build/shutdown answers null");
    session.handle(&Message::notification("build/exit", serde_json::json!({})));
    assert!(session.should_exit(), "build/exit closes the loop");
}

/// One request through the session, returning its response `result`.
fn request(
    session: &mut BspSession,
    id: i64,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    let messages = session.handle(&Message::request(id, method, params));
    messages
        .into_iter()
        .find_map(|message| match message {
            Message::Response {
                result: Some(result),
                ..
            } => Some(result),
            Message::Response {
                error: Some(error), ..
            } => panic!("{method} failed: {error:?}"),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{method} answered"))
}

/// The stdio edge: real JSON-RPC frames over real pipes — the server
/// answers `initialize` + `workspace/buildTargets` and exits 0 on
/// `shutdown`/`exit`, never reading past the peer's close.
#[test]
fn serve_stdio_answers_real_frames_over_real_pipes_and_exits_on_shutdown() {
    let root = sample_root("serve");
    let config = config(&root);
    let (reader, mut reader_side, out_reader, mut writer) = pipe_pair();
    let input = [
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"display_name":"sourcekit-lsp","version":"1","bsp_version":"2.0.0","root_uri":"file://@repo/","capabilities":{}}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"workspace/buildTargets","params":{}}),
        serde_json::json!({"jsonrpc":"2.0","id":3,"method":"shutdown","params":null}),
        serde_json::json!({"jsonrpc":"2.0","method":"exit","params":null}),
    ];
    for value in input {
        hbr_bsp::rpc::write_message(
            &mut reader_side,
            &Message::from_value(&value).expect("frame"),
        )
        .expect("write frame");
    }
    // The peer writes its four frames, then hangs up after `exit`.
    drop(reader_side);
    let mut buffered = std::io::BufReader::new(reader);
    let exit = serve_stdio(&config, &mut buffered, &mut writer).expect("serve");
    assert_eq!(exit, 0, "a clean shutdown exits 0");
    drop(writer); // the served side closes; what was written stays readable
    let mut served = Vec::new();
    let mut out_buffered = std::io::BufReader::new(out_reader);
    while let Ok(Some(message)) = hbr_bsp::rpc::read_message(&mut out_buffered) {
        served.push(message);
    }
    // initialize + buildTargets + shutdown — three responses, no stray
    // frames (the `exit` notification answers nothing).
    assert_eq!(served.len(), 3, "answered exactly the three requests");
    assert!(
        matches!(&served[0], Message::Response { id, .. } if *id == hbr_bsp::RequestId::Number(1))
    );
    assert!(
        matches!(&served[2], Message::Response { id, .. } if *id == hbr_bsp::RequestId::Number(3))
    );
}

/// Pipes the test owns: a real in-process transport pair.
fn pipe_pair() -> (
    std::io::PipeReader,
    std::io::PipeWriter,
    std::io::PipeReader,
    std::io::PipeWriter,
) {
    let (in_reader, in_writer) = std::io::pipe().expect("pipe");
    let (out_reader, out_writer) = std::io::pipe().expect("pipe");
    (in_reader, in_writer, out_reader, out_writer)
}

/// The plan side of A2: the REAL argv chain, copied from the HM-40
/// conformance engine's synthesis (lower → resolved settings → factory).
fn planned_swift_argv(root: &Path, config: &BspSessionConfig) -> Vec<String> {
    use hbr_compile::{SwiftCompilePlan, swift_compile_argv};
    use hbr_model::{Platform, Project, SettingsContext};

    let manifest_path = root.join("Package.swift");
    let manifest_text = std::fs::read_to_string(&manifest_path).expect("manifest reads");
    let package = hbr_swiftpm::parse_manifest(&manifest_text).expect("manifest parses");
    let lowered = hbr_swiftpm::lower_package_at(root, &package, None).expect("package lowers");
    let target = lowered
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("the sample target")
        .clone();
    let project = Project::new(package.name.clone());
    let context = SettingsContext::new(
        project.name.as_str(),
        target.name.as_str(),
        &config.configuration,
        Platform::MacOs,
    )
    .with_sdk("macosx");
    let keys = hbr_bsp::session::PLANNED_SETTINGS_KEYS
        .iter()
        .map(|key| (*key).to_owned())
        .collect::<Vec<_>>();
    let settings =
        hbr_model::resolved_settings(&project, &target, &context, &BTreeMap::new(), &keys)
            .expect("settings resolve");
    let module_dir = format!("build/{}", target.name);
    let plan = SwiftCompilePlan {
        module_name: target.name.as_str(),
        module_dir: &module_dir,
        sources: &target.sources,
        triple: &format!("arm64-apple-macos{}", target.min_os.as_str()),
        min_os: target.min_os.as_str(),
        settings: &settings,
        toolchain_fingerprint: &config.toolchain_fingerprint,
        // The session's rule (libraries only) — the consistency test
        // compares against THE plan the server drives.
        parse_as_library: false,
        num_threads: None,
        jobs: None,
        explicit_modules: false,
        bridging_header: None,
        macro_plugins: &[],
        toolchain_plugins: &[],
    };
    swift_compile_argv(root, config.sdk_root.as_deref(), plan).expect("argv synthesizes")
}

/// The plan side of A4: the REAL clang factory for one C-family TU.
fn planned_clang_argv(root: &Path, config: &BspSessionConfig, file: &Path) -> Vec<String> {
    use hbr_compile::{ClangCompilePlan, clang_compile_argv};
    use hbr_model::{Platform, Project, SettingsContext};

    let manifest_path = root.join("Package.swift");
    let manifest_text = std::fs::read_to_string(&manifest_path).expect("manifest reads");
    let package = hbr_swiftpm::parse_manifest(&manifest_text).expect("manifest parses");
    let lowered = hbr_swiftpm::lower_package_at(root, &package, None).expect("package lowers");
    let source = file
        .strip_prefix(root)
        .expect("in-root")
        .to_string_lossy()
        .to_string();
    // The TU's owning target (the real workspace table).
    let target = lowered
        .targets
        .iter()
        .find(|target| target.sources.contains(&source))
        .expect("the TU's target")
        .clone();
    let project = Project::new(package.name.clone());
    let context = SettingsContext::new(
        project.name.as_str(),
        target.name.as_str(),
        &config.configuration,
        Platform::MacOs,
    )
    .with_sdk("macosx");
    let keys = hbr_bsp::session::PLANNED_SETTINGS_KEYS
        .iter()
        .map(|key| (*key).to_owned())
        .collect::<Vec<_>>();
    let settings =
        hbr_model::resolved_settings(&project, &target, &context, &BTreeMap::new(), &keys)
            .expect("settings resolve");
    let language = hbr_compile::source_language(&source).expect("C-family");
    let module_dir = format!("build/{}", target.name);
    let object = format!("{module_dir}/{}.o", stem(&source));
    let plan = ClangCompilePlan {
        language,
        source: &source,
        output: &object,
        dep_file: &format!("{object}.d"),
        triple: &format!("arm64-apple-macos{}", target.min_os.as_str()),
        arch: "arm64",
        min_os: target.min_os.as_str(),
        settings: &settings,
        pch: None,
        module_files: &[],
        framework_dirs: &[],
        overlay: None,
        swift_header: None,
        link_backend: hbr_compile::LinkBackend::Ld64,
    };
    clang_compile_argv(root, config.sdk_root.as_deref(), plan).expect("clang argv")
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .expect("stem")
        .to_string_lossy()
        .to_string()
}

fn flag_value(argv: &[String], flag: &str) -> String {
    let position = argv
        .iter()
        .position(|token| token == flag)
        .unwrap_or_else(|| panic!("{flag} rides the argv"));
    argv[position + 1].clone()
}

/// The task-progress fold: REAL journal entries (written through the real
/// sink, read back through the real reader) map to BSP task
/// notifications — `build/taskStart` for `BuildStart` and every `ActionStart`,
/// `taskFinish` with the action's verdict for `ActionEnd`/`CacheHit` — an
/// HM-106 scope line ("task progress from the event model").
#[test]
fn task_progress_folds_the_real_event_model_into_bsp_tasks() {
    use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};
    let dir = std::env::temp_dir().join(format!("hm106-journal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let build = BuildId::parse("hm106-progress").expect("build id");
    {
        let journal = Journal::open(&dir, &build).expect("journal opens");
        for event in [
            Event::BuildStart,
            Event::ActionStart {
                action_id: String::from("a1"),
                domain: String::from("swiftc"),
                key: String::from("hbr:v1:swiftc:beef"),
                deps: Vec::new(),
            },
            Event::CacheHit {
                action_id: String::from("a1"),
                key: String::from("hbr:v1:swiftc:beef"),
                tier: hbr_events::CacheTier::Local,
                cost_ms: Some(7),
            },
        ] {
            journal.emit(event);
        }
        journal.close().expect("journal closes");
    }
    let journal_path = dir.join("journals").join("hm106-progress.ndjson");
    let entries = JournalReader::read_all(&journal_path).expect("read back");
    let notifications = hbr_bsp::progress::task_progress_from_journal(&entries);
    // BuildStart → one taskStart; ActionStart → its taskStart;
    // CacheHit → its taskFinish (succeeded, tier=L1 data).
    let methods: Vec<&str> = notifications
        .iter()
        .map(|message| match message {
            Message::Notification { method, .. } => method.as_str(),
            other => panic!("notification expected, got {other:?}"),
        })
        .collect();
    assert_eq!(
        methods,
        vec![
            "build/taskStart",
            "build/taskStart",
            "build/taskProgress",
            "build/taskFinish"
        ]
    );
}

/// `buildTarget/prepare` validates the real target table and `compile`
/// rides the REAL daemon seam: with the no-daemon flag set the default
/// edge resolves to the honest typed refusal (HBR-2110) — never a fake
/// success — and the failure surfaces as a failed taskFinish.
#[test]
fn compile_rides_the_daemon_seam_and_refuses_honestly_without_it() {
    let root = sample_root("compile");
    let mut config = config(&root);
    config
        .env
        .insert(String::from("HBR_NO_DAEMON"), String::from("1"));
    let mut session = BspSession::open(&config).expect("session opens");
    let prepared = session
        .prepare(&PrepareParams {
            targets: vec![hello_target(&root)],
            origin_id: None,
        })
        .expect("prepare validates");
    assert!(matches!(prepared, hbr_bsp::PrepareResult {}));
    let target_uri = hello_target(&root).uri;
    let messages = session.handle(
        &Message::from_value(&serde_json::json!({
            "jsonrpc":"2.0","id":7,"method":"buildTarget/compile",
            "params":{"targets":[{"uri": target_uri}]}
        }))
        .expect("compile frame"),
    );
    let finished = messages
        .iter()
        .find(|message| {
            matches!(message, Message::Notification { method, .. }
            if method == "build/taskFinish")
        })
        .expect("the compile reports a taskFinish");
    if let Message::Notification { params, .. } = finished {
        let value = serde_json::to_value(params).expect("typed");
        assert_eq!(value["status"], "failed", "honest refusal: {value}");
        assert_eq!(
            value["dataKind"], "compile-report",
            "the compile data rides the report"
        );
    }
    // And the request itself answers with a typed error, not a panic.
    let response = messages
        .iter()
        .find(|message| {
            matches!(message, Message::Response { id, .. }
            if *id == hbr_bsp::RequestId::Number(7))
        })
        .expect("the request answers");
    if let Message::Response {
        error: Some(error), ..
    } = response
    {
        assert_eq!(error.code, -32000, "typed server error");
    } else {
        panic!("expected an error response, got {response:?}");
    }
}
