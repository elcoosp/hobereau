//! HM-98 pin suite, slice b (the poisoning-defense slice): the scope
//! line's "Poisoning defense: signed action-result entries from trusted
//! writers, enforcement option, verify sampling, quarantine; namespaces
//! by toolchain fingerprint" — exercised over the REAL tonic wire (the
//! in-process reference server), the signature riding the action result
//! inside `ExecutedActionMetadata.auxiliary_metadata`.

use std::sync::Arc;
use std::time::Duration;

use hbr_remote::action::ActionSpec;
use hbr_remote::digest::DigestFunction;
use hbr_remote::grpc::{GrpcCasBackend, RetryPolicy};
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::trust::{Enforcement, PoisonGuard, TrustedWriters, WriterKey};

/// A capture sink for journal-shape assertions (the HM-97 pattern).
#[derive(Default)]
struct CaptureSink {
    events: std::sync::Mutex<Vec<hbr_events::Event>>,
}

impl hbr_events::EventSink for CaptureSink {
    fn emit(&self, event: hbr_events::Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

impl CaptureSink {
    fn diagnostic_codes(&self) -> Vec<String> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                hbr_events::Event::Diagnostic { code, .. } => Some(code.clone()),
                _ => None,
            })
            .collect()
    }
}

/// The short policy the wire tests run under.
fn test_policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
        timeout: Duration::from_millis(300),
    }
}

/// One backend over the real reference server.
fn wire_backend(server: &MockReapiServer) -> Arc<GrpcCasBackend> {
    Arc::new(
        GrpcCasBackend::connect(server.addr(), "")
            .expect("connects")
            .with_policy(test_policy()),
    )
}

/// The spec whose digest keys the action result.
fn spec_digest() -> hbr_remote::digest::RemoteDigest {
    let spec = ActionSpec {
        argv: vec!["swiftc".to_owned(), "-c".to_owned(), "a.swift".to_owned()],
        env: Vec::new(),
        working_directory: "src".to_owned(),
        output_paths: vec!["a.o".to_owned()],
        input_tree_hex: "cd".repeat(32),
        ..Default::default()
    };
    spec.action_digest(DigestFunction::Blake3)
}

/// A plausible stored result.
fn honest_result() -> reapi::ActionResult {
    reapi::ActionResult {
        exit_code: 0,
        stdout_raw: b"compilation ok".to_vec(),
        ..reapi::ActionResult::default()
    }
}

/// The trust store with the one trusted CI writer.
fn writers() -> TrustedWriters {
    TrustedWriters::new().with_writer(WriterKey::new("ci-writer", [9_u8; 32]))
}

/// HM-98 A2: "An action-result entry with an invalid or missing writer
/// signature is ignored when enforcement is on and journaled as a
/// poisoning suspect." The three refusal shapes ride the real gRPC
/// wire: a TAMPERED payload (the sealed bytes altered after sealing),
/// a MISSING signature (the result stored unsigned), and an entry that
/// verifies but names a FOREIGN namespace. Each is ignored (`None`) and
/// journaled `HBR-1909`; the honest signed entry through the same guard
/// returns.
#[test]
fn a2_invalid_or_missing_signatures_are_ignored_and_journaled() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = wire_backend(&server);
    let digest = spec_digest();
    let sink = Arc::new(CaptureSink::default());
    let guard = PoisonGuard::new(
        "fp-toolchain-a",
        Enforcement::Strict,
        writers(),
        sink.clone(),
    );

    // The honest half: the writer seals, the reader admits and the
    // signature is stripped from what comes back.
    backend
        .update_action_result_signed(&digest, &honest_result(), &guard, &writers(), "ci-writer")
        .expect("the signed write proceeds");
    let admitted = backend
        .get_action_result_verified(&digest, &guard)
        .expect("the read proceeds");
    let admitted = admitted.expect("the honest signed entry is admitted");
    assert_eq!(
        admitted.stdout_raw,
        honest_result().stdout_raw,
        "the canonical result comes back"
    );
    assert!(
        hbr_remote::trust::extract_signature(&admitted).is_none(),
        "the signature is stripped on the way out"
    );

    // The tampered half: a poisoned writer re-seals a DIFFERENT result
    // under the same action digest with a valid-looking but wrong tag.
    let poisoned = reapi::ActionResult {
        exit_code: 0,
        stdout_raw: b"evil output".to_vec(),
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&digest, &poisoned)
        .expect("the raw write proceeds (the wire accepts)");
    // ...and an honest-looking but invalid tag over the honest payload.
    let mut forged = honest_result();
    let forged_entry = hbr_remote::trust::SignedEntry {
        namespace: "fp-toolchain-a".to_owned(),
        writer_id: "ci-writer".to_owned(),
        tag: "0f".repeat(32),
    };
    hbr_remote::trust::attach_signature(&mut forged, forged_entry);
    backend
        .update_action_result(&digest, &forged)
        .expect("the forged write lands on the wire");
    let verdict = backend
        .get_action_result_verified(&digest, &guard)
        .expect("the read proceeds");
    assert!(verdict.is_none(), "the forged entry is ignored (A2)");

    // The missing-signature half: the result stored with NO writer
    // signature at all.
    let unsigned_digest = spec_digest();
    backend
        .update_action_result(&unsigned_digest, &honest_result())
        .expect("the unsigned write proceeds");
    let verdict = backend
        .get_action_result_verified(&unsigned_digest, &guard)
        .expect("the read proceeds");
    assert!(verdict.is_none(), "the unsigned entry is ignored (A2)");

    // The foreign-namespace half: honestly sealed, but for another
    // toolchain fingerprint than the guard trusts.
    let foreign_guard = PoisonGuard::new(
        "fp-toolchain-b",
        Enforcement::Strict,
        writers(),
        sink.clone(),
    );
    let foreign_digest = spec_digest();
    backend
        .update_action_result_signed(
            &foreign_digest,
            &honest_result(),
            &foreign_guard,
            &writers(),
            "ci-writer",
        )
        .expect("the foreign-sealed write proceeds");
    let verdict = backend
        .get_action_result_verified(&foreign_digest, &guard)
        .expect("the read proceeds");
    assert!(verdict.is_none(), "a foreign-namespace entry is ignored");

    // Every refusal journaled exactly one HBR-1909 (the honest reads
    // journal nothing).
    let codes = sink.diagnostic_codes();
    let suspects = codes.iter().filter(|code| *code == "HBR-1909").count();
    assert_eq!(suspects, 3, "one suspect per refused entry: {codes:?}");
}

/// Enforcement is an option: with `Enforcement::Off` the same unsigned
/// entry is admitted (the legacy posture); with `Sampled` the sampler's
/// deterministic per-key decision decides whether the entry verifies.
#[test]
fn a2_enforcement_is_an_option_with_deterministic_sampling() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = wire_backend(&server);
    let digest = spec_digest();
    let sink = Arc::new(CaptureSink::default());

    // The unsigned entry under `Off`: admitted.
    let off_guard = PoisonGuard::new("fp", Enforcement::Off, writers(), sink.clone());
    backend
        .update_action_result(&digest, &honest_result())
        .expect("the unsigned write proceeds");
    let verdict = backend
        .get_action_result_verified(&digest, &off_guard)
        .expect("the read proceeds");
    assert!(verdict.is_some(), "off enforcement admits the entry");
    assert!(sink.diagnostic_codes().is_empty(), "nothing journaled");

    // The same unsigned entry under `Sampled { rate_pct: 100 }` (every
    // entry samples): refused like Strict.
    let all_guard = PoisonGuard::new(
        "fp",
        Enforcement::Sampled { rate_pct: 100 },
        writers(),
        sink.clone(),
    );
    let verdict = backend
        .get_action_result_verified(&digest, &all_guard)
        .expect("the read proceeds");
    assert!(
        verdict.is_none(),
        "a fully-sampled unsigned entry is refused"
    );

    // The deterministic sampler: the same key always decides the same
    // way on every host.
    let sampled = Enforcement::Sampled { rate_pct: 40 };
    assert_eq!(
        sampled.samples("the-entry-key"),
        sampled.samples("the-entry-key")
    );
}

/// The quarantine convention: a refused entry's bytes land under
/// `<root>/quarantine/poison/<key>.rejected` for operator inspection.
#[test]
fn a2_refused_entries_quarantine_under_the_cache_root() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = wire_backend(&server);
    let digest = spec_digest();
    let sink = Arc::new(CaptureSink::default());
    let root = tempfile::tempdir().expect("quarantine root");
    let guard = PoisonGuard::new(
        "fp-toolchain-a",
        Enforcement::Strict,
        writers(),
        sink.clone(),
    )
    .with_quarantine_root(root.path().to_path_buf());

    backend
        .update_action_result(&digest, &honest_result())
        .expect("the unsigned write proceeds");
    let verdict = backend
        .get_action_result_verified(&digest, &guard)
        .expect("the read proceeds");
    assert!(verdict.is_none(), "the unsigned entry is refused");
    let quarantined = root
        .path()
        .join("quarantine")
        .join("poison")
        .join(format!("{}.rejected", digest.hash));
    let bytes = std::fs::read(&quarantined).expect("the refused bytes are quarantined");
    // The quarantined payload is the encoded action result — the stdout
    // text rides inside the protobuf framing, so the check is a
    // substring scan, not a prefix.
    let needle = b"compilation ok";
    assert!(
        bytes.windows(needle.len()).any(|window| window == needle),
        "the refused payload is preserved for inspection"
    );
}

/// The sealing path refuses an unregistered writer (HBR-1908), and the
/// typed refusals map their registry diagnostics.
#[test]
fn a2_unregistered_writers_refuse_typed() {
    let error =
        hbr_remote::trust::SignedEntry::seal("fp", "intruder", b"payload", &TrustedWriters::new())
            .expect_err("an unregistered writer refuses");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().raw(), 1908, "HBR-1908");
}
