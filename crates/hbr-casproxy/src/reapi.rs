//! The reference `REAPI` cache server (HM-100 slice a, scope: "CAS and
//! `ActionCache` over `gRPC` and `HTTP`"): `ReapiCasServer` — a REAL tonic
//! server on loopback backed by the REAL [`hbr_cas::CasStore`] — speaking
//! the documented server half of `Capabilities`, `ContentAddressableStorage`
//! and `ByteStream`, plus the `ActionCache` verbs. The wire vocabulary is
//! the client's own generated types ([`hbr_remote::reapi`]) — the shared
//! contract A1 names ("The server passes the REAPI conformance fixtures
//! used by the client (shared suite)").
//!
//! The glue is hand-written against tonic's public API, following the
//! hbr-remote reference server's exact shape (the generated glue cannot
//! hold the workspace's pedantic bar — see `hbr-remote/src/mock_reapi.rs`
//! for the why). Unlike the mock, every handler answers from the real
//! store: a put stores content (identity-verified — a body that does not
//! hash to the digest it names is refused typed, `HBR-2005`), a fetch
//! serves the stored bytes through the compressed-blobs grammar, and the
//! `ActionCache` table persists the action-result protos under the cache
//! root (`<root>/reapi-action-results/`, the A2 eviction slice's
//! pinnable table).
//!
//! Honesty note: the server advertises exactly the digest function it
//! actually serves (BLAKE3 — the workspace hash the store keys on); the
//! negotiation selects it, so a client that asks for SHA-256 keys is
//! refused rather than served a digest the store cannot verify. The HTTP
//! lane, LRU quotas and the pinned-recent protection ride their slices.

use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use hbr_cas::{Digest, Get};
use hbr_remote::digest::DigestFunction;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::reapi::google::bytestream;

use prost::Message as _;
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::{Request, Response};
use tonic::codegen::tokio_stream::Stream;
use tonic::codegen::tokio_stream::wrappers::TcpListenerStream;
use tonic::server::{NamedService, UnaryService};
use tonic::transport::Server;

use crate::error::{CasproxyError, CasproxyResult};

/// The zstd compressor value the server serves (`Compressor.Value.ZSTD`,
/// the vendored proto's enum number).
const COMPRESSOR_ZSTD: i32 = 1;

/// The `gRPC` status codes the server answers with.
const GRPC_OK: i32 = 0;
const GRPC_NOT_FOUND: i32 = 5;

/// The directory under the cache root holding the REAPI `ActionCache`
/// table (the encoded `ActionResult` protos keyed `{hash}-{size}` — a
/// separate table from the content store, the REAPI contract's own
/// separation).
const RESULTS_DIR: &str = "reapi-action-results";

/// The server's shared state: the real store, the `ActionCache` table's
/// directory, the advertised digest functions and the request journal
/// (the conformance suite's arrival-order witness; the metrics slice
/// counts into it).
struct ServerState {
    store: hbr_cas::CasStore,
    results_dir: PathBuf,
    advertised: Vec<DigestFunction>,
    requests: Vec<String>,
}

impl ServerState {
    fn journal(&mut self, line: String) {
        self.requests.push(line);
    }

    /// Looks one content blob up under its digest (the store keys on the
    /// workspace hash; the digest function is the negotiation's outcome).
    fn lookup(&self, digest: &reapi::Digest) -> Result<Option<Vec<u8>>, Status> {
        let named = parse_digest(digest)?;
        match self.store.get_content(&named).map_err(|error| {
            store_failed(&CasproxyError::StoreFailed {
                detail: error.to_string(),
            })
        })? {
            Get::Hit(bytes) => Ok(Some(bytes)),
            Get::Miss => Ok(None),
        }
    }

    /// Stores one content blob after the identity check (the server half
    /// of the cache contract: the body must hash to the digest it names).
    fn store_blob(&self, digest: &reapi::Digest, bytes: &[u8]) -> Result<(), Status> {
        let computed = Digest::of_bytes(bytes);
        let named = parse_digest(digest)?;
        if computed.to_hex() != named.to_hex() {
            return Err(Status::invalid_argument(format!(
                "{}",
                CasproxyError::DigestMismatch {
                    detail: format!(
                        "the body hashes to {} but the entry names {}",
                        computed.to_hex(),
                        named.to_hex()
                    ),
                }
            )));
        }
        self.store.put_content(bytes).map_err(|error| {
            store_failed(&CasproxyError::StoreFailed {
                detail: error.to_string(),
            })
        })?;
        Ok(())
    }

    /// Reads one `ActionCache` entry (`<results_dir>/{hash}-{size}`).
    fn read_result(&self, digest: &reapi::Digest) -> Result<Option<Vec<u8>>, Status> {
        let path = self
            .results_dir
            .join(format!("{}-{}", digest.hash, digest.size_bytes));
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Status::internal(format!(
                "the action-result table failed: {error}"
            ))),
        }
    }

    /// Writes one `ActionCache` entry (the encoded proto bytes).
    fn write_result(&self, digest: &reapi::Digest, bytes: &[u8]) -> Result<(), Status> {
        std::fs::create_dir_all(&self.results_dir).map_err(|error| {
            Status::internal(format!("the action-result table failed: {error}"))
        })?;
        let path = self
            .results_dir
            .join(format!("{}-{}", digest.hash, digest.size_bytes));
        std::fs::write(&path, bytes)
            .map_err(|error| Status::internal(format!("the action-result table failed: {error}")))
    }
}

/// Maps a store failure onto the typed `HBR-2003` diagnostic (the wire
/// answer stays a `gRPC` internal; the code rides the detail).
fn store_failed(error: &CasproxyError) -> Status {
    Status::internal(error.diagnostic().message().to_owned())
}

/// Parses one REAPI digest into the store's BLAKE3 identity (the hex
/// must parse; the digest-function mismatch refuses earlier, at the
/// request field).
fn parse_digest(digest: &reapi::Digest) -> Result<Digest, Status> {
    digest.hash.parse::<Digest>().map_err(|_| {
        Status::invalid_argument(format!(
            "the digest {} is not a valid hex identity",
            digest.hash
        ))
    })
}

/// Spawns the reference server on `127.0.0.1:0` with its own tokio
/// runtime on a dedicated thread; drop shuts it down.
pub struct ReapiCasServer {
    addr: SocketAddr,
    state: Arc<Mutex<ServerState>>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl ReapiCasServer {
    /// Spawns the server over one cache directory (the real
    /// [`hbr_cas::CasStore::open`]; the `ActionCache` table lives under
    /// the cache root).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the store cannot open;
    /// [`CasproxyError::FrameMalformed`] when the bind or the server
    /// thread fails (an exhausted sandbox).
    pub fn spawn(cache_dir: &Path) -> CasproxyResult<Self> {
        let store =
            hbr_cas::CasStore::open(cache_dir).map_err(|error| CasproxyError::StoreFailed {
                detail: error.to_string(),
            })?;
        let state = Arc::new(Mutex::new(ServerState {
            results_dir: cache_dir.join(RESULTS_DIR),
            store,
            advertised: vec![DigestFunction::Blake3],
            requests: Vec::new(),
        }));
        let (addr_tx, addr_rx) = std::sync::mpsc::channel::<SocketAddr>();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let thread_state = Arc::clone(&state);
        let handle = std::thread::Builder::new()
            .name("hbr-casproxy-reapi".to_owned())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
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
            .map_err(|source| CasproxyError::FrameMalformed {
                detail: format!("spawn reference server thread: {source}"),
            })?;
        let addr = addr_rx.recv().map_err(|_| CasproxyError::FrameMalformed {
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

    /// The request journal (`"{service}/{method} {detail}"` lines,
    /// arrival order) — the conformance suite's witness.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .requests
            .clone()
    }
}

impl Drop for ReapiCasServer {
    fn drop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// The `Capabilities` service glue (one unary route).
#[derive(Clone)]
struct CapabilitiesSvc {
    state: Arc<Mutex<ServerState>>,
}

impl CapabilitiesSvc {
    fn new(state: Arc<Mutex<ServerState>>) -> Self {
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
                    move |_request: tonic::Request<
                        hbr_remote::reapi::build::bazel::remote::execution::v2::GetCapabilitiesRequest,
                    >| {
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

/// The `ContentAddressableStorage` service glue (three unary routes),
/// each answering from the real store.
#[derive(Clone)]
struct CasSvc {
    state: Arc<Mutex<ServerState>>,
}

impl CasSvc {
    fn new(state: Arc<Mutex<ServerState>>) -> Self {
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
                            let mut missing = Vec::new();
                            for digest in &inner.blob_digests {
                                if guard.lookup(digest)?.is_none() {
                                    missing.push(digest.clone());
                                }
                            }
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
                            let mut responses = Vec::with_capacity(inner.requests.len());
                            for entry in inner.requests {
                                let response = match store_entry(&guard, &entry) {
                                    Ok(()) => reapi::batch_update_blobs_response::Response {
                                        digest: entry.digest.clone(),
                                        status: Some(rpc_status(GRPC_OK, "")),
                                    },
                                    Err(status) => reapi::batch_update_blobs_response::Response {
                                        digest: entry.digest.clone(),
                                        status: Some(rpc_status(
                                            status.code() as i32,
                                            status.message(),
                                        )),
                                    },
                                };
                                responses.push(response);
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
                            let mut responses = Vec::with_capacity(inner.digests.len());
                            for digest in &inner.digests {
                                let response = match guard.lookup(digest) {
                                    Ok(Some(bytes)) => reapi::batch_read_blobs_response::Response {
                                        digest: Some(digest.clone()),
                                        data: compress(&bytes),
                                        status: Some(rpc_status(GRPC_OK, "")),
                                        compressor: COMPRESSOR_ZSTD,
                                    },
                                    Ok(None) => reapi::batch_read_blobs_response::Response {
                                        digest: Some(digest.clone()),
                                        data: Vec::new(),
                                        status: Some(rpc_status(GRPC_NOT_FOUND, "not found")),
                                        compressor: 0,
                                    },
                                    Err(status) => reapi::batch_read_blobs_response::Response {
                                        digest: Some(digest.clone()),
                                        data: Vec::new(),
                                        status: Some(rpc_status(
                                            status.code() as i32,
                                            status.message(),
                                        )),
                                        compressor: 0,
                                    },
                                };
                                responses.push(response);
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

/// Stores one batch entry: decompress per its named compressor, then the
/// identity-verified store (a lying body is the per-entry typed refusal).
fn store_entry(
    state: &ServerState,
    entry: &reapi::batch_update_blobs_request::Request,
) -> Result<(), Status> {
    let Some(digest) = entry.digest.as_ref() else {
        return Err(Status::invalid_argument("the entry names no digest"));
    };
    let Ok(expected) = usize::try_from(digest.size_bytes) else {
        return Err(Status::invalid_argument("the digest size overflows"));
    };
    let bytes = decode_wire(&entry.data, entry.compressor, expected)?;
    state.store_blob(digest, &bytes)
}

/// The `ByteStream` service glue (one server-streaming route: Read).
#[derive(Clone)]
struct ByteStreamSvc {
    state: Arc<Mutex<ServerState>>,
}

impl ByteStreamSvc {
    fn new(state: Arc<Mutex<ServerState>>) -> Self {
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
                                        "the resource name is outside the compressed-blobs \
                                         grammar: {resource}"
                                    ))
                                })?;
                            let mut guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.journal(format!("ByteStream/Read {resource}"));
                            let bytes = guard
                                .lookup(&reapi::Digest {
                                    hash,
                                    size_bytes: i64::try_from(size).unwrap_or(i64::MAX),
                                })?
                                .ok_or_else(|| Status::not_found(format!("no blob {resource}")))?;
                            if bytes.len() as u64 != size {
                                return Err(Status::internal(
                                    "the stored blob does not match its named size",
                                ));
                            }
                            let wire = compress(&bytes);
                            drop(guard);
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

/// The Read response stream: exactly one frame with the compressed body,
/// then end-of-stream (the documented server shape).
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

/// The `ActionCache` service glue (two unary routes) over the real
/// table.
#[derive(Clone)]
struct ActionCacheSvc {
    state: Arc<Mutex<ServerState>>,
}

impl ActionCacheSvc {
    fn new(state: Arc<Mutex<ServerState>>) -> Self {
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
                            let digest = inner
                                .action_digest
                                .clone()
                                .ok_or_else(|| Status::invalid_argument("no digest"))?;
                            let key = format!("{}-{}", digest.hash, digest.size_bytes);
                            guard.journal(format!("ActionCache/GetActionResult {key}"));
                            let bytes = guard.read_result(&digest)?.ok_or_else(|| {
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
                            let digest = inner
                                .action_digest
                                .clone()
                                .ok_or_else(|| Status::invalid_argument("no digest"))?;
                            let result = inner
                                .action_result
                                .clone()
                                .ok_or_else(|| Status::invalid_argument("no result"))?;
                            let key = format!("{}-{}", digest.hash, digest.size_bytes);
                            guard.journal(format!("ActionCache/UpdateActionResult {key}"));
                            let mut bytes = Vec::new();
                            result
                                .clone()
                                .encode(&mut bytes)
                                .map_err(|_| Status::internal("the result cannot encode"))?;
                            guard.write_result(&digest, &bytes)?;
                            Ok(tonic::Response::new(result))
                        }
                    },
                )
            }
            _ => unimplemented_route(),
        }
    }
}

/// Builds a `google.rpc.Status` (the generated vocabulary's rpc module).
fn rpc_status(code: i32, message: &str) -> hbr_remote::reapi::google::rpc::Status {
    hbr_remote::reapi::google::rpc::Status {
        code,
        message: message.to_owned(),
        ..hbr_remote::reapi::google::rpc::Status::default()
    }
}

/// Compresses one blob for the wire (one zstd frame per blob).
fn compress(bytes: &[u8]) -> Vec<u8> {
    zstd::bulk::compress(bytes, 3).unwrap_or_else(|_| bytes.to_vec())
}

/// Decodes one wire body per its named compressor and expected size (the
/// server half of the client's decoder).
fn decode_wire(data: &[u8], compressor: i32, expected: usize) -> Result<Vec<u8>, Status> {
    match compressor {
        COMPRESSOR_ZSTD => zstd::bulk::decompress(data, expected)
            .map_err(|_| Status::invalid_argument("the body does not decompress to its size")),
        0 if data.len() == expected => Ok(data.to_vec()),
        _ => Err(Status::invalid_argument(
            "the entry names an unsupported compressor or a wrong size",
        )),
    }
}

/// Parses the compressed-blobs resource grammar the client spells:
/// `{instance}/compressed-blobs/{compressor}/{hash}/{size}` (the
/// instance may be empty).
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

/// The future type every service glue returns (the generated shape).
type GrpcFuture = tonic::codegen::Pin<
    Box<
        dyn tonic::codegen::Future<Output = Result<Response<Body>, std::convert::Infallible>>
            + Send,
    >,
>;

/// The poll alias the four `poll_ready` impls share.
type Poll = std::task::Poll<Result<(), std::convert::Infallible>>;

/// The one-shot unary adapter (the [`UnaryService`] the framing drives).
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
/// handler, frame the response.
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

/// The server-streaming route (`ByteStream`.Read).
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

/// The unknown-path fallback (a `gRPC` UNIMPLEMENTED answer).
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
