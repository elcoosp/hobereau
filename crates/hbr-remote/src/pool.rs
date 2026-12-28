//! The build farm's pool manager (HM-129 slice f): the actuator that
//! makes the autoscaler's pure decisions real. The row's Scope names the
//! noun directly — "Reference worker agent and pool management for
//! macOS builds at scale" — and slices a-e landed everything EXCEPT the
//! pool: the enrolled [`WorkerAgent`], the ephemeral
//! [`WorkerSandbox`](crate::sandbox::WorkerSandbox), the pure autoscaler
//! ([`decide`]), the image contract and the `hobereau-worker` program.
//! This module closes the loop: one `reconcile` tick observes the pool
//! as it really is (the workers' own advertisements), asks the
//! autoscaler for the decisions, and ACTS — `Scale::Out` starts the
//! REAL `hobereau-worker` serve process behind its readiness document,
//! `Scale::In` terminates the newest idle workers and reaps them.
//!
//! One vocabulary by construction: the queue depth keys on the
//! fingerprint the client lowers, the pool state keys on the
//! fingerprint the workers really advertise (parsed fail-closed from
//! their own `worker-serve-v1` readiness documents, never trusted from
//! the spec that launched them), and the autoscaler speaks only those
//! fingerprints. A fingerprint no enrollment record provisions can
//! never be enrolled — the pool refuses typed (`HBR-1922`) rather than
//! guessing (the `HBR-1917` discipline at the pool level).
//!
//! The leak contract holds at the pool level: every worker the pool
//! started is terminated by process group (the HM-56 discipline) and
//! reaped on retire and on drain — and a broken contract refuses typed
//! (`HBR-1923`), never a silent orphan process.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;

use crate::autoscaler::{PoolState, QueueDepth, Scale, ScaleDecision, ScalePolicy, decide};
use crate::error::{RemoteError, RemoteResult};
use crate::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use crate::worker::WorkerAgent;
use crate::worker_serve::STARTUP_SCHEMA;

/// The pool's provisioning: everything the manager needs to turn a
/// decision into a running worker. The records are the farm's
/// enrollment vocabulary — one `worker-enrollment-record-v1` record per
/// toolchain fingerprint the pool may host (the nightly probe posts
/// them; `examples/worker_enroll.rs` prints them).
pub struct PoolSpec {
    /// The `hobereau-worker` binary the pool starts.
    pub worker_bin: PathBuf,
    /// The REAPI CAS lane address the workers front.
    pub cas: String,
    /// The operator-provisioned pool root (it must already exist; the
    /// `HBR-1919` vocabulary the worker program itself speaks).
    pub pool_root: PathBuf,
    /// The pool's own state directory: one readiness document per
    /// serving worker, named by serial (pool-side scratch, created by
    /// the manager).
    pub state_dir: PathBuf,
    /// The scaling policy the autoscaler decides under.
    pub policy: ScalePolicy,
    /// The enrollment records, keyed by the toolchain fingerprint each
    /// carries. A fingerprint missing here can never be enrolled.
    pub records: BTreeMap<String, PathBuf>,
}

/// One serving worker the pool started (an observation snapshot; the
/// live process handle stays private to the manager).
#[derive(Clone, Debug)]
pub struct WorkerHandle {
    /// The enrollment serial (1-based, in start order).
    pub serial: u64,
    /// The serving process's pid.
    pub pid: u32,
    /// The toolchain fingerprint the worker serves (the decision that
    /// started it; verified against its own advertisement).
    pub fingerprint: String,
    /// The readiness document the worker mirrored (removed on retire).
    pub readiness: PathBuf,
    /// The REAPI endpoint the worker's startup document reported when it
    /// bound one (HM-129 slice i) — the address a client executes
    /// against; `None` for a document that carried no `listen` field.
    pub listen: Option<SocketAddr>,
}

/// One tracked worker: the live process, the fingerprints its own
/// readiness document advertised, and the bookkeeping the observations
/// report.
struct PoolWorker {
    serial: u64,
    fingerprint: String,
    readiness: PathBuf,
    child: hbr_exec::StreamingChild,
    agent: WorkerAgent,
    listen: Option<SocketAddr>,
}

impl PoolWorker {
    fn handle(&self) -> WorkerHandle {
        WorkerHandle {
            serial: self.serial,
            pid: self.child.pid(),
            fingerprint: self.fingerprint.clone(),
            readiness: self.readiness.clone(),
            listen: self.listen,
        }
    }
}

/// The build farm's pool manager: reconciles the autoscaler's decisions
/// against the workers it started, one [`PoolManager::reconcile`] per
/// tick. The manager supervises exactly the workers it started (the
/// pool root itself is operator provisioning) and reaps everything on
/// drop.
pub struct PoolManager {
    spec: PoolSpec,
    workers: Vec<PoolWorker>,
    next_serial: u64,
}

impl PoolManager {
    /// Builds a manager over the provisioned spec. The pool root is
    /// operator provisioning: a root that does not exist refuses (the
    /// `HBR-1919` vocabulary) — the pool never creates it. The state
    /// directory is pool-side scratch and is created here.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WorkerSandbox`] when the pool root does not exist
    /// or the state directory cannot be created.
    pub fn new(spec: PoolSpec) -> RemoteResult<Self> {
        if !spec.pool_root.is_dir() {
            return Err(RemoteError::WorkerSandbox {
                detail: format!(
                    "the pool root is operator provisioning and does not exist: {}",
                    spec.pool_root.display()
                ),
            });
        }
        std::fs::create_dir_all(&spec.state_dir).map_err(|error| RemoteError::WorkerSandbox {
            detail: format!("the pool state directory could not be created: {error}"),
        })?;
        Ok(Self {
            workers: Vec::new(),
            next_serial: 1,
            spec,
        })
    }

    /// One reconciliation tick: reaps workers whose process exited since
    /// the last tick (an honest pool counts the living), computes the
    /// autoscaler's decisions over the observed pool state, and acts.
    /// `Scale::Out` starts the decided number of workers of that
    /// fingerprint; `Scale::In` retires the newest workers of the
    /// fingerprint down to the target. Returns the decisions that drove
    /// the tick (the golden's evidence).
    ///
    /// # Errors
    ///
    /// [`RemoteError::PoolStart`] when a decided fingerprint is
    /// unprovisioned, the launch fails, the worker dies before its
    /// readiness document or its advertisement disagrees with the
    /// decision (no half-started process is left behind).
    /// [`RemoteError::PoolRetire`] when the retirement's leak contract
    /// breaks.
    pub fn reconcile(&mut self, queue: &QueueDepth) -> RemoteResult<Vec<ScaleDecision>> {
        self.reap_dead();
        let agents: Vec<WorkerAgent> = self
            .workers
            .iter()
            .map(|worker| worker.agent.clone())
            .collect();
        let pool = PoolState::of_advertisements(&agents);
        let decisions = decide(queue, &pool, &self.spec.policy);
        for decision in &decisions {
            match decision.scale {
                Scale::Out { count } => {
                    for _ in 0..count {
                        self.start_worker(&decision.fingerprint)?;
                    }
                }
                Scale::In { count } => self.retire(&decision.fingerprint, count)?,
                Scale::Hold => {}
            }
        }
        Ok(decisions)
    }

    /// The serving workers (an observation snapshot, in serial order).
    #[must_use]
    pub fn workers(&self) -> Vec<WorkerHandle> {
        self.workers.iter().map(PoolWorker::handle).collect()
    }

    /// The observed pool state: what the live workers really advertise,
    /// keyed by fingerprint ([`PoolState::of_advertisements`] — the
    /// autoscaler's own vocabulary, one fingerprint vocabulary by
    /// construction).
    #[must_use]
    pub fn pool_state(&self) -> PoolState {
        PoolState::of_advertisements(self.workers.iter().map(|worker| &worker.agent))
    }

    /// Terminates and reaps EVERY worker the pool started (the leak
    /// contract at the pool level): the process table holds nothing of
    /// the pool's afterwards and each worker's readiness document is
    /// removed. Idempotent over an empty pool.
    ///
    /// # Errors
    ///
    /// [`RemoteError::PoolRetire`] when a worker cannot be terminated or
    /// reaped (every worker is still attempted; the first failure is
    /// reported).
    pub fn drain(&mut self) -> RemoteResult<()> {
        reap_workers(std::mem::take(&mut self.workers))
    }

    /// Removes workers whose process exited since the last tick (the
    /// bounded `try_wait`): an honest pool counts the living. The dead
    /// worker's readiness document goes with it.
    fn reap_dead(&mut self) {
        let mut dead: Vec<PathBuf> = Vec::new();
        self.workers
            .retain_mut(|worker| match worker.child.try_wait() {
                Ok(Some(_)) => {
                    dead.push(worker.readiness.clone());
                    false
                }
                _ => true,
            });
        for readiness in dead {
            let _ = std::fs::remove_file(readiness);
        }
    }

    /// Starts ONE worker of `fingerprint` and waits (bounded) for its
    /// readiness document. The worker enrolls through the record's
    /// replay path — the pool never guesses a fingerprint. The
    /// advertisement the worker REPORTS is parsed fail-closed and
    /// verified against the decision (the pool counts what the worker
    /// really advertises, never what the record promised); any failure
    /// kills the half-started process before the refusal.
    fn start_worker(&mut self, fingerprint: &str) -> RemoteResult<()> {
        let record = self
            .spec
            .records
            .get(fingerprint)
            .ok_or_else(|| RemoteError::PoolStart {
                detail: format!(
                    "no enrollment record is provisioned for the fingerprint \
                     {fingerprint} (the nightly probe posts the records)"
                ),
            })?;
        let serial = self.next_serial;
        let readiness = self
            .spec
            .state_dir
            .join(format!("worker-{serial}-readiness.json"));
        // The serial restarts at 1 with every manager: a readiness
        // document left behind by an earlier manager (or a crash) must
        // never be mistaken for the advertisement of the worker starting
        // NOW. Refuse typed when the stale path cannot be cleared.
        clear_stale_readiness(&readiness)?;
        let request = hbr_exec::ToolRequest {
            argv: vec![
                self.spec.worker_bin.display().to_string(),
                String::from("--enrollment"),
                record.display().to_string(),
                String::from("--cas"),
                self.spec.cas.clone(),
                String::from("--pool-root"),
                self.spec.pool_root.display().to_string(),
                String::from("--readiness"),
                readiness.display().to_string(),
            ],
            env: BTreeMap::from([(
                String::from("PATH"),
                std::env::var("PATH").unwrap_or_default(),
            )]),
            cwd: self.spec.state_dir.clone(),
            stdin: None,
            timeout: None,
            limits: hbr_exec::Limits::default(),
            tag: String::from("hbr-pool-worker"),
        };
        let mut child =
            hbr_exec::spawn_streaming(&hbr_exec::RealDriver::new(), &request).map_err(|error| {
                RemoteError::PoolStart {
                    detail: format!("the worker process could not spawn: {}", error.message()),
                }
            })?;
        // The bounded readiness-or-death poll (a retry bound, never a
        // wall-clock measurement, C.3): the readiness document appears,
        // or the worker dies trying — either way the tick resolves.
        let mut bytes = None;
        let mut failure = None;
        for _ in 0..400 {
            match child.try_wait() {
                Ok(Some(response)) => {
                    let stderr = String::from_utf8_lossy(&response.stderr);
                    let last = stderr.lines().next_back().unwrap_or("");
                    failure = Some(format!(
                        "the worker exited before its readiness document: exit {}, \
                         stderr {last}",
                        response.exit
                    ));
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    failure = Some(format!(
                        "the worker's liveness could not be observed: {}",
                        error.message()
                    ));
                    break;
                }
            }
            if readiness.exists() {
                bytes = Some(std::fs::read(&readiness));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if let Some(detail) = failure {
            return Err(discard_start(child, &readiness, detail));
        }
        let bytes = match bytes {
            Some(Ok(bytes)) => bytes,
            Some(Err(error)) => {
                return Err(discard_start(
                    child,
                    &readiness,
                    format!("the readiness document could not be read: {error}"),
                ));
            }
            None => {
                return Err(discard_start(
                    child,
                    &readiness,
                    String::from("the readiness document did not appear within the bounded poll"),
                ));
            }
        };
        let readiness_parse = match readiness_document(&bytes) {
            Ok(readiness) => readiness,
            Err(error) => {
                let detail = error.to_string();
                return Err(discard_start(child, &readiness, detail));
            }
        };
        let fingerprints = readiness_parse.fingerprints;
        if fingerprints.toolchain != fingerprint {
            return Err(discard_start(
                child,
                &readiness,
                format!(
                    "the worker advertises {} but the decision named {fingerprint}",
                    fingerprints.toolchain
                ),
            ));
        }
        let agent = WorkerAgent::from_fingerprints(fingerprints);
        self.workers.push(PoolWorker {
            serial,
            fingerprint: String::from(fingerprint),
            readiness,
            child,
            agent,
            listen: readiness_parse.listen,
        });
        self.next_serial += 1;
        Ok(())
    }

    /// Retires `count` NEWEST serving workers of `fingerprint` (the
    /// floor keeps the oldest, longest-serving workers) — the process
    /// group dies and the process is reaped.
    fn retire(&mut self, fingerprint: &str, count: u64) -> RemoteResult<()> {
        let count = usize::try_from(count).map_err(|_| RemoteError::PoolRetire {
            detail: format!("the decision retires an uncountable worker count: {count}"),
        })?;
        let serving: Vec<(bool, u64)> = self
            .workers
            .iter()
            .map(|worker| (worker.fingerprint == fingerprint, worker.serial))
            .collect();
        let Some(victims) = retirement_victims(&serving, count) else {
            return Err(RemoteError::PoolRetire {
                detail: format!(
                    "the decision retires {count} workers of {fingerprint} but the pool \
                     holds fewer — the pool state moved under the decision"
                ),
            });
        };
        let mut retired = Vec::new();
        let mut kept = Vec::new();
        for worker in std::mem::take(&mut self.workers) {
            if victims.contains(&worker.serial) {
                retired.push(worker);
            } else {
                kept.push(worker);
            }
        }
        self.workers = kept;
        reap_workers(retired)
    }
}

impl Drop for PoolManager {
    fn drop(&mut self) {
        // The leak contract does not depend on callers remembering to
        // drain: dropping the manager reaps every worker it started
        // (best effort — a broken contract was already reported by
        // `retire`/`drain`).
        let _ = reap_workers(std::mem::take(&mut self.workers));
    }
}

/// Terminates and reaps the given workers (the leak contract): the
/// process group dies (the HM-56 discipline), the process is reaped and
/// the readiness document is removed. Every worker is attempted; the
/// first failure is the typed `HBR-1923` refusal.
fn reap_workers(workers: Vec<PoolWorker>) -> RemoteResult<()> {
    let mut first_error = None;
    for PoolWorker {
        serial,
        readiness,
        child,
        ..
    } in workers
    {
        if let Err(error) = hbr_exec::kill_process_group(child.pid()) {
            first_error.get_or_insert(RemoteError::PoolRetire {
                detail: format!(
                    "worker serial {serial} could not be terminated: {}",
                    error.message()
                ),
            });
            let _ = std::fs::remove_file(&readiness);
            continue;
        }
        if let Err(error) = child.wait() {
            first_error.get_or_insert(RemoteError::PoolRetire {
                detail: format!(
                    "worker serial {serial} could not be reaped: {}",
                    error.message()
                ),
            });
        }
        let _ = std::fs::remove_file(&readiness);
    }
    first_error.map_or(Ok(()), Err)
}

/// Clears a stale readiness document before a worker claims its serial
/// path (`NotFound` is the honest clean case). A path that cannot be
/// removed — a directory occupying it, an unwritable state dir — is the
/// typed `HBR-1922` refusal: the pool never proceeds over an untrusted
/// document.
fn clear_stale_readiness(readiness: &Path) -> RemoteResult<()> {
    match std::fs::remove_file(readiness) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(RemoteError::PoolStart {
            detail: format!(
                "a stale readiness document {} cannot be cleared: {error}",
                readiness.display()
            ),
        }),
    }
}

/// Kills a half-started worker and removes its readiness document: no
/// half-started process is left behind (the start refusal's leak half).
fn discard_start(child: hbr_exec::StreamingChild, readiness: &Path, detail: String) -> RemoteError {
    let _ = hbr_exec::kill_process_group(child.pid());
    let _ = child.wait();
    let _ = std::fs::remove_file(readiness);
    RemoteError::PoolStart { detail }
}

/// The retirement selection: the NEWEST `count` serials among the
/// serving workers (`serving` pairs each worker's fingerprint match
/// with its serial); `None` when the decision retires more workers than
/// the pool holds — the pool state moved under the decision. Pure, so
/// the selection shape is unit-testable (T1).
fn retirement_victims(serving: &[(bool, u64)], count: usize) -> Option<Vec<u64>> {
    let mut serials: Vec<u64> = serving
        .iter()
        .filter(|(matches, _)| *matches)
        .map(|(_, serial)| *serial)
        .collect();
    if serials.len() < count {
        return None;
    }
    serials.sort_unstable_by(|first, second| second.cmp(first));
    serials.truncate(count);
    Some(serials)
}

/// The trusted content of one readiness document: the fingerprints the
/// worker advertises and the REAPI endpoint it reported when it bound
/// one.
#[derive(Debug)]
struct Readiness {
    fingerprints: hbr_toolchain::Fingerprints,
    listen: Option<SocketAddr>,
}

/// Parses the worker's readiness document into the fingerprints it
/// advertises and its optional served endpoint — fail-closed exactly
/// like the enrollment replay path
/// ([`crate::worker_serve::enroll_from_record`]): the schema stamp must
/// be the startup one, the property names must be exactly the two
/// advertisement wire constants, the toolchain fingerprint is required
/// and non-empty, the SDK fingerprint is optional and a present `listen`
/// field must be a real `ip:port`.
fn readiness_document(bytes: &[u8]) -> RemoteResult<Readiness> {
    let untrusted = || RemoteError::PoolStart {
        detail: String::from("the readiness document is not a trustworthy advertisement"),
    };
    let document: Value = serde_json::from_slice(bytes).map_err(|_| untrusted())?;
    if document.get("schema").and_then(Value::as_str) != Some(STARTUP_SCHEMA) {
        return Err(untrusted());
    }
    let properties = document
        .get("properties")
        .and_then(Value::as_array)
        .ok_or_else(untrusted)?;
    let mut toolchain = None;
    let mut sdk = None;
    for property in properties {
        let name = property.get("name").and_then(Value::as_str);
        let value = property.get("value").and_then(Value::as_str);
        let (Some(name), Some(value)) = (name, value) else {
            return Err(untrusted());
        };
        match name {
            PROPERTY_TOOLCHAIN_FINGERPRINT => {
                if toolchain.replace(value.to_owned()).is_some() {
                    return Err(untrusted());
                }
            }
            PROPERTY_SDK_FINGERPRINT => {
                if sdk.replace(value.to_owned()).is_some() {
                    return Err(untrusted());
                }
            }
            _ => return Err(untrusted()),
        }
    }
    let toolchain =
        toolchain
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RemoteError::PoolStart {
                detail: String::from("the readiness document carries no toolchain fingerprint"),
            })?;
    let listen = match document.get("listen") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .and_then(|raw| raw.parse::<SocketAddr>().ok())
                .ok_or_else(untrusted)?,
        ),
    };
    Ok(Readiness {
        fingerprints: hbr_toolchain::Fingerprints { toolchain, sdk },
        listen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T1 (pure logic): the retirement selection prefers the newest
    /// serials, refuses to retire more workers than the pool holds, and
    /// a zero count retires nothing.
    #[test]
    fn the_retirement_selects_the_newest_serials() {
        let serving = [(true, 1), (true, 2), (true, 3), (false, 4)];
        assert_eq!(
            retirement_victims(&serving, 2),
            Some(vec![3, 2]),
            "the newest two of the matching fingerprint retire first"
        );
        assert_eq!(
            retirement_victims(&serving, 4),
            None,
            "the foreign fingerprint does not count toward the pool"
        );
        assert_eq!(
            retirement_victims(&serving, 1),
            Some(vec![3]),
            "one retirement takes the newest serving worker"
        );
        assert_eq!(
            retirement_victims(&serving, 0),
            Some(Vec::new()),
            "a zero count retires nothing"
        );
        assert_eq!(
            retirement_victims(&[], 1),
            None,
            "an empty pool refuses any retirement"
        );
    }

    /// T1: a stale readiness document is cleared before the worker
    /// claims its serial path — a missing path is clean, an existing
    /// file is removed, and a directory occupying the path refuses the
    /// typed `HBR-1922`.
    #[test]
    fn a_stale_readiness_document_is_cleared_or_refused() {
        let dir = tempfile::tempdir().expect("tempdir created");
        let missing = dir.path().join("missing.json");
        clear_stale_readiness(&missing).expect("a missing document is already clean");

        let stale = dir.path().join("worker-1-readiness.json");
        std::fs::write(&stale, b"stale").expect("stale document written");
        clear_stale_readiness(&stale).expect("an existing document is removed");
        assert!(!stale.exists(), "the stale document is gone");

        let blocking = dir.path().join("worker-2-readiness.json");
        std::fs::create_dir(&blocking).expect("blocking dir created");
        let error = clear_stale_readiness(&blocking).expect_err("a directory refuses");
        assert_eq!(
            error.diagnostic().code().raw(),
            1922,
            "the refusal is the typed pool-start diagnostic: {error}"
        );
    }

    /// T1 (pure logic): the readiness parse is fail-closed exactly like
    /// the enrollment replay path — the exact schema stamp, only the two
    /// wire property names, a required non-empty toolchain fingerprint,
    /// the SDK optional, and a present `listen` field must be a real
    /// `ip:port` (a served endpoint the pool can reach) while an absent
    /// one stays `None`.
    #[test]
    fn the_readiness_parse_is_fail_closed() {
        let document = |properties: Value| serde_json::json!({ "schema": STARTUP_SCHEMA, "properties": properties });
        let both = document(serde_json::json!([
            { "name": PROPERTY_SDK_FINGERPRINT, "value": "sdk-digest" },
            { "name": PROPERTY_TOOLCHAIN_FINGERPRINT, "value": "tc-digest" },
        ]));
        let parsed = readiness_document(&serde_json::to_vec(&both).expect("serializes"))
            .expect("a trustworthy advertisement parses");
        assert_eq!(parsed.fingerprints.toolchain, "tc-digest");
        assert_eq!(parsed.fingerprints.sdk.as_deref(), Some("sdk-digest"));
        assert!(
            parsed.listen.is_none(),
            "a document without a served endpoint parses with no listen address"
        );
        let mut served = both.clone();
        served["listen"] = serde_json::json!("127.0.0.1:50051");
        let parsed = readiness_document(&serde_json::to_vec(&served).expect("serializes"))
            .expect("a served advertisement parses");
        assert_eq!(
            parsed.listen,
            Some("127.0.0.1:50051".parse().expect("parsed")),
            "the served endpoint rides the readiness document"
        );
        let mut broken_listen = both.clone();
        broken_listen["listen"] = serde_json::json!("not-an-address");
        let error = readiness_document(&serde_json::to_vec(&broken_listen).expect("serializes"))
            .expect_err("a malformed listen address refuses");
        assert_eq!(
            error.diagnostic().code().raw(),
            1922,
            "the refusal is the typed pool-start diagnostic: {error}"
        );

        for (label, broken) in [
            (
                "a wrong schema stamp",
                serde_json::json!({
                    "schema": "something-else-v9", "properties": []
                }),
            ),
            (
                "no properties list",
                serde_json::json!({ "schema": STARTUP_SCHEMA }),
            ),
            (
                "a stranger property name",
                document(serde_json::json!([
                    { "name": "os.family", "value": "darwin" },
                ])),
            ),
            (
                "no toolchain fingerprint",
                document(serde_json::json!([
                    { "name": PROPERTY_SDK_FINGERPRINT, "value": "sdk-digest" },
                ])),
            ),
            (
                "an empty toolchain fingerprint",
                document(serde_json::json!([
                    { "name": PROPERTY_TOOLCHAIN_FINGERPRINT, "value": "" },
                ])),
            ),
            (
                "a property missing its value",
                document(serde_json::json!([
                    { "name": PROPERTY_TOOLCHAIN_FINGERPRINT },
                ])),
            ),
        ] {
            let rendered = serde_json::to_vec(&broken).expect("serializes");
            let error = readiness_document(&rendered)
                .expect_err(&format!("a broken advertisement refuses: {label}"));
            assert_eq!(
                error.diagnostic().code().raw(),
                1922,
                "the refusal is the typed pool-start diagnostic: {error}"
            );
        }
    }
}
