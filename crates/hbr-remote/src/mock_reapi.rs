//! The pin's in-process reference server for the `gRPC` lane (`HM-97` scope:
//! "In-process mock `REAPI` server for T2"; the [`crate::mock_cas`]
//! precedent): a REAL tonic server — real HTTP/2 transport, real `gRPC`
//! framing, real zstd compressed blobs — speaking the documented server
//! half of the cache services the scope names: `Capabilities`
//! (`GetCapabilities`), `ContentAddressableStorage` (`FindMissingBlobs`,
//! `BatchUpdateBlobs`, `BatchReadBlobs`) and `ByteStream` (Read). The
//! `ActionCache` verbs join with slice c.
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
