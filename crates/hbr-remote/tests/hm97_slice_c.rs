//! HM-97 pin suite, slice c (the policy slice): the scope line's
//! "gRPC (tonic): `ContentAddressableStorage`, `ByteStream` with
//! compressed blobs, `ActionCache`, `Capabilities`" and "Lookup order
//! local then remote; hit verified, materialized into local CAS,
//! journaled tier=L2; async uploads; retries, timeouts, offline mode" —
//! the `ActionCache` verbs with the Action digest construction from the
//! command, the retry/deadline policy and the offline mode, exercised
//! against the real tonic reference server with the fault injections the
//! policies target.

use std::sync::Arc;
use std::time::Duration;

use hbr_cas::CasStore;
use hbr_remote::action::ActionSpec;
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::grpc::{GrpcCasBackend, RetryPolicy};
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

/// A scratch cache directory unique per test, kept alive by the guard.
fn scratch(label: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("scratch dir is creatable");
    let path = dir.path().join(label);
    std::fs::create_dir_all(&path).expect("scratch subdir is creatable");
    (dir, path)
}

/// The short policy the fault-injection tests run under.
fn test_policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
        timeout: Duration::from_millis(300),
    }
}

/// The scope's `ActionCache` verbs + the Action digest construction: the
/// spec lowers to the canonical Action bytes, the digest keys the
/// `UpdateActionResult`/`GetActionResult` pair, a fresh backend reads
/// back what the first stored (including the output file digest), and
/// the unknown digest is the documented not-found miss.
#[test]
fn c_action_cache_verbs_round_trip_over_grpc() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(
        GrpcCasBackend::connect(server.addr(), "")
            .expect("connects")
            .with_policy(test_policy()),
    );
    let spec = ActionSpec {
        argv: vec![
            "swiftc".to_owned(),
            "-c".to_owned(),
            "main.swift".to_owned(),
        ],
        env: vec![("TOOLCHAIN_ROOT".to_owned(), "/opt/toolchain".to_owned())],
        working_directory: "src".to_owned(),
        output_paths: vec!["main.o".to_owned()],
        input_tree_hex: "ab".repeat(32),
        ..Default::default()
    };
    let action_digest = spec.action_digest(DigestFunction::Blake3);

    let miss = backend
        .get_action_result(&action_digest)
        .expect("the miss is honest");
    assert!(miss.is_none(), "the unknown action digest is None");

    let stored = reapi::ActionResult {
        exit_code: 0,
        output_files: vec![reapi::OutputFile {
            path: "main.o".to_owned(),
            digest: Some(reapi::Digest {
                hash: "cd".repeat(32),
                size_bytes: 512,
            }),
            is_executable: false,
            ..reapi::OutputFile::default()
        }],
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action_digest, &stored)
        .expect("the update lands");
    assert!(
        server
            .requests()
            .iter()
            .any(|line| line.starts_with("ActionCache/UpdateActionResult")),
        "the update journaled: {:?}",
        server.requests()
    );
    let fetched = backend
        .get_action_result(&action_digest)
        .expect("the hit fetches")
        .expect("the stored result comes back");
    assert_eq!(fetched.exit_code, 0);
    assert_eq!(fetched.output_files[0].path, "main.o");
    assert_eq!(
        fetched.output_files[0]
            .digest
            .as_ref()
            .map(|digest| digest.hash.clone()),
        Some("cd".repeat(32))
    );
    // The digest is content-derived: the same spec re-digests identically,
    // a changed command misses.
    assert_eq!(spec.action_digest(DigestFunction::Blake3), action_digest);
    let mut changed = spec.clone();
    changed.argv[1] = "-emit-object".to_owned();
    let other = changed.action_digest(DigestFunction::Blake3);
    assert_ne!(other, action_digest);
    assert!(
        backend
            .get_action_result(&other)
            .expect("the miss is honest")
            .is_none()
    );
}

/// The scope line's "retries": the fault injection answers UNAVAILABLE
/// for the first two requests; the policy retries and the third attempt
/// lands — the exchange succeeds, never a build failure.
#[test]
fn c_retries_recover_from_unavailable() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(
        GrpcCasBackend::connect(server.addr(), "")
            .expect("connects")
            .with_policy(test_policy()),
    );
    let spec = ActionSpec {
        argv: vec!["retry".to_owned()],
        env: Vec::new(),
        working_directory: String::new(),
        output_paths: Vec::new(),
        input_tree_hex: "11".repeat(32),
        ..Default::default()
    };
    let action_digest = spec.action_digest(DigestFunction::Blake3);
    server.unavailable_next(2);
    let miss = backend
        .get_action_result(&action_digest)
        .expect("the retries recover into the honest miss");
    assert!(
        miss.is_none(),
        "the third attempt lands, the miss is honest"
    );
}

/// The scope line's "timeouts": the fault injection stalls past the
/// policy deadline; every attempt expires and the exchange is the typed
/// outage (`HBR-1901` class) — a backend too slow to serve is degraded
/// exactly like an unreachable one, never a hang.
#[test]
fn c_timeouts_cap_a_stalled_peer() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let policy = RetryPolicy {
        max_attempts: 2,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(5),
        timeout: Duration::from_millis(100),
    };
    let backend = Arc::new(
        GrpcCasBackend::connect(server.addr(), "")
            .expect("connects")
            .with_policy(policy),
    );
    let spec = ActionSpec {
        argv: vec!["stall".to_owned()],
        env: Vec::new(),
        working_directory: String::new(),
        output_paths: Vec::new(),
        input_tree_hex: "22".repeat(32),
        ..Default::default()
    };
    let action_digest = spec.action_digest(DigestFunction::Blake3);
    server.stall_next(2, Duration::from_millis(500));
    let started = std::time::Instant::now();
    let error = match backend.get_action_result(&action_digest) {
        Ok(Some(_)) => panic!("a stalled peer must not serve"),
        Ok(None) => panic!("a stalled peer must not answer"),
        Err(error) => error,
    };
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().raw(), 1901, "the outage class: {error}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the deadline capped the exchange at {:?}",
        started.elapsed()
    );
}

/// The scope line's "offline mode": the facade skips the remote tier
/// entirely — no wire traffic, no outage warnings, honest local-only
/// outcomes, the local tier intact.
#[test]
fn c_offline_mode_skips_the_remote_tier() {
    let (_guard_a, dir_a) = scratch("c-offline-push");
    let store_a = CasStore::open(&dir_a).expect("store a opens");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let blob = b"the offline blob";
    let digest = hbr_cas::Digest::of_bytes(blob);
    store_a.put_content(blob).expect("local put");
    server.put_blob(&digest.to_hex(), blob);

    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("connects"));
    let journal_a = hbr_events::Journal::open(
        &dir_a.join("j"),
        &hbr_events::BuildId::parse("offline").expect("build id"),
    )
    .expect("journal opens");
    let mut cache_a = RemoteCache::open(&store_a, backend.clone(), Arc::new(journal_a))
        .expect("a opens")
        .with_offline(true);
    let outcome = cache_a.push(&digest).expect("push degrades offline");
    assert_eq!(outcome, PushOutcome::LocalOnly, "no wire traffic offline");
    let before = server.requests().len();

    let (_guard_b, dir_b) = scratch("c-offline-fetch");
    let store_b = CasStore::open(&dir_b).expect("store b opens");
    let journal_b = hbr_events::Journal::open(
        &dir_b.join("j"),
        &hbr_events::BuildId::parse("offline-b").expect("build id"),
    )
    .expect("journal opens");
    let mut cache_b = RemoteCache::open(&store_b, backend, Arc::new(journal_b))
        .expect("b opens")
        .with_offline(true);
    let outcome = cache_b
        .fetch(&digest, blob.len() as u64)
        .expect("offline fetch degrades honestly");
    assert_eq!(outcome, FetchOutcome::Miss, "local-only miss offline");
    assert_eq!(
        server.requests().len(),
        before,
        "not one request crossed the wire offline"
    );
    // The local tier keeps working while offline.
    let local = b"a local blob kept while offline";
    store_b.put_content(local).expect("local put");
    let local_digest = hbr_cas::Digest::of_bytes(local);
    let outcome = cache_b
        .fetch(&local_digest, local.len() as u64)
        .expect("the local tier survives offline");
    assert_eq!(outcome, FetchOutcome::LocalHit);
}
