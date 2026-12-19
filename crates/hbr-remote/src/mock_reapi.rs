//! The pin's in-process reference server for the `gRPC` lane (`HM-97` scope:
//! "In-process mock `REAPI` server for T2"; the [`crate::mock_cas`]
//! precedent): a REAL tonic server — real HTTP/2 transport, real `gRPC`
//! framing, real zstd compressed blobs — speaking the documented server
//! half of the cache services the scope names: `Capabilities`
//! (`GetCapabilities`), `ContentAddressableStorage` (`FindMissingBlobs`,
//! `BatchUpdateBlobs`, `BatchReadBlobs`) and `ByteStream` (Read). The
//! `ActionCache` verbs joined with slice c and the `Execution` service
//! (the fake REAPI executor: seeded plans, the advertised worker pool
//! and the worker-selection recording) joined with HM-99.
//!
//! The client/server glue is hand-written against tonic's public API (see
//! [`crate::grpc`] for why the generated glue cannot ship here), following
//! the generated shape exactly: one [`tonic::codegen::Service`] impl per
//! proto service routing the full method paths, [`tonic::server::Grpc`]
//! with the prost codec for the framing, [`tonic::server::UnaryService`]
//! adapters for the handlers.
//!
//! Fault injections the pins name: a corrupted body under a right digest
//! (A1), a closed listener (A3, the outage) and the digest-function
//! advertisement the A4 live half negotiates against. Every request is
//! journaled (`"{service}/{method} {detail}"`, arrival order).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use prost::Message as _;
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::{Request, Response};
use tonic::codegen::tokio_stream::{Stream, wrappers::TcpListenerStream};
use tonic::server::{NamedService, UnaryService};
use tonic::transport::Server;

use crate::digest::DigestFunction;
use crate::error::RemoteError;
use crate::reapi::build::bazel::remote::execution::v2 as reapi;
use crate::reapi::google::bytestream;
use crate::reapi::google::longrunning;
use crate::reapi::google::longrunning::Operation;
use crate::reapi::google::rpc::Status as RpcStatus;

/// The zstd compressor value the reference server serves
/// (`Compressor.Value.ZSTD`, the vendored proto's enum number).
const COMPRESSOR_ZSTD: i32 = 1;

/// The `gRPC` status codes the server answers with.
const GRPC_OK: i32 = 0;
const GRPC_NOT_FOUND: i32 = 5;

/// The shared server state: the uncompressed blob store (keyed
/// `{hash}-{size}`, the client's own spelling), the corrupted injections,
/// the advertised digest functions and the request journal.
#[derive(Default)]
struct MockState {
    blobs: BTreeMap<String, Vec<u8>>,
    corrupted: BTreeMap<String, Vec<u8>>,
    advertised: Vec<DigestFunction>,
    requests: Vec<String>,
    action_results: BTreeMap<String, Vec<u8>>,
    unavailable_left: std::cell::Cell<u32>,
    stall: std::cell::Cell<Option<(u32, std::time::Duration)>>,
    /// The fake executor's plans, keyed by the action digest hash
    /// (the content identity): the outcome an `Execute` for that action
    /// completes with (HM-99).
    executions: BTreeMap<String, ExecPlan>,
    /// The advertised worker pool (HM-99 A2): when non-empty, an
    /// execution proceeds only on a worker whose advertised fingerprints
    /// match the action's `Command.platform` properties.
    workers: Vec<MockWorker>,
    /// The worker-selection recording: the worker name that executed
    /// each completion, arrival order (the A2 never-selected proof).
    executed_by: Vec<String>,
}

/// The outcome one seeded `Execute` completes with (the fake executor's
/// plan).
enum ExecPlan {
    /// The execution completes: the reported result, the cache flag and
    /// the `ExecuteResponse` status (`None` = success; a
    /// `FAILED_PRECONDITION` status is the worker pool's refusal, A2).
    /// The result is boxed (the `ActionResult` dwarfs the error
    /// variant).
    Completed {
        result: Box<reapi::ActionResult>,
        cached: bool,
        status: Option<RpcStatus>,
    },
    /// The operation itself ends in an error (the
    /// `operation::Result::Error` shape).
    OperationError { code: i32, message: String },
}

/// One advertised worker of the fake pool: the name the selection
/// recording reports and the properties it advertises (the fingerprint
/// spelling the runner writes into the `Command`).
#[derive(Clone, Debug)]
pub struct MockWorker {
    /// The worker name.
    pub name: String,
    /// The advertised properties (`hbr.toolchain-fingerprint`,
    /// `hbr.sdk-fingerprint`).
    pub properties: BTreeMap<String, String>,
}

impl MockState {
    fn journal(&mut self, line: String) {
        self.requests.push(line);
    }

    /// Serves one blob under its digest key: the corrupted injection wins
    /// (A1), then the seeded store, then `None` (the honest miss).
    fn serve(&self, key: &str) -> Option<&Vec<u8>> {
        self.corrupted.get(key).or_else(|| self.blobs.get(key))
    }

    /// Compresses a blob for the wire (one zstd frame per blob, the
    /// compressed-blobs contract).
    fn compress(bytes: &[u8]) -> Vec<u8> {
        zstd::bulk::compress(bytes, 3).unwrap_or_else(|_| bytes.to_vec())
    }
}

/// Spawns the reference server on `127.0.0.1:0` with its own tokio
/// runtime on a dedicated thread; drop shuts it down.
///
/// # Errors
///
/// [`RemoteError::BackendUnreachable`] when the bind, the runtime or the
/// server thread fails (an exhausted sandbox).
pub struct MockReapiServer {
    addr: SocketAddr,
    state: Arc<Mutex<MockState>>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl MockReapiServer {
    ///
    /// # Errors
    ///
    /// [`RemoteError::BackendUnreachable`] when the bind, the runtime or
    /// the server thread fails (an exhausted sandbox).
    pub fn spawn() -> Result<Self, RemoteError> {
        let state = Arc::new(Mutex::new(MockState {
            advertised: vec![DigestFunction::Blake3, DigestFunction::Sha256],
            ..MockState::default()
        }));
        let (addr_tx, addr_rx) = std::sync::mpsc::channel::<SocketAddr>();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let thread_state = Arc::clone(&state);
        let handle = std::thread::Builder::new()
            .name("hbr-remote-mock-reapi".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let Ok(runtime) = runtime else {
                    return;
                };
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await else {
                        return;
                    };
                    let Ok(addr) = listener.local_addr() else {
                        return;
                    };
                    let _ = addr_tx.send(addr);
                    let server = Server::builder()
                        .add_service(CapabilitiesSvc::new(Arc::clone(&thread_state)))
                        .add_service(CasSvc::new(Arc::clone(&thread_state)))
                        .add_service(ByteStreamSvc::new(Arc::clone(&thread_state)))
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
                detail: format!("spawn reference server thread: {source}"),
            })?;
        let addr = addr_rx
            .recv()
            .map_err(|_| RemoteError::BackendUnreachable {
                detail: "the reference server did not report its address".to_owned(),
            })?;
        Ok(Self {
            addr,
            state,
            shutdown: Some(shutdown_tx),
            handle: Some(handle),
        })
    }

    /// The address the client connects to (a fresh ephemeral port per
    /// instance; never keyed anywhere — it dies with the test).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The stored blob under one digest hash (the pin suite decodes the
    /// uploaded command blob to assert the platform properties ride the
    /// Command).
    #[must_use]
    pub fn stored_blob(&self, hash_hex: &str) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .blobs
            .iter()
            .find(|(key, _)| key.starts_with(&format!("{hash_hex}-")))
            .map(|(_, bytes)| bytes.clone())
    }

    /// Seeds one uncompressed blob under its digest key.
    pub fn put_blob(&self, hash_hex: &str, bytes: &[u8]) {
        let key = format!("{hash_hex}-{}", bytes.len());
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .blobs
            .insert(key, bytes.to_vec());
    }

    /// The A1 fault injection: the server serves `poisoned` (wrong bytes)
    /// for the digest key the client will request, instead of the stored
    /// blob. The local store is untouched — only the response lies.
    pub fn serve_corrupted(&self, hash_hex: &str, size: u64, poisoned: Vec<u8>) {
        let key = format!("{hash_hex}-{size}");
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .corrupted
            .insert(key, poisoned);
    }

    /// The A4 live-half knob: the digest functions the `Capabilities`
    /// response advertises (the negotiation reads exactly this list).
    pub fn advertise_digest_functions(&self, functions: &[DigestFunction]) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .advertised = functions.to_vec();
    }

    /// The slice-c fault injection: the next `count` requests are
    /// answered UNAVAILABLE (the retry policy's target).
    pub fn unavailable_next(&self, count: u32) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unavailable_left
            .set(count);
    }

    /// The slice-c fault injection: the next `count` requests stall for
    /// `delay` before answering (the deadline policy's target).
    pub fn stall_next(&self, count: u32, delay: std::time::Duration) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stall
            .set(Some((count, delay)));
    }

    /// The A3 fault injection: shuts the server down (the connect is
    /// refused from now on).
    pub fn refuse_connections(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    /// Seeds the fake executor's plan for one action digest hash: the
    /// `Execute` for that action completes with `result` (and the
    /// `cached_result` wire flag `cached`).
    pub fn seed_execution(&self, action_hash: &str, result: reapi::ActionResult, cached: bool) {
        let key = action_hash.to_owned();
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executions
            .insert(
                key,
                ExecPlan::Completed {
                    result: Box::new(result),
                    cached,
                    status: None,
                },
            );
    }

    /// Seeds a completed-with-status failure for one action digest hash:
    /// the execution ends without a result, carrying the named rpc code
    /// and message (the runner's fallback trigger, A3).
    pub fn fail_execution(&self, action_hash: &str, code: i32, message: &str) {
        let key = action_hash.to_owned();
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executions
            .insert(
                key,
                ExecPlan::Completed {
                    result: Box::new(reapi::ActionResult::default()),
                    cached: false,
                    status: Some(rpc_status(code, message)),
                },
            );
    }

    /// Seeds an operation-error completion for one action digest hash:
    /// the operation itself ends in the named error (the
    /// `operation::Result::Error` shape).
    pub fn error_operation(&self, action_hash: &str, code: i32, message: &str) {
        let key = action_hash.to_owned();
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executions
            .insert(
                key,
                ExecPlan::OperationError {
                    code,
                    message: message.to_owned(),
                },
            );
    }

    /// Adds one worker to the advertised pool (HM-99 A2): when the pool
    /// is non-empty, an execution proceeds only on a worker whose
    /// advertised properties match the action's `Command.platform`
    /// fingerprints.
    pub fn add_worker(&self, name: &str, properties: BTreeMap<String, String>) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .workers
            .push(MockWorker {
                name: name.to_owned(),
                properties,
            });
    }

    /// The worker-selection recording (the A2 never-selected proof): the
    /// worker name that executed each completion, arrival order.
    #[must_use]
    pub fn executed_by(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .executed_by
            .clone()
    }

    /// The request journal (`"{service}/{method} {detail}"` lines,
    /// arrival order) the lookup-order and honest-miss assertions read.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .requests
            .clone()
    }
}

impl Drop for MockReapiServer {
    fn drop(&mut self) {
        self.refuse_connections();
    }
}

/// The `Capabilities` service glue (one unary route).
#[derive(Clone)]
struct CapabilitiesSvc {
    state: Arc<Mutex<MockState>>,
}

impl CapabilitiesSvc {
    fn new(state: Arc<Mutex<MockState>>) -> Self {
        Self { state }
    }
}

impl NamedService for CapabilitiesSvc {
    const NAME: &'static str = "build.bazel.remote.execution.v2.Capabilities";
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
            "/build.bazel.remote.execution.v2.Capabilities/GetCapabilities" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |_request: tonic::Request<reapi::GetCapabilitiesRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let advertised = {
                                let mut guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.journal("Capabilities/GetCapabilities".to_owned());
                                guard.advertised.clone()
                            };
                            let response = reapi::ServerCapabilities {
                                cache_capabilities: Some(reapi::CacheCapabilities {
                                    digest_functions: advertised
                                        .iter()
                                        .map(|function| function.reapi_value())
                                        .collect(),
                                    max_batch_total_size_bytes: 1_048_576,
                                    supported_compressors: vec![COMPRESSOR_ZSTD],
                                    supported_batch_update_compressors: vec![COMPRESSOR_ZSTD],
                                    ..reapi::CacheCapabilities::default()
                                }),
                                ..reapi::ServerCapabilities::default()
                            };
                            Ok(tonic::Response::new(response))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `ContentAddressableStorage` service glue (three unary routes).
#[derive(Clone)]
struct CasSvc {
    state: Arc<Mutex<MockState>>,
}

impl CasSvc {
    fn new(state: Arc<Mutex<MockState>>) -> Self {
        Self { state }
    }
}

impl NamedService for CasSvc {
    const NAME: &'static str = "build.bazel.remote.execution.v2.ContentAddressableStorage";
}

impl tonic::codegen::Service<Request<Body>> for CasSvc {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> Poll {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match req.uri().path() {
            "/build.bazel.remote.execution.v2.ContentAddressableStorage/FindMissingBlobs" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::FindMissingBlobsRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!(
                                "ContentAddressableStorage/FindMissingBlobs {}",
                                inner.blob_digests.len()
                            ));
                            gate(&guard)?;
                            let missing = inner
                                .blob_digests
                                .iter()
                                .filter(|digest| {
                                    guard
                                        .serve(&format!("{}-{}", digest.hash, digest.size_bytes))
                                        .is_none()
                                })
                                .cloned()
                                .collect();
                            Ok(tonic::Response::new(reapi::FindMissingBlobsResponse {
                                missing_blob_digests: missing,
                            }))
                        }
                    },
                )
            }
            "/build.bazel.remote.execution.v2.ContentAddressableStorage/BatchUpdateBlobs" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::BatchUpdateBlobsRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!(
                                "ContentAddressableStorage/BatchUpdateBlobs {}",
                                inner.requests.len()
                            ));
                            gate(&guard)?;
                            let mut responses = Vec::with_capacity(inner.requests.len());
                            for entry in inner.requests {
                                let Some(digest) = entry.digest else {
                                    responses.push(batch_update_status(
                                        GRPC_NOT_FOUND,
                                        "the entry names no digest",
                                    ));
                                    continue;
                                };
                                let Ok(expected) = usize::try_from(digest.size_bytes) else {
                                    responses.push(batch_update_status(
                                        GRPC_NOT_FOUND,
                                        "the digest size overflows this server",
                                    ));
                                    continue;
                                };
                                let Ok(bytes) =
                                    decode_wire(&entry.data, entry.compressor, expected)
                                else {
                                    responses.push(batch_update_status(
                                        GRPC_NOT_FOUND,
                                        "the body does not decompress to its digest size",
                                    ));
                                    continue;
                                };
                                guard.blobs.insert(
                                    format!("{}-{}", digest.hash, digest.size_bytes),
                                    bytes,
                                );
                                responses.push(batch_update_status(GRPC_OK, ""));
                            }
                            Ok(tonic::Response::new(reapi::BatchUpdateBlobsResponse {
                                responses,
                            }))
                        }
                    },
                )
            }
            "/build.bazel.remote.execution.v2.ContentAddressableStorage/BatchReadBlobs" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::BatchReadBlobsRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!(
                                "ContentAddressableStorage/BatchReadBlobs {}",
                                inner.digests.len()
                            ));
                            gate(&guard)?;
                            let mut responses = Vec::with_capacity(inner.digests.len());
                            for digest in inner.digests {
                                let key = format!("{}-{}", digest.hash, digest.size_bytes);
                                let Some(bytes) = guard.serve(&key).cloned() else {
                                    responses.push(batch_read_status(
                                        &digest,
                                        GRPC_NOT_FOUND,
                                        "not found",
                                    ));
                                    continue;
                                };
                                responses.push(reapi::batch_read_blobs_response::Response {
                                    digest: Some(digest),
                                    data: MockState::compress(&bytes),
                                    status: Some(rpc_status(GRPC_OK, "")),
                                    compressor: COMPRESSOR_ZSTD,
                                });
                            }
                            Ok(tonic::Response::new(reapi::BatchReadBlobsResponse {
                                responses,
                            }))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The shared fault gate: UNAVAILABLE for the counted next requests, a
/// stall for the configured ones. Every handler runs it first.
fn gate(state: &MockState) -> Result<(), Status> {
    let left = state.unavailable_left.get();
    if left > 0 {
        state.unavailable_left.set(left - 1);
        return Err(Status::unavailable("the fault injection is firing"));
    }
    if let Some((count, delay)) = state.stall.get().filter(|(count, _)| *count > 0) {
        state.stall.set(Some((count - 1, delay)));
        std::thread::sleep(delay);
    }
    Ok(())
}

/// The `ActionCache` service glue (two unary routes; slice c).
#[derive(Clone)]
struct ActionCacheSvc {
    state: Arc<Mutex<MockState>>,
}

impl ActionCacheSvc {
    fn new(state: Arc<Mutex<MockState>>) -> Self {
        Self { state }
    }
}

impl NamedService for ActionCacheSvc {
    const NAME: &'static str = "build.bazel.remote.execution.v2.ActionCache";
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
            "/build.bazel.remote.execution.v2.ActionCache/GetActionResult" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::GetActionResultRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let key = inner
                                .action_digest
                                .as_ref()
                                .map_or(String::new(), |digest| {
                                    format!("{}-{}", digest.hash, digest.size_bytes)
                                });
                            guard.journal(format!("ActionCache/GetActionResult {key}"));
                            gate(&guard)?;
                            let bytes =
                                guard.action_results.get(&key).cloned().ok_or_else(|| {
                                    Status::not_found(format!("no action result {key}"))
                                })?;
                            let result = reapi::ActionResult::decode(bytes.as_slice())
                                .map_err(|_| Status::internal("the stored result is corrupt"))?;
                            Ok(tonic::Response::new(result))
                        }
                    },
                )
            }
            "/build.bazel.remote.execution.v2.ActionCache/UpdateActionResult" => {
                let state = Arc::clone(&self.state);
                unary_route(
                    req,
                    move |request: tonic::Request<reapi::UpdateActionResultRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let key = inner
                                .action_digest
                                .as_ref()
                                .map_or(String::new(), |digest| {
                                    format!("{}-{}", digest.hash, digest.size_bytes)
                                });
                            guard.journal(format!("ActionCache/UpdateActionResult {key}"));
                            gate(&guard)?;
                            let digest = inner
                                .action_digest
                                .ok_or_else(|| Status::invalid_argument("no digest"))?;
                            let result = inner
                                .action_result
                                .ok_or_else(|| Status::invalid_argument("no result"))?;
                            let mut bytes = Vec::new();
                            result
                                .clone()
                                .encode(&mut bytes)
                                .map_err(|_| Status::internal("the result cannot encode"))?;
                            guard
                                .action_results
                                .insert(format!("{}-{}", digest.hash, digest.size_bytes), bytes);
                            Ok(tonic::Response::new(result))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `Execution` service glue (two server-streaming routes; HM-99):
/// the fake REAPI executor. `Execute` resolves the seeded plan for the
/// action digest — worker selection first (A2: a non-empty pool admits
/// only a worker whose advertised fingerprints match the action's
/// `Command.platform` properties, recorded in `executed_by`) — and
/// streams the queued update followed by the completion;
/// `WaitExecution` re-serves the same completion for a named operation.
#[derive(Clone)]
struct ExecutionSvc {
    state: Arc<Mutex<MockState>>,
}

impl ExecutionSvc {
    fn new(state: Arc<Mutex<MockState>>) -> Self {
        Self { state }
    }
}

impl NamedService for ExecutionSvc {
    const NAME: &'static str = "build.bazel.remote.execution.v2.Execution";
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
            "/build.bazel.remote.execution.v2.Execution/Execute" => {
                let state = Arc::clone(&self.state);
                streaming_route(
                    req,
                    move |request: tonic::Request<reapi::ExecuteRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let key = inner
                                .action_digest
                                .as_ref()
                                .map_or(String::new(), |digest| {
                                    format!("{}-{}", digest.hash, digest.size_bytes)
                                });
                            let lookup = inner
                                .action_digest
                                .as_ref()
                                .map_or(String::new(), |digest| digest.hash.clone());
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!("Execution/Execute {key}"));
                            gate(&guard)?;
                            let ops = execution_operations(&mut guard, &lookup)?;
                            Ok(tonic::Response::new(ExecStream {
                                ops: std::collections::VecDeque::from(ops),
                            }))
                        }
                    },
                )
            }
            "/build.bazel.remote.execution.v2.Execution/WaitExecution" => {
                let state = Arc::clone(&self.state);
                streaming_route(
                    req,
                    move |request: tonic::Request<reapi::WaitExecutionRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let name = inner.name;
                            let lookup = name
                                .strip_prefix("operations/")
                                .unwrap_or(&name)
                                .split('-')
                                .next()
                                .unwrap_or(&name)
                                .to_owned();
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!("Execution/WaitExecution {name}"));
                            gate(&guard)?;
                            let ops = execution_operations(&mut guard, &lookup)?;
                            Ok(tonic::Response::new(ExecStream {
                                ops: std::collections::VecDeque::from(ops),
                            }))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// Builds the operation stream one seeded plan completes with: the
/// queued update first, then the done operation (the response Any or the
/// error, per the plan). Worker selection runs before any completion:
/// a non-empty pool admits only a matching worker (A2), and the refusal
/// completes with the `FAILED_PRECONDITION` status the client types.
fn execution_operations(
    state: &mut MockState,
    action_hash: &str,
) -> Result<Vec<Operation>, Status> {
    let plan = state.executions.get(action_hash).ok_or_else(|| {
        Status::internal(format!(
            "the fake executor has no outcome for {action_hash}"
        ))
    })?;
    let name = format!("operations/{action_hash}");
    let metadata = prost_types::Any {
        type_url: "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteOperationMetadata"
            .to_owned(),
        value: {
            let metadata = reapi::ExecuteOperationMetadata {
                stage: reapi::execution_stage::Value::Queued as i32,
                action_digest: Some(reapi::Digest {
                    hash: action_hash.to_owned(),
                    size_bytes: 0,
                }),
                ..reapi::ExecuteOperationMetadata::default()
            };
            let mut bytes = Vec::new();
            metadata
                .encode(&mut bytes)
                .map_err(|_| Status::internal("metadata encode"))?;
            bytes
        },
    };
    let queued = Operation {
        name: name.clone(),
        metadata: Some(metadata),
        done: false,
        result: None,
    };
    // Worker selection (A2): the action's Command fingerprints decide
    // which worker may take it. The pool's default (empty) admits every
    // action; a configured pool refuses the mismatch as the COMPLETION's
    // FAILED_PRECONDITION status — never a stream error, so the client
    // types it (`HBR-1915`) and nothing executes (`executed_by`
    // unchanged).
    let worker = match select_worker(state, action_hash) {
        Err(refusal) => {
            let response = reapi::ExecuteResponse {
                result: None,
                status: Some(refusal),
                ..reapi::ExecuteResponse::default()
            };
            let any = prost_types::Any {
                type_url: "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteResponse"
                    .to_owned(),
                value: {
                    let mut bytes = Vec::new();
                    response
                        .encode(&mut bytes)
                        .map_err(|_| Status::internal("the refusal does not encode"))?;
                    bytes
                },
            };
            let completed = Operation {
                name,
                metadata: None,
                done: true,
                result: Some(longrunning::operation::Result::Response(any)),
            };
            return Ok(vec![queued, completed]);
        }
        Ok(worker) => worker,
    };
    let completed = match plan {
        ExecPlan::OperationError { code, message } => Operation {
            name,
            metadata: None,
            done: true,
            result: Some(longrunning::operation::Result::Error(rpc_status(
                *code, message,
            ))),
        },
        ExecPlan::Completed {
            result,
            cached,
            status,
        } => {
            if let Some(worker) = worker {
                state.executed_by.push(worker);
            }
            // The documented failed-execution shape: a completion with a
            // status carries NO result (the runner's refusal rides the
            // status alone).
            let response = reapi::ExecuteResponse {
                result: if status.is_none() {
                    Some(*result.clone())
                } else {
                    None
                },
                cached_result: *cached,
                status: status.clone(),
                ..reapi::ExecuteResponse::default()
            };
            let any = prost_types::Any {
                type_url: "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteResponse"
                    .to_owned(),
                value: {
                    let mut bytes = Vec::new();
                    response
                        .encode(&mut bytes)
                        .map_err(|_| Status::internal("the completion does not encode"))?;
                    bytes
                },
            };
            Operation {
                name,
                metadata: None,
                done: true,
                result: Some(longrunning::operation::Result::Response(any)),
            }
        }
    };
    Ok(vec![queued, completed])
}

/// Resolves the worker the action may run on (A2): decodes the action's
/// `Command` from the store (the action blob, then the command blob) and
/// matches its fingerprint properties against the advertised pool. An
/// empty pool is the permissive default; a mismatch completes with the
/// `FAILED_PRECONDITION` status and NOTHING executes (`executed_by`
/// unchanged).
fn select_worker(state: &MockState, action_hash: &str) -> Result<Option<String>, RpcStatus> {
    if state.workers.is_empty() {
        return Ok(None);
    }
    let action_key_prefix = format!("{action_hash}-");
    let action_blob = state
        .blobs
        .iter()
        .find(|(key, _)| key.starts_with(&action_key_prefix))
        .map(|(_, bytes)| bytes.clone())
        .ok_or_else(|| {
            rpc_status(
                i32::from(tonic::Code::FailedPrecondition),
                &format!("the action blob {action_hash} was never uploaded"),
            )
        })?;
    let action = reapi::Action::decode(action_blob.as_slice()).map_err(|_| {
        rpc_status(
            i32::from(tonic::Code::Internal),
            "the action blob does not decode",
        )
    })?;
    let command_digest = action.command_digest.as_ref().ok_or_else(|| {
        rpc_status(
            i32::from(tonic::Code::Internal),
            "the action names no command",
        )
    })?;
    let command_key = format!("{}-{}", command_digest.hash, command_digest.size_bytes);
    let command_blob = state.blobs.get(&command_key).cloned().ok_or_else(|| {
        rpc_status(
            i32::from(tonic::Code::FailedPrecondition),
            "the command blob was never uploaded",
        )
    })?;
    let command = reapi::Command::decode(command_blob.as_slice()).map_err(|_| {
        rpc_status(
            i32::from(tonic::Code::Internal),
            "the command blob does not decode",
        )
    })?;
    let required = command
        .platform
        .as_ref()
        .map(|platform| platform.properties.clone())
        .unwrap_or_default();
    let required: Vec<(&str, &str)> = required
        .iter()
        .map(|property| (property.name.as_str(), property.value.as_str()))
        .collect();
    // The first worker advertising every fingerprint property the
    // command names (the SDK property rides only when the command
    // carries it).
    let matched = state.workers.iter().find(|worker| {
        required.iter().all(|(name, value)| {
            worker
                .properties
                .get(*name)
                .is_some_and(|advertised| advertised == value)
        })
    });
    if let Some(worker) = matched {
        Ok(Some(worker.name.clone()))
    } else {
        let detail = required
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join(", ");
        Err(rpc_status(
            i32::from(tonic::Code::FailedPrecondition),
            &format!("no worker advertises the fingerprints the action requires: {detail}"),
        ))
    }
}

/// The Execute/WaitExecution response stream: the precomputed operations
/// in arrival order, then end-of-stream.
struct ExecStream {
    ops: std::collections::VecDeque<Operation>,
}

impl Stream for ExecStream {
    type Item = Result<Operation, Status>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.ops.pop_front() {
            Some(operation) => std::task::Poll::Ready(Some(Ok(operation))),
            None => std::task::Poll::Ready(None),
        }
    }
}

/// The `ByteStream` service glue (one server-streaming route: Read).
#[derive(Clone)]
struct ByteStreamSvc {
    state: Arc<Mutex<MockState>>,
}

impl ByteStreamSvc {
    fn new(state: Arc<Mutex<MockState>>) -> Self {
        Self { state }
    }
}

impl NamedService for ByteStreamSvc {
    const NAME: &'static str = "google.bytestream.ByteStream";
}

impl tonic::codegen::Service<Request<Body>> for ByteStreamSvc {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> Poll {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match req.uri().path() {
            "/google.bytestream.ByteStream/Read" => {
                let state = Arc::clone(&self.state);
                streaming_route(
                    req,
                    move |request: tonic::Request<bytestream::ReadRequest>| {
                        let state = Arc::clone(&state);
                        async move {
                            let inner = request.into_inner();
                            let resource = inner.resource_name.clone();
                            let (hash, size) =
                                parse_compressed_resource(&resource).ok_or_else(|| {
                                    Status::invalid_argument(format!(
                                        "the resource name is outside the \
                                         compressed-blobs grammar: {resource}"
                                    ))
                                })?;
                            let key = format!("{hash}-{size}");
                            {
                                let mut guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard.journal(format!("ByteStream/Read {resource}"));
                                gate(&guard)?;
                            }
                            let bytes = {
                                let guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard
                                    .serve(&key)
                                    .cloned()
                                    .ok_or_else(|| Status::not_found(format!("no blob {key}")))?
                            };
                            let wire = MockState::compress(&bytes);
                            Ok(tonic::Response::new(ReadResponseStream {
                                data: Some(wire),
                                done: false,
                            }))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// The Read response stream: exactly one frame with the compressed body
/// (the reference server's documented shape), then end-of-stream.
struct ReadResponseStream {
    data: Option<Vec<u8>>,
    done: bool,
}

impl Stream for ReadResponseStream {
    type Item = Result<bytestream::ReadResponse, Status>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.done {
            return std::task::Poll::Ready(None);
        }
        this.done = true;
        let data = this.data.take().unwrap_or_default();
        std::task::Poll::Ready(Some(Ok(bytestream::ReadResponse { data })))
    }
}

/// The future type every service glue returns (the generated shape: an
/// infallible future of the HTTP response).
type GrpcFuture = tonic::codegen::Pin<
    Box<
        dyn tonic::codegen::Future<Output = Result<Response<Body>, std::convert::Infallible>>
            + Send,
    >,
>;

/// The poll alias the three `poll_ready` impls share.
type Poll = std::task::Poll<Result<(), std::convert::Infallible>>;

/// The one-shot unary adapter: wraps a handler closure into the
/// [`UnaryService`] the [`tonic::server::Grpc`] framing drives.
struct OnceUnary<Req, Res, F> {
    handler: Option<F>,
    _marker: std::marker::PhantomData<fn(Req) -> Res>,
}

impl<Req, Res, F> OnceUnary<Req, Res, F> {
    fn new(handler: F) -> Self {
        Self {
            handler: Some(handler),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<Req, Res, F, Fut> UnaryService<Req> for OnceUnary<Req, Res, F>
where
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send + 'static,
{
    type Response = Res;
    type Future = tonic::codegen::Pin<
        Box<dyn std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send>,
    >;

    fn call(&mut self, request: tonic::Request<Req>) -> Self::Future {
        let handler = self.handler.take().expect("the unary handler runs once");
        Box::pin(handler(request))
    }
}

/// Routes one unary exchange: decode the framed request, run the
/// handler, frame the response — the generated glue's exact shape.
fn unary_route<Req, Res, F, Fut>(req: Request<Body>, handler: F) -> GrpcFuture
where
    Req: prost::Message + Default + 'static,
    Res: prost::Message + Default + 'static,
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<Res>, Status>> + Send + 'static,
{
    Box::pin(async move {
        let codec = tonic_prost::ProstCodec::default();
        let mut grpc = tonic::server::Grpc::new(codec);
        let response = grpc.unary(OnceUnary::new(handler), req).await;
        Ok(response)
    })
}

/// The server-streaming route (`ByteStream`.Read): same framing, the
/// handler's response body IS the item stream.
fn streaming_route<Req, R, S, F, Fut>(req: Request<Body>, handler: F) -> GrpcFuture
where
    Req: prost::Message + Default + 'static,
    R: prost::Message + Default + 'static,
    S: Stream<Item = Result<R, Status>> + Send + 'static,
    F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send + 'static,
{
    struct OnceStream<Req, S, F> {
        handler: Option<F>,
        _marker: std::marker::PhantomData<fn(Req) -> S>,
    }
    impl<Req, R, S, F, Fut> tonic::server::ServerStreamingService<Req> for OnceStream<Req, S, F>
    where
        Req: prost::Message + Default + 'static,
        R: prost::Message + Default + 'static,
        S: Stream<Item = Result<R, Status>> + Send + 'static,
        F: FnOnce(tonic::Request<Req>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send + 'static,
    {
        type Response = R;
        type ResponseStream = S;
        type Future = tonic::codegen::Pin<
            Box<dyn std::future::Future<Output = Result<tonic::Response<S>, Status>> + Send>,
        >;

        fn call(&mut self, request: tonic::Request<Req>) -> Self::Future {
            let handler = self.handler.take().expect("the stream handler runs once");
            Box::pin(handler(request))
        }
    }
    Box::pin(async move {
        let codec = tonic_prost::ProstCodec::default();
        let mut grpc = tonic::server::Grpc::new(codec);
        let response = grpc
            .server_streaming(
                OnceStream {
                    handler: Some(handler),
                    _marker: std::marker::PhantomData,
                },
                req,
            )
            .await;
        Ok(response)
    })
}

/// The unknown-path fallback (the generated glue's shape: a `gRPC`
/// UNIMPLEMENTED answer).
fn unimplemented_route() -> GrpcFuture {
    Box::pin(async move {
        let mut response = Response::new(Body::default());
        let headers = response.headers_mut();
        headers.insert(
            tonic::Status::GRPC_STATUS,
            (tonic::Code::Unimplemented as i32).into(),
        );
        headers.insert(
            tonic::codegen::http::header::CONTENT_TYPE,
            tonic::metadata::GRPC_CONTENT_TYPE,
        );
        Ok(response)
    })
}

/// Parses the compressed-blobs resource grammar the client spells:
/// `{instance}/compressed-blobs/{compressor}/{hash}/{size}` (the vendored
/// proto's documented download shape; the instance may be empty).
fn parse_compressed_resource(resource: &str) -> Option<(String, u64)> {
    let rest = resource.strip_prefix('/')?;
    let mut parts = rest.split('/');
    let mut instance_parts = Vec::new();
    for part in parts.by_ref() {
        if part == "compressed-blobs" {
            break;
        }
        instance_parts.push(part);
    }
    parts.next()?; // the compressor ("zstd")
    let hash = parts.next()?.to_owned();
    let size = parts.next()?.parse().ok()?;
    let _ = instance_parts.len(); // the instance name is not keyed here
    Some((hash, size))
}

/// Decodes one wire body per its named compressor and expected size (the
/// server half of the client's decoder).
fn decode_wire(data: &[u8], compressor: i32, expected: usize) -> Result<Vec<u8>, ()> {
    match compressor {
        COMPRESSOR_ZSTD => zstd::bulk::decompress(data, expected).map_err(|_| ()),
        0 if data.len() == expected => Ok(data.to_vec()),
        _ => Err(()),
    }
}

/// Builds a `google.rpc.Status` (the generated vocabulary's rpc module).
fn rpc_status(code: i32, message: &str) -> RpcStatus {
    RpcStatus {
        code,
        message: message.to_owned(),
        ..RpcStatus::default()
    }
}

fn batch_update_status(code: i32, message: &str) -> reapi::batch_update_blobs_response::Response {
    reapi::batch_update_blobs_response::Response {
        digest: None,
        status: Some(rpc_status(code, message)),
    }
}

fn batch_read_status(
    digest: &reapi::Digest,
    code: i32,
    message: &str,
) -> reapi::batch_read_blobs_response::Response {
    reapi::batch_read_blobs_response::Response {
        digest: Some(digest.clone()),
        data: Vec::new(),
        status: Some(rpc_status(code, message)),
        compressor: 0,
    }
}
