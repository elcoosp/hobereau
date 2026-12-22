//! HM-129 pin suite, slice f (pool management): the row's Scope names it
//! directly — "Reference worker agent and pool management for macOS
//! builds at scale". The slices a-e landed the worker (the enrolled
//! [`hbr_remote::worker::WorkerAgent`], the ephemeral
//! [`hbr_remote::sandbox::WorkerSandbox`], the autoscaler, the image
//! contract, the `hobereau-worker` program); this slice lands the POOL:
//! the manager that makes the autoscaler's pure decisions act — it grows
//! a fingerprint by starting the REAL `hobereau-worker` serve process
//! behind its `worker-serve-v1` readiness document, retires idle workers
//! by terminating the process group (the HM-56 discipline) and reaping,
//! and drains everything it started (the leak contract at the pool
//! level).
//!
//! Every pin drives the REAL binary through the sanctioned
//! `hbr_exec::spawn_streaming` seam (HM-07 A1: no direct spawns outside
//! `hbr-exec`; the HM-62 `cas serve` and slice-e pin convention) against
//! the REAL mock REAPI transport (`MockReapiServer`, a real tonic server
//! — the HM-98/99 T2 convention). The workers enroll through the
//! `worker-enrollment-record-v1` replay path (the nightly probe posts
//! the records; the pool never enrolls a fingerprint no record carries —
//! the `HBR-1917` discipline at the pool level, typed `HBR-1922`).

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use hbr_remote::autoscaler::{QueueDepth, Scale, ScalePolicy};
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::pool::{PoolManager, PoolSpec};

/// HM-129's Scope line, quoted verbatim from `milestones/HM-129.md`:
/// "Reference worker agent and pool management for macOS builds at
/// scale." The pool-management clause is slice f's noun; the worker
/// clause is slices a/b/e.
const SCOPE_POOL_MANAGEMENT: &str = "Reference worker agent and pool \
management for macOS builds at scale.";

/// The enrolled digests the record carries (the replay path: the nightly
/// probe posts them; the pool starts workers from them without
/// re-walking the trees).
const TOOLCHAIN_DIGEST: &str = "pool-pin-toolchain-digest";
const SDK_DIGEST: &str = "pool-pin-sdk-digest";

/// The unprovisioned fingerprint a refusing queue names (no record
/// carries it, so no worker of it may ever start).
const UNPROVISIONED_DIGEST: &str = "unprovisioned-toolchain-digest";

/// A per-test scratch dir: the enrollment record, the pool root (a
/// sibling of the state dir, so nothing leaks across tests) and the
/// pool's state dir all ride it.
struct Scratch {
    /// The temp directory backing everything.
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-pool-{tag}-"))
            .tempdir()
            .expect("scratch dir created");
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// Writes the `worker-enrollment-record-v1` record the enrollment
    /// edge (`examples/worker_enroll.rs`) prints — the exact vocabulary
    /// the spawned worker's `--enrollment` replay path parses,
    /// fail-closed.
    fn enrollment_record(&self, toolchain: &str, sdk: Option<&str>) -> PathBuf {
        let mut properties = vec![serde_json::json!({
            "name": PROPERTY_TOOLCHAIN_FINGERPRINT,
            "value": toolchain,
        })];
        if let Some(sdk) = sdk {
            properties.push(serde_json::json!({
                "name": PROPERTY_SDK_FINGERPRINT,
                "value": sdk,
            }));
        }
        let record = serde_json::json!({
            "schema": "worker-enrollment-record-v1",
            "properties": properties,
        });
        let path = self.path().join("enrollment.json");
        fs::write(
            &path,
            serde_json::to_vec_pretty(&record).expect("the record serializes"),
        )
        .expect("the record is written");
        path
    }

    /// The pool root: an EXISTING, empty directory (the pool operator
    /// provisions it; neither the worker nor the pool manager creates
    /// the root itself — the `HBR-1919` provisioning vocabulary).
    fn pool_root(&self) -> PathBuf {
        let root = self.path().join("pool");
        fs::create_dir_all(&root).expect("pool root created");
        root
    }
}

/// A queue of `count` actions requiring `fingerprint` (the REAL
/// client-lowered platform property lists the autoscaler's
/// `QueueDepth::of_platform_properties` counts — slice c's vocabulary).
fn queue_requiring(fingerprint: &str, count: usize) -> QueueDepth {
    let action = vec![(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        String::from(fingerprint),
    )];
    let waiting: Vec<Vec<(String, String)>> = vec![action; count];
    QueueDepth::of_platform_properties(waiting.iter().map(Vec::as_slice))
}

/// The pool spec the pins drive: the REAL binary, the CAS lane address
/// the caller keeps alive (the mock REAPI transport), the provisioned
/// root and state dir, one record per fingerprint.
fn pool_spec(scratch: &Scratch, pool_root: PathBuf, cas: String) -> PoolSpec {
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    PoolSpec {
        worker_bin: PathBuf::from(worker_bin()),
        cas,
        pool_root,
        state_dir: scratch.path().join("state"),
        policy: ScalePolicy::new(1, 1, 4).expect("the pin policy is valid"),
        records: BTreeMap::from([(String::from(TOOLCHAIN_DIGEST), record)]),
    }
}

/// The worker binary's path (`CARGO_BIN_EXE_hobereau-worker`; cargo only
/// defines it once the binary target exists — slice e's convention).
fn worker_bin() -> String {
    std::env::var("CARGO_BIN_EXE_hobereau-worker")
        .expect("the hobereau-worker binary target is built")
}

/// HM-129's Scope line, quoted verbatim ("Reference worker agent and
/// pool management for macOS builds at scale"):
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// The GROW half: with a queue requiring the enrolled fingerprint and
/// an empty pool, one reconcile decision is `Scale::Out { count: 1 }`
/// and the pool ACTS on it — the REAL `hobereau-worker` serve process
/// starts behind its `worker-serve-v1` readiness document, the
/// advertisement it reports is exactly the record's enrolled digests
/// (the pool counts what the worker really advertises, never what the
/// spec promised), and the observed `PoolState` keys it on the
/// toolchain fingerprint. `drain` terminates the process group and
/// reaps (the readiness document is gone with it), the pool root stays
/// empty (an idle serve worker creates no sandbox), and a second drain
/// is an honest no-op.
#[test]
fn the_pool_grows_to_the_target_over_the_real_worker() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("grow");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let mut pool = PoolManager::new(pool_spec(
        &scratch,
        pool_root.clone(),
        format!("{}", server.addr()),
    ))
    .expect("the pool starts");

    let queue = queue_requiring(TOOLCHAIN_DIGEST, 1);
    let decisions = pool.reconcile(&queue).expect("the pool reconciles");
    assert_eq!(
        decisions.len(),
        1,
        "one fingerprint, one decision: {decisions:?}"
    );
    assert_eq!(
        decisions[0].scale,
        Scale::Out { count: 1 },
        "an empty pool grows to the target: {decisions:?}"
    );
    assert_eq!(
        pool.workers().len(),
        1,
        "the pool started one serving worker: {:?}",
        pool.workers()
    );
    let handle = &pool.workers()[0];
    assert_eq!(
        handle.fingerprint, TOOLCHAIN_DIGEST,
        "it serves the decided fingerprint"
    );
    assert!(handle.pid > 0, "the worker is a real process");
    assert!(
        handle.readiness.exists(),
        "the readiness document landed in the pool's state dir"
    );

    // The document the worker really advertises (the pool parsed the
    // worker's own startup document, not the spec's record).
    let doc: serde_json::Value =
        serde_json::from_slice(&fs::read(&handle.readiness).expect("the readiness file reads"))
            .expect("the readiness document is one JSON object");
    assert_eq!(
        doc["schema"], "worker-serve-v1",
        "the startup schema: {doc}"
    );
    let properties = doc["properties"]
        .as_array()
        .expect("the advertisement is a list");
    let names: Vec<&str> = properties
        .iter()
        .map(|property| property["name"].as_str().expect("each names itself"))
        .collect();
    assert_eq!(
        names,
        vec!["hbr.sdk-fingerprint", "hbr.toolchain-fingerprint"],
        "the advertisement is the sorted wire vocabulary: {properties:?}"
    );
    let values: Vec<&str> = properties
        .iter()
        .map(|property| property["value"].as_str().expect("each carries its value"))
        .collect();
    assert_eq!(
        values,
        vec![SDK_DIGEST, TOOLCHAIN_DIGEST],
        "the advertisement carries the enrolled digests: {properties:?}"
    );
    assert_eq!(
        pool.pool_state().workers.get(TOOLCHAIN_DIGEST).copied(),
        Some(1),
        "the observed pool counts the worker under its fingerprint"
    );

    // The drain: the leak contract at the pool level.
    let readiness_path = pool.workers()[0].readiness.clone();
    pool.drain().expect("the pool drains");
    assert!(
        pool.workers().is_empty(),
        "drain reaps every worker the pool started"
    );
    assert!(
        !readiness_path.exists(),
        "the retired worker's readiness document is gone"
    );
    assert_eq!(
        fs::read_dir(&pool_root)
            .expect("pool root readable")
            .count(),
        0,
        "an idle serve worker leaves nothing in the pool root"
    );
    pool.drain().expect("a second drain is a no-op");
}

/// HM-129's Scope line, quoted verbatim ("Reference worker agent and
/// pool management for macOS builds at scale"):
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// The SHRINK half: with two actions waiting the pool grows to two
/// (serials 1 and 2, in start order); with the queue drained the
/// autoscaler's verdict is `Scale::In { count: 1 }` (the policy floor
/// keeps one) and the pool ACTS on it — the NEWEST worker (serial 2) is
/// the one retired and reaped, the floor worker (serial 1) keeps
/// serving, the observed state drops to one, and `drain` reaps the
/// survivor (nothing leaks).
#[test]
fn the_pool_shrinks_to_the_floor_and_reaps_the_retired_worker() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("shrink");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let mut pool = PoolManager::new(pool_spec(
        &scratch,
        pool_root.clone(),
        format!("{}", server.addr()),
    ))
    .expect("the pool starts");

    let busy = queue_requiring(TOOLCHAIN_DIGEST, 2);
    let decisions = pool.reconcile(&busy).expect("the pool reconciles");
    assert_eq!(
        decisions[0].scale,
        Scale::Out { count: 2 },
        "two waiting actions scale out to two workers: {decisions:?}"
    );
    let serials: Vec<u64> = pool.workers().iter().map(|worker| worker.serial).collect();
    assert_eq!(serials, vec![1, 2], "the workers started in serial order");

    let idle = QueueDepth::default();
    let decisions = pool.reconcile(&idle).expect("the pool reconciles");
    assert_eq!(
        decisions[0].scale,
        Scale::In { count: 1 },
        "an empty queue shrinks to the policy floor: {decisions:?}"
    );
    let serials: Vec<u64> = pool.workers().iter().map(|worker| worker.serial).collect();
    assert_eq!(
        serials,
        vec![1],
        "the NEWEST worker (serial 2) retired; the floor worker keeps serving"
    );
    assert_eq!(
        pool.pool_state().workers.get(TOOLCHAIN_DIGEST).copied(),
        Some(1),
        "the observed pool matches the target"
    );

    pool.drain().expect("the pool drains");
    assert!(pool.workers().is_empty(), "the survivor is reaped too");
}

/// HM-129's Scope line, quoted verbatim ("Reference worker agent and
/// pool management for macOS builds at scale"):
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// The fail-closed half: a queue requiring a fingerprint NO provisioned
/// record carries produces a `Scale::Out` decision the pool refuses —
/// typed `HBR-1922` naming the fingerprint, NOTHING spawned, the pool
/// state empty (the `HBR-1917` discipline at the pool level: the pool
/// never enrolls a fingerprint nobody recorded; it cannot guess one).
#[test]
fn the_pool_refuses_to_enroll_a_fingerprint_no_record_carries() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("unprovisioned");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let mut pool = PoolManager::new(pool_spec(
        &scratch,
        pool_root.clone(),
        format!("{}", server.addr()),
    ))
    .expect("the pool starts");

    let queue = queue_requiring(UNPROVISIONED_DIGEST, 1);
    let error = pool
        .reconcile(&queue)
        .expect_err("an unprovisioned fingerprint refuses");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().raw(),
        1922,
        "the refusal is the typed pool-start diagnostic: {error}"
    );
    let rendered = error.to_string();
    assert!(
        rendered.contains(UNPROVISIONED_DIGEST),
        "the refusal names the fingerprint it cannot enroll: {rendered}"
    );
    assert!(
        pool.workers().is_empty(),
        "the refusal happens before any process exists"
    );
    assert!(
        pool.pool_state().workers.is_empty(),
        "the pool state stays empty: {:?}",
        pool.pool_state()
    );
    assert_eq!(
        fs::read_dir(&pool_root)
            .expect("pool root readable")
            .count(),
        0,
        "the refused fingerprint created nothing in the pool root"
    );
}

/// HM-129's Scope line, quoted verbatim ("Reference worker agent and
/// pool management for macOS builds at scale"):
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// The provisioning half: the pool root is operator provisioning (the
/// `HBR-1919` vocabulary the worker program itself speaks) — a manager
/// built over a root that does not exist refuses before it can start
/// any worker.
#[test]
fn the_pool_refuses_a_missing_pool_root() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("no-root");
    let missing_root = scratch.path().join("never-provisioned");
    // No REAPI transport is needed: the provisioning refusal happens
    // before the pool could start any worker.
    let spec = PoolSpec {
        pool_root: missing_root,
        ..pool_spec(&scratch, scratch.pool_root(), String::from("127.0.0.1:1"))
    };
    let Err(error) = PoolManager::new(spec) else {
        panic!("a missing pool root refuses");
    };
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().raw(),
        1919,
        "the refusal rides the operator-provisioning vocabulary: {error}"
    );
}
