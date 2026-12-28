//! The worker's served REAPI endpoint (HM-129 slices i and j): the
//! Scope line names the program — "hobereau-worker implementing the
//! REAPI worker side" — and until slice i the serve mode only
//! advertised readiness and parked. This module is the served half: a
//! real tonic endpoint speaking the verbs a client needs to execute
//! actions on the worker and consult its action cache:
//!
//! - `Capabilities/GetCapabilities` advertises the digest function the
//!   CAS lane the worker fronts negotiated (one vocabulary by
//!   construction — the worker never invents a digest it cannot key);
//! - `ActionCache/GetActionResult` and `ActionCache/UpdateActionResult`
//!   (slice j) forward the REAPI action-cache verbs to the same CAS
//!   lane the worker fronts — the cache capabilities the endpoint
//!   advertises are actually served;
//! - `Execution/Execute` runs the action through the REAL
//!   [`WorkerSandbox`] edge (the fingerprint gate, ephemeral sandbox,
//!   clean environment, declared outputs to the CAS, cleanup on every
//!   exit path) and streams the queued update plus the completed
//!   `google.longrunning.Operation` whose `ExecuteResponse` Any carries
//!   the `ActionResult` — or, for a refusal, the REAPI completion
//!   status (a fingerprint mismatch is `FAILED_PRECONDITION`, the
//!   HM-99 client's typed `WorkerUnavailable`, `HBR-1915`). When
//!   `skip_cache_lookup` is false the lane's `ActionCache` is consulted
//!   first: an honest hit returns the stored result with
//!   `cached_result: true` and creates no sandbox, and a successful
//!   execution is written back unless the request's
//!   `ResultsCachePolicy` forbids it (priority `0`);
//! - `Execution/WaitExecution` re-attaches to a completed operation by
//!   name (the reconnect after a dropped stream).
//!
//! A nonzero command exit is a RESULT (the `ActionResult.exit_code`
//! rides the completion), never a refusal — the REAPI contract. The
//! worker-side failure vocabulary (the `HBR-1916` fingerprint refusal,
//! the `HBR-1918` escape refusal, the `HBR-1913` execution failure)
//! maps onto the documented completion statuses; nothing is silently
//! dropped.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use prost::Message as _;
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::{Request, Response};
use tonic::codegen::tokio_stream::wrappers::TcpListenerStream;
use tonic::server::NamedService;
use tonic::transport::Server;

use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::{RemoteError, RemoteResult};
use crate::reapi::build::bazel::remote::execution::v2 as reapi;
use crate::reapi::google::longrunning;
use crate::reapi::google::longrunning::Operation;
use crate::reapi::google::rpc::Status as RpcStatus;
use crate::rpc_server::{
    GrpcFuture, OperationStream, Poll, streaming_route, unary_route, unimplemented_route,
};
use crate::sandbox::{SandboxExecution, WorkerSandbox};

/// The `Capabilities` service name (the proto package spelling).
const CAPABILITIES_SERVICE: &str = "build.bazel.remote.execution.v2.Capabilities";
/// The `ActionCache` service name (the proto package spelling).
const ACTION_CACHE_SERVICE: &str = "build.bazel.remote.execution.v2.ActionCache";
/// The `Execution` service name (the proto package spelling).
const EXECUTION_SERVICE: &str = "build.bazel.remote.execution.v2.Execution";

/// The `GetCapabilities` method path.
const CAPABILITIES_PATH: &str = "/build.bazel.remote.execution.v2.Capabilities/GetCapabilities";
/// The `GetActionResult` method path.
const GET_ACTION_RESULT_PATH: &str =
    "/build.bazel.remote.execution.v2.ActionCache/GetActionResult";
/// The `UpdateActionResult` method path.
const UPDATE_ACTION_RESULT_PATH: &str =
    "/build.bazel.remote.execution.v2.ActionCache/UpdateActionResult";
/// The `Execute` method path.
const EXECUTE_PATH: &str = "/build.bazel.remote.execution.v2.Execution/Execute";
/// The `WaitExecution` method path.
const WAIT_EXECUTION_PATH: &str = "/build.bazel.remote.execution.v2.Execution/WaitExecution";

/// The `type_url` suffix a completion Any names for an `ExecuteResponse`.
const EXECUTE_RESPONSE_TYPE: &str =
    "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteResponse";
/// The `type_url` suffix the queued update's metadata Any names.
const EXECUTE_METADATA_TYPE: &str =
    "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteOperationMetadata";

/// The running worker endpoint: the bound address, the shutdown signal
/// and the server thread (the [`crate::mock_reapi::MockReapiServer`]
/// shape, for the same reason: the endpoint is a real tonic server on
/// its own thread and its `Drop` stops it).
pub struct WorkerServer {
    addr: SocketAddr,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl WorkerServer {
    /// Binds `listen` (port `0` lets the OS pick an ephemeral port — the
    /// bound address is reported by [`WorkerServer::addr`]) and starts
    /// the REAPI endpoint over `sandbox`. The sandbox's backend
    /// negotiated digest function is the one the endpoint advertises and
    /// executes.
    ///
    /// # Errors
    ///
    /// [`RemoteError::BackendUnreachable`] when the listener cannot
    /// bind, the runtime cannot start, or the server thread cannot
    /// spawn.
    pub fn spawn(listen: SocketAddr, sandbox: Arc<WorkerSandbox>) -> RemoteResult<Self> {
        let function = sandbox.digest_function();
        let state = Arc::new(WorkerState {
            sandbox,
            function,
            operations: Mutex::new(BTreeMap::new()),
        });
        let (addr_tx, addr_rx) = std::sync::mpsc::channel::<SocketAddr>();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let thread_state = Arc::clone(&state);
        let handle = std::thread::Builder::new()
            .name("hbr-remote-worker-server".to_owned())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::bind(listen).await else {
                        return;
                    };
                    let Ok(addr) = listener.local_addr() else {
                        return;
                    };
                    let _ = addr_tx.send(addr);
                    let server = Server::builder()
                        .add_service(CapabilitiesSvc::new(Arc::clone(&thread_state)))
                        .add_service(ActionCacheSvc::new(Arc::clone(&thread_state)))
                        .add_service(ExecutionSvc::new(Arc::clone(&thread_state)))
                        .serve_with_incoming(TcpListenerStream::new(listener));
                    tokio::select! {
                        _ = shutdown_rx => {}
                        result = server => { let _ = result; }
                    }
                });
            })
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("spawn the worker server thread: {source}"),
            })?;
        let addr = addr_rx
            .recv()
            .map_err(|_| RemoteError::BackendUnreachable {
                detail: "the worker server did not report its listen address".to_owned(),
            })?;
        Ok(Self {
            addr,
            shutdown: Some(shutdown_tx),
            handle: Some(handle),
        })
    }

    /// The bound listen address (the startup document reports it).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops the endpoint and reaps its thread. Idempotent; [`Drop`]
    /// calls it automatically.
    pub fn shutdown(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WorkerServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The shared endpoint state: the sandbox every execution rides, the
/// advertised digest function and the completed operations
/// `WaitExecution` re-attaches to (keyed by operation name).
struct WorkerState {
    sandbox: Arc<WorkerSandbox>,
    function: DigestFunction,
    operations: Mutex<BTreeMap<String, Operation>>,
}

/// The `Capabilities` service glue (one unary route:
/// `GetCapabilities`).
#[derive(Clone)]
struct CapabilitiesSvc {
    state: Arc<WorkerState>,
}

impl CapabilitiesSvc {
    fn new(state: Arc<WorkerState>) -> Self {
        Self { state }
    }
}

impl NamedService for CapabilitiesSvc {
    const NAME: &'static str = CAPABILITIES_SERVICE;
}

impl tonic::codegen::Service<Request<Body>> for CapabilitiesSvc {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> Poll {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match req.uri().path() {
            CAPABILITIES_PATH => {
                let function = self.state.function;
                unary_route(
                    req,
                    move |_request: tonic::Request<reapi::GetCapabilitiesRequest>| async move {
                        Ok(tonic::Response::new(capabilities_for(function)))
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `ActionCache` service glue (two unary routes; HM-129 slice j):
/// both verbs forward to the CAS lane the worker fronts, on a blocking
/// task (the lane clients block on their own runtime).
#[derive(Clone)]
struct ActionCacheSvc {
    state: Arc<WorkerState>,
}

impl ActionCacheSvc {
    fn new(state: Arc<WorkerState>) -> Self {
        Self { state }
    }
}

impl NamedService for ActionCacheSvc {
    const NAME: &'static str = ACTION_CACHE_SERVICE;
}

impl tonic::codegen::Service<Request<Body>> for ActionCacheSvc {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> Poll {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match req.uri().path() {
            GET_ACTION_RESULT_PATH => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::GetActionResultRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let wire = request
                                .into_inner()
                                .action_digest
                                .ok_or_else(|| {
                                    Status::invalid_argument(
                                        "the GetActionResult request names no action digest",
                                    )
                                })?;
                            let digest = digest_of_wire(&wire)?;
                            let sandbox = Arc::clone(&state.sandbox);
                            let stored =
                                tokio::task::spawn_blocking(move || sandbox.get_action_result(&digest))
                                    .await
                                    .map_err(|error| {
                                        Status::internal(format!(
                                            "the action-cache lookup task failed: {error}"
                                        ))
                                    })?;
                            match stored {
                                Ok(Some(result)) => Ok(tonic::Response::new(result)),
                                Ok(None) => Err(Status::not_found(format!(
                                    "no action result for {}",
                                    wire.hash
                                ))),
                                Err(error) => Err(refusal_status(&error)),
                            }
                        }
                    },
                )
            }
            UPDATE_ACTION_RESULT_PATH => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::UpdateActionResultRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let wire = inner.action_digest.ok_or_else(|| {
                                Status::invalid_argument(
                                    "the UpdateActionResult request names no action digest",
                                )
                            })?;
                            let digest = digest_of_wire(&wire)?;
                            let result = inner.action_result.ok_or_else(|| {
                                Status::invalid_argument(
                                    "the UpdateActionResult request carries no action result",
                                )
                            })?;
                            let stored = result.clone();
                            let sandbox = Arc::clone(&state.sandbox);
                            let updated = tokio::task::spawn_blocking(move || {
                                sandbox.update_action_result(&digest, &result)
                            })
                            .await
                            .map_err(|error| {
                                Status::internal(format!(
                                    "the action-cache store task failed: {error}"
                                ))
                            })?;
                            match updated {
                                Ok(()) => Ok(tonic::Response::new(stored)),
                                Err(error) => Err(refusal_status(&error)),
                            }
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `Execution` service glue (server-streaming `Execute` and
/// `WaitExecution`).
#[derive(Clone)]
struct ExecutionSvc {
    state: Arc<WorkerState>,
}

impl ExecutionSvc {
    fn new(state: Arc<WorkerState>) -> Self {
        Self { state }
    }
}

impl NamedService for ExecutionSvc {
    const NAME: &'static str = EXECUTION_SERVICE;
}

impl tonic::codegen::Service<Request<Body>> for ExecutionSvc {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> Poll {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match req.uri().path() {
            EXECUTE_PATH => {
                let state = Arc::clone(&self.state);
                streaming_route(
                    req,
                    move |request: tonic::Request<reapi::ExecuteRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let wire = inner.action_digest.ok_or_else(|| {
                                Status::invalid_argument(
                                    "the Execute request names no action digest",
                                )
                            })?;
                            let digest = digest_of_wire(&wire)?;
                            let name = operation_name(&digest);
                            let queued = queued_operation(&name, &wire, state.function);
                            let skip_cache_lookup = inner.skip_cache_lookup;
                            let store_in_cache = store_in_cache(inner.results_cache_policy.as_ref());
                            let sandbox = Arc::clone(&state.sandbox);
                            let task_digest = digest.clone();
                            let outcome = tokio::task::spawn_blocking(move || {
                                sandbox.execute_cached(
                                    &task_digest,
                                    skip_cache_lookup,
                                    store_in_cache,
                                )
                            })
                            .await
                            .map_err(|error| {
                                Status::internal(format!(
                                    "the worker execution task failed: {error}"
                                ))
                            })?;
                            let completed = completion_operation(&name, outcome);
                            {
                                let mut operations = state
                                    .operations
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                let _ = operations.insert(name, completed.clone());
                            }
                            Ok(tonic::Response::new(OperationStream::new(vec![
                                queued, completed,
                            ])))
                        }
                    },
                )
            }
            WAIT_EXECUTION_PATH => {
                let state = Arc::clone(&self.state);
                streaming_route(
                    req,
                    move |request: tonic::Request<reapi::WaitExecutionRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let name = request.into_inner().name;
                            let completed = state
                                .operations
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get(&name)
                                .cloned()
                                .ok_or_else(|| Status::not_found(format!("no operation {name}")))?;
                            Ok(tonic::Response::new(OperationStream::new(vec![completed])))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The capability document: the cache side advertises the CAS lane's
/// digest function (the HM-99 client negotiates from exactly this
/// list) and the execution side advertises enabled execution over the
/// same function.
fn capabilities_for(function: DigestFunction) -> reapi::ServerCapabilities {
    let value = function.reapi_value();
    reapi::ServerCapabilities {
        cache_capabilities: Some(reapi::CacheCapabilities {
            digest_functions: vec![value],
            ..reapi::CacheCapabilities::default()
        }),
        execution_capabilities: Some(reapi::ExecutionCapabilities {
            digest_function: value,
            exec_enabled: true,
            digest_functions: vec![value],
            ..reapi::ExecutionCapabilities::default()
        }),
        ..reapi::ServerCapabilities::default()
    }
}

/// The operation name for one action digest (the `operations/…` spelling
/// the `google.longrunning` convention uses and `WaitExecution` receives
/// back).
fn operation_name(digest: &RemoteDigest) -> String {
    format!("operations/{}", digest.hash)
}

/// Converts one wire digest into the worker's digest vocabulary: a
/// negative size or an empty hash is an invalid request, never a guessed
/// digest.
fn digest_of_wire(wire: &reapi::Digest) -> Result<RemoteDigest, Status> {
    if wire.hash.is_empty() {
        return Err(Status::invalid_argument("the action digest hash is empty"));
    }
    let size = u64::try_from(wire.size_bytes).map_err(|_| {
        Status::invalid_argument(format!(
            "the action digest size {} is negative",
            wire.size_bytes
        ))
    })?;
    Ok(RemoteDigest {
        hash: wire.hash.clone(),
        size,
    })
}

/// The queued update the `Execute` stream opens with: an operation whose
/// metadata names the action digest and the advertised digest function.
fn queued_operation(name: &str, wire: &reapi::Digest, function: DigestFunction) -> Operation {
    let metadata = reapi::ExecuteOperationMetadata {
        stage: reapi::execution_stage::Value::Queued as i32,
        action_digest: Some(wire.clone()),
        digest_function: function.reapi_value(),
        ..reapi::ExecuteOperationMetadata::default()
    };
    let any = prost_types::Any {
        type_url: EXECUTE_METADATA_TYPE.to_owned(),
        value: metadata.encode_to_vec(),
    };
    Operation {
        name: name.to_owned(),
        metadata: Some(any),
        done: false,
        result: None,
    }
}

/// The completed operation: a success carries the `ActionResult` in the
/// `ExecuteResponse` Any (with `cached_result` set on an action-cache
/// hit); a refusal carries the REAPI completion status and NO result
/// (the documented failed-execution shape).
fn completion_operation(name: &str, outcome: RemoteResult<SandboxExecution>) -> Operation {
    let response = match outcome {
        Ok(executed) => reapi::ExecuteResponse {
            result: Some(executed.result),
            cached_result: executed.cached,
            ..reapi::ExecuteResponse::default()
        },
        Err(error) => reapi::ExecuteResponse {
            result: None,
            status: Some(RpcStatus {
                code: i32::from(refusal_code(&error)),
                message: error.to_string(),
                ..RpcStatus::default()
            }),
            ..reapi::ExecuteResponse::default()
        },
    };
    let any = prost_types::Any {
        type_url: EXECUTE_RESPONSE_TYPE.to_owned(),
        value: response.encode_to_vec(),
    };
    Operation {
        name: name.to_owned(),
        metadata: None,
        done: true,
        result: Some(longrunning::operation::Result::Response(any)),
    }
}

/// Whether an `ExecuteRequest` permits storing its result in the
/// `ActionCache` (HM-129 slice j): the REAPI `ResultsCachePolicy`
/// priority `0` forbids caching, an absent policy accepts the server
/// default, every other priority permits it. Pure, so the wire policy
/// is T1-tested.
fn store_in_cache(policy: Option<&reapi::ResultsCachePolicy>) -> bool {
    policy.is_none_or(|policy| policy.priority != 0)
}

/// The `tonic` status class for one worker refusal: a fingerprint
/// mismatch is `FAILED_PRECONDITION` (the HM-99 client types it
/// `WorkerUnavailable`, `HBR-1915`); an action that escapes its sandbox
/// or is malformed is `INVALID_ARGUMENT`; everything else is the
/// worker's own failure (`INTERNAL`). Pure, so the mapping is
/// T1-tested.
fn refusal_code(error: &RemoteError) -> tonic::Code {
    match error {
        RemoteError::WorkerFingerprint { .. } => tonic::Code::FailedPrecondition,
        RemoteError::WorkerSandboxEscape { .. } | RemoteError::ResponseInvalid { .. } => {
            tonic::Code::InvalidArgument
        }
        _ => tonic::Code::Internal,
    }
}

/// The typed status a unary refusal answers with (`ActionCache` verbs):
/// the same class mapping the `Execute` completion rides.
fn refusal_status(error: &RemoteError) -> Status {
    Status::new(refusal_code(error), error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T1 (pure logic): the operation name and queued metadata are
    /// canonical — the name keys the hash, the metadata carries the
    /// action digest and the advertised digest function at the QUEUED
    /// stage.
    #[test]
    fn the_queued_operation_is_canonical() {
        let wire = reapi::Digest {
            hash: String::from("abc123"),
            size_bytes: 42,
        };
        let digest = digest_of_wire(&wire).expect("a valid digest converts");
        assert_eq!(digest.hash, "abc123");
        assert_eq!(digest.size, 42);
        assert_eq!(operation_name(&digest), "operations/abc123");

        let operation = queued_operation("operations/abc123", &wire, DigestFunction::Blake3);
        assert_eq!(operation.name, "operations/abc123");
        assert!(!operation.done, "the queued update is not done");
        assert!(operation.result.is_none());
        let any = operation.metadata.expect("the metadata Any rides");
        assert_eq!(any.type_url, EXECUTE_METADATA_TYPE);
        let metadata = reapi::ExecuteOperationMetadata::decode(any.value.as_slice())
            .expect("the metadata decodes");
        assert_eq!(metadata.stage, reapi::execution_stage::Value::Queued as i32);
        assert_eq!(
            metadata.digest_function,
            DigestFunction::Blake3.reapi_value()
        );
        assert_eq!(metadata.action_digest, Some(wire));
    }

    /// T1 (pure logic): the wire digest conversion refuses an empty
    /// hash and a negative size — a malformed request never reaches the
    /// sandbox.
    #[test]
    fn the_malformed_digest_refuses() {
        assert!(
            digest_of_wire(&reapi::Digest {
                hash: String::new(),
                size_bytes: 1,
            })
            .is_err()
        );
        assert!(
            digest_of_wire(&reapi::Digest {
                hash: String::from("abc"),
                size_bytes: -1,
            })
            .is_err()
        );
        assert!(
            digest_of_wire(&reapi::Digest {
                hash: String::from("abc"),
                size_bytes: 0,
            })
            .is_ok()
        );
    }

    /// T1 (pure logic): the completion status mapping — the fingerprint
    /// refusal is `FAILED_PRECONDITION`, the escape and malformed-action
    /// refusals are `INVALID_ARGUMENT`, the rest is `INTERNAL`.
    #[test]
    fn the_completion_status_maps_each_refusal_class() {
        let fingerprint = RemoteError::WorkerFingerprint {
            detail: String::from("moved"),
        };
        assert_eq!(
            refusal_code(&fingerprint),
            tonic::Code::FailedPrecondition
        );
        let escape = RemoteError::WorkerSandboxEscape {
            detail: String::from("escaped"),
        };
        assert_eq!(refusal_code(&escape), tonic::Code::InvalidArgument);
        let malformed = RemoteError::ResponseInvalid {
            detail: String::from("bad"),
        };
        assert_eq!(refusal_code(&malformed), tonic::Code::InvalidArgument);
        let failed = RemoteError::ExecFailed {
            detail: String::from("missing output"),
        };
        assert_eq!(refusal_code(&failed), tonic::Code::Internal);
        assert_eq!(
            refusal_status(&failed).code(),
            tonic::Code::Internal,
            "the unary refusal status carries the same class"
        );
    }

    /// T1 (pure logic): the completion document — a successful action
    /// result rides the `ExecuteResponse` Any with the `cached_result`
    /// flag it was reported with, and a refusal carries the status with
    /// NO result. The REAPI completion shapes.
    #[test]
    fn the_completion_document_carries_the_typed_outcome() {
        let success = completion_operation(
            "operations/abc",
            Ok(SandboxExecution {
                result: reapi::ActionResult {
                    exit_code: 3,
                    stdout_raw: b"out".to_vec(),
                    ..reapi::ActionResult::default()
                },
                cached: false,
            }),
        );
        assert!(success.done);
        let Some(longrunning::operation::Result::Response(any)) = success.result else {
            panic!("the completion is a response Any");
        };
        assert_eq!(any.type_url, EXECUTE_RESPONSE_TYPE);
        let response =
            reapi::ExecuteResponse::decode(any.value.as_slice()).expect("the response decodes");
        let result = response.result.expect("the action result rides");
        assert_eq!(
            result.exit_code, 3,
            "a nonzero exit is a result, not a refusal"
        );
        assert!(!response.cached_result, "a fresh execution is not a hit");
        assert!(response.status.is_none());

        let cached = completion_operation(
            "operations/ghi",
            Ok(SandboxExecution {
                result: reapi::ActionResult {
                    exit_code: 0,
                    ..reapi::ActionResult::default()
                },
                cached: true,
            }),
        );
        let Some(longrunning::operation::Result::Response(any)) = cached.result else {
            panic!("the completion is a response Any");
        };
        let response =
            reapi::ExecuteResponse::decode(any.value.as_slice()).expect("the response decodes");
        assert!(
            response.cached_result,
            "an action-cache hit sets the wire cached_result flag"
        );

        let refused = completion_operation(
            "operations/def",
            Err(RemoteError::ExecFailed {
                detail: String::from("no output"),
            }),
        );
        let Some(longrunning::operation::Result::Response(any)) = refused.result else {
            panic!("the completion is a response Any");
        };
        let response =
            reapi::ExecuteResponse::decode(any.value.as_slice()).expect("the response decodes");
        assert!(
            response.result.is_none(),
            "a failed execution carries no result"
        );
        assert_eq!(
            response.status.expect("the status rides").code,
            i32::from(tonic::Code::Internal)
        );
    }

    /// T1 (pure logic): the REAPI `ResultsCachePolicy` — an absent
    /// policy accepts the server default (store), priority `0` forbids
    /// caching, and any other priority permits it.
    #[test]
    fn the_results_cache_policy_is_honored() {
        assert!(
            store_in_cache(None),
            "an absent results cache policy takes the server default"
        );
        assert!(
            !store_in_cache(Some(&reapi::ResultsCachePolicy { priority: 0 })),
            "priority 0 forbids caching"
        );
        assert!(
            store_in_cache(Some(&reapi::ResultsCachePolicy { priority: 1 })),
            "a positive priority permits caching"
        );
    }

    /// T1 (pure logic): the capability document advertises the lane's
    /// digest function on both the cache and the execution side, with
    /// execution enabled.
    #[test]
    fn the_capabilities_advertise_the_lane_digest_function() {
        let capabilities = capabilities_for(DigestFunction::Sha256);
        let cache = capabilities.cache_capabilities.expect("cache capabilities");
        assert_eq!(
            cache.digest_functions,
            vec![DigestFunction::Sha256.reapi_value()]
        );
        let execution = capabilities
            .execution_capabilities
            .expect("execution capabilities");
        assert!(execution.exec_enabled);
        assert_eq!(
            execution.digest_function,
            DigestFunction::Sha256.reapi_value()
        );
        assert_eq!(
            execution.digest_functions,
            vec![DigestFunction::Sha256.reapi_value()]
        );
    }
}
