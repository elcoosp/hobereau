//! HM-106 deep coverage: the T1 pure-logic contracts and the T2
//! fail-closed paths (bad input, missing files, unwritable destinations,
//! hostile path escapes) around the acceptance pins.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use hbr_bsp::{
    BspError, BspSession, BspSessionConfig, BuildTargetIdentifier, Message, RegisterAction,
    RegisterForChangesParams, SourceKitOptionsParams, TextDocument,
};

fn sample_root(tag: &str) -> PathBuf {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let source = Path::new(manifest).join("../../examples/hello-macos");
    let root = std::env::temp_dir().join(format!("hm106-depth-{tag}-{}", std::process::id()));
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

fn target_uri(session: &BspSession) -> String {
    session.workspace_build_targets().targets[0].id.uri.clone()
}

fn options_params(uri: &str, target: &str) -> SourceKitOptionsParams {
    SourceKitOptionsParams {
        text_document: TextDocument {
            uri: uri.to_owned(),
            kind: None,
            generate: None,
        },
        target: BuildTargetIdentifier {
            uri: target.to_owned(),
        },
    }
}

fn request_error(
    session: &mut BspSession,
    id: i64,
    method: &str,
    params: serde_json::Value,
) -> hbr_bsp::ResponseError {
    let messages = session.handle(&Message::request(id, method, params));
    messages
        .into_iter()
        .find_map(|message| match message {
            Message::Response {
                error: Some(error), ..
            } => Some(error),
            Message::Response { result, .. } => {
                panic!("{method} unexpectedly succeeded: {result:?}")
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{method} answered"))
}

fn diagnostic_code(error: &hbr_bsp::ResponseError) -> u64 {
    error
        .data
        .as_ref()
        .and_then(|data| data.get("code"))
        .and_then(serde_json::Value::as_u64)
        .expect("the registry code rides data.code")
}

fn assert_remediation_contract(error: &hbr_bsp::ResponseError) {
    let remediation = error
        .data
        .as_ref()
        .and_then(|data| data.get("remediation"))
        .and_then(serde_json::Value::as_str)
        .expect("the remediation rides data.remediation");
    assert!(
        remediation.chars().next().is_some_and(char::is_lowercase),
        "remediation starts with a lowercase verb: {remediation}"
    );
    assert!(
        !remediation.contains(" /"),
        "remediation never carries an absolute path: {remediation}"
    );
}

/// A client that reaches the server through a symlinked checkout path (or
/// macOS `/var` vs `/private/var`) must still resolve the file: the
/// session's root is canonical but the URI names the symlink.
#[cfg(unix)]
#[test]
fn non_canonical_workspace_path_still_resolves_options() {
    let real = sample_root("symlink");
    let canonical = std::fs::canonicalize(&real).expect("canonicalize");
    let link_parent = std::env::temp_dir().join(format!("hm106-depth-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&link_parent);
    std::fs::create_dir_all(&link_parent).expect("mkdir link parent");
    let link = link_parent.join("checkout");
    std::os::unix::fs::symlink(&canonical, &link).expect("symlink");

    let mut session = BspSession::open(&config(&canonical)).expect("session opens");
    let target = target_uri(&session);
    let uri = format!("file://{}/Sources/HelloApp/main.swift", link.display());
    let result = session
        .source_kit_options(&options_params(&uri, &target))
        .expect("a symlinked checkout path resolves through the canonical root");
    assert!(
        result
            .compiler_arguments
            .iter()
            .any(|token| token.ends_with("Sources/HelloApp/main.swift")),
        "the queried file is named in the argv: {:?}",
        result.compiler_arguments
    );
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_dir_all(&link_parent);
    let _ = std::fs::remove_dir_all(&real);
}

/// An unknown method answers JSON-RPC method-not-found carrying the
/// registry code HBR-2105; an unknown notification answers nothing.
#[test]
fn unknown_method_refuses_with_the_registry_code_in_the_rpc_data() {
    let root = sample_root("unknown");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let error = request_error(
        &mut session,
        1,
        "textDocument/definition",
        serde_json::json!({}),
    );
    assert_eq!(error.code, hbr_bsp::rpc::RPC_METHOD_NOT_FOUND);
    assert_eq!(diagnostic_code(&error), 2105);
    assert_remediation_contract(&error);
    assert!(
        session
            .handle(&Message::notification(
                "unknown/notification",
                serde_json::json!({})
            ))
            .is_empty(),
        "notifications never answer"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Bad params (wrong JSON types, missing structured fields) refuse typed
/// with HBR-2105 — never a panic and never a silent default.
#[test]
fn malformed_params_refuse_typed_hbr_2105() {
    let root = sample_root("badparams");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let cases = [
        (
            "sourcekit/textDocument/sourceKitOptions",
            serde_json::json!({"textDocument": 5}),
        ),
        (
            "buildTarget/sources",
            serde_json::json!({"targets": "not-an-array"}),
        ),
        (
            "sourcekit/buildTarget/prepare",
            serde_json::json!({"targets": [{"uri": 7}]}),
        ),
        ("build/initialize", serde_json::json!({"rootUri": 1})),
        (
            "buildTarget/compile",
            serde_json::json!({"targets": "nope"}),
        ),
    ];
    for (index, (method, params)) in cases.into_iter().enumerate() {
        let id = i64::try_from(index).expect("small index") + 10;
        let error = request_error(&mut session, id, method, params);
        assert_eq!(error.code, hbr_bsp::rpc::RPC_SERVER_ERROR, "{method}");
        assert_eq!(diagnostic_code(&error), 2105, "{method}");
        assert_remediation_contract(&error);
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Unknown targets refuse HBR-2102; unknown files refuse HBR-2103 — both
/// through the real target table.
#[test]
fn unknown_targets_and_files_refuse_typed() {
    let root = sample_root("unknowns");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let target = target_uri(&session);
    let ghost_target = String::from("bsp://HelloApp/Ghost");
    let good_doc = format!("file://{}/Sources/HelloApp/main.swift", root.display());

    let error = request_error(
        &mut session,
        2,
        "buildTarget/sources",
        serde_json::json!({"targets": [{"uri": ghost_target.clone()}]}),
    );
    assert_eq!(diagnostic_code(&error), 2102);
    let error = request_error(
        &mut session,
        3,
        "buildTarget/prepare",
        serde_json::json!({"targets": [{"uri": ghost_target.clone()}]}),
    );
    assert_eq!(diagnostic_code(&error), 2102);
    let error = request_error(
        &mut session,
        4,
        "sourcekit/textDocument/sourceKitOptions",
        serde_json::json!({"textDocument": {"uri": good_doc}, "target": {"uri": ghost_target.clone()}}),
    );
    assert_eq!(diagnostic_code(&error), 2102);
    let error = request_error(
        &mut session,
        5,
        "textDocument/sourceKitOptions",
        serde_json::json!({"textDocument": {"uri": format!("file://{}/Sources/HelloApp/missing.swift", root.display())}, "target": {"uri": target}}),
    );
    assert_eq!(diagnostic_code(&error), 2103);
    let error = request_error(
        &mut session,
        6,
        "buildTarget/compile",
        serde_json::json!({"targets": [{"uri": ghost_target.clone()}]}),
    );
    assert_eq!(diagnostic_code(&error), 2102);
    let _ = std::fs::remove_dir_all(&root);
}

/// Hostile document URIs — traversal, absent scheme, paths outside the
/// root — fail closed as HBR-2103 and never enter the registration set.
#[test]
fn hostile_document_uris_fail_closed() {
    let root = sample_root("hostile");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let target = target_uri(&session);
    let hostile = [
        String::from("file://@repo/../../etc/passwd"),
        String::from("file://@repo/Sources/../Sources/HelloApp/main.swift"),
        format!("file://{}/../../etc/passwd", root.display()),
        format!(
            "file://{}/Sources/HelloApp/../HelloApp/main.swift",
            root.display()
        ),
        String::from("file:///etc/passwd"),
        String::from("file://"),
        String::from("Sources/HelloApp/main.swift"),
        String::new(),
    ];
    for (index, uri) in hostile.iter().enumerate() {
        let error = request_error(
            &mut session,
            i64::try_from(index).expect("small index") + 1,
            "textDocument/sourceKitOptions",
            serde_json::json!({"textDocument": {"uri": uri}, "target": {"uri": target}}),
        );
        assert_eq!(
            diagnostic_code(&error),
            2103,
            "hostile URI {uri} is refused as an unknown source"
        );
        // Registering the same hostile URI never produces a push later.
        session.register_for_changes(&RegisterForChangesParams {
            text_document: Some(TextDocument {
                uri: uri.clone(),
                kind: None,
                generate: None,
            }),
            target: None,
            action: RegisterAction::Register,
        });
    }
    let notifications = session
        .apply_setting_override("SWIFT_VERSION", "6")
        .expect("the override applies");
    assert!(
        notifications.is_empty(),
        "no hostile registration can trigger a push: {notifications:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A root with no manifest, a missing root and a malformed manifest all
/// refuse typed HBR-2101 — never an empty session.
#[test]
fn workspace_root_without_manifest_or_malformed_manifest_refuses_typed() {
    let empty = std::env::temp_dir().join(format!("hm106-depth-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty);
    std::fs::create_dir_all(&empty).expect("mkdir");
    let error = BspSession::open(&config(&empty)).expect_err("empty root refused");
    assert!(matches!(error, BspError::WorkspaceUnsupported { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2101);

    let missing = std::env::temp_dir().join(format!("hm106-depth-missing-{}", std::process::id()));
    let error = BspSession::open(&config(&missing)).expect_err("missing root refused");
    assert!(matches!(error, BspError::WorkspaceUnsupported { .. }));

    let malformed = std::env::temp_dir().join(format!("hm106-depth-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&malformed);
    std::fs::create_dir_all(&malformed).expect("mkdir");
    std::fs::write(
        malformed.join("Package.swift"),
        "this is not a manifest {{{",
    )
    .expect("write manifest");
    let error = BspSession::open(&config(&malformed)).expect_err("malformed manifest refused");
    assert!(matches!(error, BspError::WorkspaceUnsupported { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2101);
    assert!(
        error
            .diagnostic()
            .remediation()
            .chars()
            .next()
            .is_some_and(char::is_lowercase)
    );
    let _ = std::fs::remove_dir_all(&empty);
    let _ = std::fs::remove_dir_all(&malformed);
}

/// Discovery and compdb writes fail closed and typed: a missing root and
/// a read-only root refuse HBR-2106 and leave no partial file.
#[cfg(unix)]
#[test]
fn discovery_and_compdb_writes_fail_closed() {
    use std::os::unix::fs::PermissionsExt;

    let missing = std::env::temp_dir().join(format!("hm106-depth-nodir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&missing);
    let error = hbr_bsp::write_discovery(&missing, "1.0.0").expect_err("missing root refused");
    assert!(matches!(error, BspError::DiscoveryWriteFailed { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2106);

    let read_only = std::env::temp_dir().join(format!("hm106-depth-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&read_only);
    std::fs::create_dir_all(&read_only).expect("mkdir");
    std::fs::set_permissions(&read_only, std::fs::Permissions::from_mode(0o555))
        .expect("chmod read-only");
    let error = hbr_bsp::write_discovery(&read_only, "1.0.0").expect_err("read-only root refused");
    assert!(matches!(error, BspError::DiscoveryWriteFailed { .. }));
    assert!(
        !read_only.join("buildServer.json").exists(),
        "no partial discovery file lands"
    );
    std::fs::set_permissions(&read_only, std::fs::Permissions::from_mode(0o755))
        .expect("chmod restore");

    let root = sample_root("unwritable-compdb");
    let blocker = root.join("blocker");
    std::fs::write(&blocker, b"not a directory").expect("write blocker");
    let error = hbr_bsp::write_compdb(&config(&root), &blocker.join("compile_commands.json"))
        .expect_err("a file parent refuses the compdb write");
    assert!(matches!(error, BspError::DiscoveryWriteFailed { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2106);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&read_only);
}

/// A missing or corrupt recording refuses typed HBR-2105, never an empty
/// session.
#[test]
fn missing_or_corrupt_recording_refuses_typed() {
    use hbr_bsp::replay::RecordedSession;

    let base = std::env::temp_dir().join(format!("hm106-depth-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("mkdir");
    let missing = base.join("missing.json");
    let error = RecordedSession::load(&missing).expect_err("missing recording refused");
    assert!(matches!(error, BspError::ProtocolInvalid { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2105);

    let corrupt = base.join("corrupt.json");
    std::fs::write(&corrupt, b"not a session document").expect("write corrupt");
    let error = RecordedSession::load(&corrupt).expect_err("corrupt recording refused");
    assert!(matches!(error, BspError::ProtocolInvalid { .. }));

    let wrong_shape = base.join("shape.json");
    std::fs::write(&wrong_shape, b"[1, 2, 3]").expect("write wrong shape");
    let error = RecordedSession::load(&wrong_shape).expect_err("non-document refused");
    assert!(matches!(error, BspError::ProtocolInvalid { .. }));
    let _ = std::fs::remove_dir_all(&base);
}

/// Replay comparison fails closed: a changed frame and a count mismatch
/// both return HBR-2109 naming the divergence.
#[test]
fn replay_divergence_names_the_first_differing_frame() {
    use hbr_bsp::replay::{RecordedSession, compare_replay};

    let frame = Message::success(
        hbr_bsp::RequestId::Number(1),
        serde_json::json!({"ok": true}),
    );
    let error = compare_replay(
        std::slice::from_ref(&frame),
        &[frame.clone(), frame.clone()],
    )
    .expect_err("count mismatch diverges");
    assert!(matches!(error, BspError::ReplayMismatch { .. }));
    let detail = error.diagnostic().message().to_owned();
    assert!(detail.contains("frame count"), "names the count: {detail}");

    let changed = Message::success(
        hbr_bsp::RequestId::Number(1),
        serde_json::json!({"ok": false}),
    );
    let error = compare_replay(&[changed], &[frame]).expect_err("content mismatch diverges");
    assert!(matches!(error, BspError::ReplayMismatch { .. }));
    assert_eq!(error.diagnostic().code().raw(), 2109);

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hm106_session_real_v1.json");
    let recorded = RecordedSession::load(&fixture).expect("real fixture loads");
    assert!(
        recorded.recorded_by.contains("sourcekit-lsp"),
        "the real fixture carries its provenance stamp"
    );
    assert!(
        !recorded.recorded_by.contains("/Users/")
            && !recorded.recorded_by.contains("/var/folders/"),
        "no host-specific path leaks into the provenance stamp"
    );
}

/// The exit/shutdown edges: `shutdown` answers null without ending the
/// loop, `exit` ends it, and a response frame passed back answers
/// nothing.
#[test]
fn exit_and_shutdown_edge_cases() {
    let root = sample_root("exit");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let messages = session.handle(&Message::request(
        1,
        "build/shutdown",
        serde_json::json!({}),
    ));
    assert_eq!(messages.len(), 1);
    assert!(
        matches!(
            &messages[0],
            Message::Response {
                result: Some(serde_json::Value::Null),
                ..
            }
        ),
        "shutdown answers null: {messages:?}"
    );
    assert!(!session.should_exit(), "shutdown alone never exits");

    let response = Message::success(
        hbr_bsp::RequestId::Number(9),
        serde_json::json!({"stray": true}),
    );
    assert!(
        session.handle(&response).is_empty(),
        "a server never answers a response"
    );

    assert_eq!(
        session.handle(&Message::notification("build/exit", serde_json::json!({}))),
        Vec::<Message>::new()
    );
    assert!(session.should_exit(), "build/exit closes the loop");
    let _ = std::fs::remove_dir_all(&root);
}

/// A settings override pushes only when the recomputed argv differs: a
/// no-op reapply emits nothing, a real change emits exactly once.
#[test]
fn settings_change_pushes_only_on_real_change() {
    let root = sample_root("noop-change");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let target = target_uri(&session);
    let hello = TextDocument {
        uri: format!("file://{}/Sources/HelloApp/main.swift", root.display()),
        kind: None,
        generate: None,
    };
    session.register_for_changes(&RegisterForChangesParams {
        text_document: Some(hello),
        target: None,
        action: RegisterAction::Register,
    });
    // The initial push establishes the baseline (the sample plans Swift 5).
    let first = session
        .apply_setting_override("SWIFT_VERSION", "5")
        .expect("the override applies");
    assert_eq!(first.len(), 1, "the first recomputation pushes the file");
    let repeated = session
        .apply_setting_override("SWIFT_VERSION", "5")
        .expect("the same override applies");
    assert!(
        repeated.is_empty(),
        "an unchanged option set pushes nothing: {repeated:?}"
    );
    let changed = session
        .apply_setting_override("SWIFT_VERSION", "6")
        .expect("the changed override applies");
    assert_eq!(changed.len(), 1, "a real change pushes once");
    let pulled = session
        .source_kit_options(&options_params(
            &format!("file://{}/Sources/HelloApp/main.swift", root.display()),
            &target,
        ))
        .expect("pull");
    assert!(pulled.compiler_arguments.contains(&String::from("6")));
    let _ = std::fs::remove_dir_all(&root);
}

/// The stdio loop fails closed: a malformed frame and a failing sink
/// both exit 1; a clean hangup exits 0.
#[test]
fn serve_stdio_transport_fail_closed() {
    struct FailingWriter;
    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("sink closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("sink closed"))
        }
    }

    let root = sample_root("stdio-fail");
    let config = config(&root);

    let mut malformed = std::io::Cursor::new(b"\r\n\r\n{}".to_vec());
    let mut sink = Vec::new();
    let exit = hbr_bsp::serve_stdio(&config, &mut malformed, &mut sink).expect("loop");
    assert_eq!(exit, 1, "a malformed frame exits 1");

    let mut wire = Vec::new();
    hbr_bsp::rpc::write_message(
        &mut wire,
        &Message::request(1, "workspace/buildTargets", serde_json::json!({})),
    )
    .expect("frame");
    let mut reader = std::io::Cursor::new(wire);
    let exit = hbr_bsp::serve_stdio(&config, &mut reader, &mut FailingWriter).expect("loop");
    assert_eq!(exit, 1, "a failing writer exits 1");

    let mut empty = std::io::Cursor::new(Vec::new());
    let mut sink = Vec::new();
    let exit = hbr_bsp::serve_stdio(&config, &mut empty, &mut sink).expect("loop");
    assert_eq!(exit, 0, "a clean hangup exits 0");
    let _ = std::fs::remove_dir_all(&root);
}

/// A per-target `registerForChanges` registration pushes for every file
/// of the target whose recomputed argv changed (A3's "affected files").
#[test]
fn target_registration_pushes_every_affected_file() {
    let root = sample_root("target-register");
    let mut session = BspSession::open(&config(&root)).expect("session opens");
    let target = session.workspace_build_targets().targets[0].id.clone();
    session.register_for_changes(&RegisterForChangesParams {
        text_document: None,
        target: Some(target.clone()),
        action: RegisterAction::Register,
    });
    let first = session
        .apply_setting_override("SWIFT_VERSION", "5")
        .expect("the override applies");
    assert_eq!(first.len(), 1, "one registered target file is notified");
    let changed = session
        .apply_setting_override("SWIFT_VERSION", "6")
        .expect("the changed override applies");
    assert_eq!(changed.len(), 1, "the affected file is notified once");
    if let Message::Notification { method, params, .. } = &changed[0] {
        assert_eq!(method, "build/sourceKitOptionsChanged");
        let typed: hbr_bsp::SourceKitOptionsChangedParams =
            serde_json::from_value(params.clone()).expect("typed notification");
        assert!(
            typed
                .text_document
                .uri
                .ends_with("Sources/HelloApp/main.swift"),
            "the pushed file is the target's source: {typed:?}"
        );
    } else {
        panic!("expected a notification, got {:?}", changed[0]);
    }
    session.register_for_changes(&RegisterForChangesParams {
        text_document: None,
        target: Some(target),
        action: RegisterAction::Unregister,
    });
    assert!(
        session
            .apply_setting_override("SWIFT_VERSION", "4")
            .expect("the override applies")
            .is_empty(),
        "an unregistered target pushes nothing"
    );
    let _ = std::fs::remove_dir_all(&root);
}
