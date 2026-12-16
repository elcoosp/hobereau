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
//! lane and the metrics endpoint ride their slice (the LRU quota and the
//! pinned-recent protection landed with A2, [`crate::quota`]).
//!
//! The quota lane (HM-100 A2): every content put is admitted through the
//! [`crate::quota::ReapiQuota`] gate — LRU eviction reclaims space from
//! the least-recently-used blobs first, and the blobs a pinned recent
//! `ActionResult` references are never eviction candidates. Recency is
//! the operation order (touch on put and on every content hit), never
//! wall-clock (C.3); a blob the server has not touched this run ages
//! first (the restart semantics, [`crate::quota::LruIndex::record_aged`]).
//! A put that cannot fit even after every unpinned eviction is refused
//! with the registered `HBR-2004` quota refusal and never evicts
//! anything. The `ActionCache` table itself is never quota-gated: a
//! result is the reachability root its referenced blobs need, so
//! eviction is a content-store pass only.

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
use crate::metrics::MetricsCounters;
use crate::quota::{EvictionReport, LruIndex, PinWindow, ReapiQuota};
use crate::token::TokenGuard;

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
/// directory, the advertised digest functions, the request journal (the
/// conformance suite's arrival-order witness), the A2 quota lane (the
/// recency index, the pin window and the byte ceiling), the A3 write gate
/// and the A4 counters. The HTTP lane (`crate::http`) dispatches into the
/// same state, so both transports answer from one store.
pub(crate) struct ServerState {
    store: hbr_cas::CasStore,
    results_dir: PathBuf,
    advertised: Vec<DigestFunction>,
    requests: Vec<String>,
    quota: ReapiQuota,
    lru: LruIndex,
    pins: PinWindow,
    last_eviction: EvictionReport,
    token: Option<TokenGuard>,
    metrics: MetricsCounters,
}

impl ServerState {
    fn journal(&mut self, line: String) {
        self.requests.push(line);
    }

    /// The rendered A4 scrape of the live counters (the metrics
    /// endpoint's body).
    pub(crate) fn scrape(&self) -> String {
        crate::metrics::render_scrape(&self.metrics)
    }

    /// The A3 write gate: every write verb (the gRPC `BatchUpdateBlobs`
    /// and `UpdateActionResult`, the HTTP lane's PUT) consults it before
    /// touching the store. No credential while tokens are required is the
    /// `UNAUTHENTICATED` `HBR-2007` refusal; a mismatching credential is
    /// `PERMISSION_DENIED` `HBR-2008`. Without a required token the gate
    /// is open (the default posture).
    pub(crate) fn check_write_auth(&self, presented: Option<&str>) -> Result<(), CasproxyError> {
        let Some(guard) = &self.token else {
            return Ok(());
        };
        guard.check(presented)
    }

    /// Looks one content blob up under its digest (the store keys on the
    /// workspace hash; the digest function is the negotiation's outcome).
    /// A hit refreshes the blob's recency (any content observation is a
    /// use) — the LRU order is the operation order, never wall-clock —
    /// and counts into the A4 metrics (hit or miss, bytes served).
    pub(crate) fn lookup(&mut self, digest: &reapi::Digest) -> Result<Option<Vec<u8>>, Status> {
        let named = parse_digest(digest)?;
        let hex = named.to_hex();
        match self.store.get_content(&named).map_err(|error| {
            store_failed(&CasproxyError::StoreFailed {
                detail: error.to_string(),
            })
        })? {
            Get::Hit(bytes) => {
                self.lru.touch(&hex);
                self.metrics.cas_hit(bytes.len() as u64);
                Ok(Some(bytes))
            }
            Get::Miss => {
                self.metrics.cas_miss();
                Ok(None)
            }
        }
    }

    /// Stores one content blob after the identity check (the server half
    /// of the cache contract: the body must hash to the digest it names).
    /// A fresh blob under a bounded quota is admitted through the A2 gate
    /// first: LRU eviction makes room, and a put that cannot fit is
    /// refused `HBR-2004` without evicting anything. A re-put of stored
    /// bytes is an idempotent touch. Accepted bytes count into the A4
    /// upload counter.
    pub(crate) fn store_blob(
        &mut self,
        digest: &reapi::Digest,
        bytes: &[u8],
    ) -> Result<(), Status> {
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
        let hex = named.to_hex();
        let already = matches!(
            self.store.get_content(&named).map_err(|error| {
                store_failed(&CasproxyError::StoreFailed {
                    detail: error.to_string(),
                })
            })?,
            Get::Hit(_)
        );
        if !already {
            self.admit_under_quota(bytes.len() as u64)?;
            self.store.put_content(bytes).map_err(|error| {
                store_failed(&CasproxyError::StoreFailed {
                    detail: error.to_string(),
                })
            })?;
            self.metrics.uploaded(bytes.len() as u64);
        }
        self.lru.touch(&hex);
        Ok(())
    }

    /// The A2 admission gate: makes room for `incoming_bytes` under the
    /// quota's ceiling with LRU eviction, or refuses the put (`HBR-2004`)
    /// when nothing can make it fit. An oversize put (a blob bigger than
    /// the whole ceiling) is refused up front, never speculatively
    /// evicting; the refusal is non-destructive. Unlimited quotas admit
    /// everything (the default spawn's behavior, preserved bit-for-bit).
    fn admit_under_quota(&mut self, incoming_bytes: u64) -> Result<(), Status> {
        if self.quota.is_unlimited() {
            return Ok(());
        }
        let ceiling = self.quota.max_bytes;
        if incoming_bytes > ceiling {
            return Err(quota_refusal(incoming_bytes, ceiling));
        }
        let entries = self.content_entries()?;
        for (hex, _) in &entries {
            self.lru.record_aged(hex);
        }
        let mut total: u64 = entries.iter().map(|(_, size)| *size).sum();
        if total + incoming_bytes <= ceiling {
            return Ok(());
        }
        // Evict the least-recently-used unpinned blobs until the put
        // fits. A pinned blob (or a stale index entry whose blob is gone)
        // is never a candidate.
        let mut report = EvictionReport::default();
        loop {
            if total + incoming_bytes <= ceiling {
                self.last_eviction = report;
                return Ok(());
            }
            let Some(candidate) = self.next_evictable_hex() else {
                break;
            };
            let size = entries
                .iter()
                .find(|(hex, _)| *hex == candidate)
                .map_or(0, |(_, size)| *size);
            self.remove_content_blob(&candidate)?;
            self.lru.forget(&candidate);
            total = total.saturating_sub(size);
            report.evicted_blobs += 1;
            report.evicted_bytes += size;
        }
        self.last_eviction = report;
        Err(quota_refusal(total + incoming_bytes, ceiling))
    }

    /// The next eviction candidate: the least-recently-used digest that
    /// the store actually holds and no pinned recent result references.
    fn next_evictable_hex(&mut self) -> Option<String> {
        loop {
            let oldest = self.lru.oldest()?.to_owned();
            if !self.pins.protects(&oldest) {
                return Some(oldest);
            }
            // A pinned elder is skipped for THIS pass, but must not wedge
            // the scan: move it to the most-recent end and keep looking.
            self.lru.touch(&oldest);
            if self.lru.oldest().map(str::to_owned).as_deref() == Some(oldest.as_str()) {
                // Every remaining entry is pinned: nothing is evictable.
                return None;
            }
        }
    }

    /// Removes one content blob from the store's addressed layout (the
    /// eviction's removal edge — the blob file only: content blobs carry
    /// no meta sidecar). A missing file is already-gone, never an error.
    fn remove_content_blob(&self, hex: &str) -> Result<(), Status> {
        let path = self.store.root().join(&hex[0..2]).join(hex);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Status::internal(format!("the eviction failed: {error}"))),
        }
    }

    /// The store's content blobs as `(hex, size)` pairs, sorted (the
    /// deterministic walk the admission gate and the live-total accessor
    /// read). Only 2-hex bucket directories and 64-hex blob names count —
    /// the layout [`hbr_cas::CasStore`] owns; the lock file, quarantine
    /// and transient put files never match the hex shape.
    fn content_entries(&self) -> Result<Vec<(String, u64)>, Status> {
        let root = self.store.root();
        let mut entries = Vec::new();
        let buckets = match std::fs::read_dir(root) {
            Ok(buckets) => buckets,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(entries);
            }
            Err(error) => {
                return Err(Status::internal(format!(
                    "the content walk failed: {error}"
                )));
            }
        };
        for bucket in buckets {
            let bucket = bucket
                .map_err(|error| Status::internal(format!("the content walk failed: {error}")))?;
            if !bucket.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let name = bucket.file_name().to_string_lossy().into_owned();
            if !is_hex_bucket(&name) {
                continue;
            }
            let files = match std::fs::read_dir(bucket.path()) {
                Ok(files) => files,
                Err(error) => {
                    return Err(Status::internal(format!(
                        "the content walk failed: {error}"
                    )));
                }
            };
            for file in files {
                let file = file.map_err(|error| {
                    Status::internal(format!("the content walk failed: {error}"))
                })?;
                let name = file.file_name().to_string_lossy().into_owned();
                if !is_blob_name(&name) {
                    continue;
                }
                let metadata = file.metadata().map_err(|error| {
                    Status::internal(format!("the content walk failed: {error}"))
                })?;
                entries.push((name, metadata.len()));
            }
        }
        entries.sort();
        Ok(entries)
    }

    /// Reads one `ActionCache` entry (`<results_dir>/{hash}-{size}`),
    /// counting into the A4 hit/miss counters.
    fn read_result(&mut self, digest: &reapi::Digest) -> Result<Option<Vec<u8>>, Status> {
        let path = self
            .results_dir
            .join(format!("{}-{}", digest.hash, digest.size_bytes));
        match std::fs::read(&path) {
            Ok(bytes) => {
                self.metrics.ac_hit();
                Ok(Some(bytes))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.metrics.ac_miss();
                Ok(None)
            }
            Err(error) => Err(Status::internal(format!(
                "the action-result table failed: {error}"
            ))),
        }
    }

    /// Writes one `ActionCache` entry (the encoded proto bytes) and pins
    /// it: the digests the result references join the pin window's
    /// protected set (A2 — "never evicts blobs referenced by a pinned
    /// recent `ActionResult`"), oldest results dropping out as newer ones
    /// push them past the window.
    fn write_result(
        &mut self,
        digest: &reapi::Digest,
        result: &reapi::ActionResult,
    ) -> Result<(), Status> {
        std::fs::create_dir_all(&self.results_dir).map_err(|error| {
            Status::internal(format!("the action-result table failed: {error}"))
        })?;
        let key = format!("{}-{}", digest.hash, digest.size_bytes);
        let path = self.results_dir.join(&key);
        let mut bytes = Vec::new();
        result
            .clone()
            .encode(&mut bytes)
            .map_err(|_| Status::internal("the result cannot encode"))?;
        std::fs::write(&path, bytes).map_err(|error| {
            Status::internal(format!("the action-result table failed: {error}"))
        })?;
        self.pins.record(&key, referenced_blobs(result));
        Ok(())
    }
}

/// Maps the typed A3 refusals onto their `gRPC` statuses: no credential
/// is `UNAUTHENTICATED`, a mismatching credential is `PERMISSION_DENIED`
/// (the diagnostic message rides both).
fn auth_status(error: &CasproxyError) -> Status {
    match error {
        CasproxyError::WriteUnauthenticated { .. } => {
            Status::unauthenticated(error.diagnostic().message().to_owned())
        }
        _ => Status::permission_denied(error.diagnostic().message().to_owned()),
    }
}

/// The `HBR-2004` quota refusal (the registered message rides the wire,
/// the same registry code the HM-62 proxy lane refuses with — one quota
/// refusal per crate, never a fork).
fn quota_refusal(projected_bytes: u64, max_bytes: u64) -> Status {
    Status::invalid_argument(
        CasproxyError::QuotaExceeded {
            max_bytes,
            projected_bytes,
        }
        .diagnostic()
        .message()
        .to_owned(),
    )
}

/// Collects the content digests one `ActionResult` references: every
/// output file's digest, every output directory's tree and root
/// digests, and the uploaded stdout/stderr digests. These are the blobs
/// a pinned recent result protects from eviction (A2).
fn referenced_blobs(result: &reapi::ActionResult) -> Vec<String> {
    let mut blobs = Vec::new();
    for file in &result.output_files {
        if let Some(digest) = &file.digest {
            blobs.push(digest.hash.clone());
        }
    }
    for directory in &result.output_directories {
        if let Some(tree) = &directory.tree_digest {
            blobs.push(tree.hash.clone());
        }
        if let Some(root) = &directory.root_directory_digest {
            blobs.push(root.hash.clone());
        }
    }
    if let Some(stdout) = &result.stdout_digest {
        blobs.push(stdout.hash.clone());
    }
    if let Some(stderr) = &result.stderr_digest {
        blobs.push(stderr.hash.clone());
    }
    blobs
}

/// Whether a directory name is the store's 2-hex bucket shape.
fn is_hex_bucket(name: &str) -> bool {
    name.len() == 2 && is_lower_hex(name)
}

/// Whether a file name is the store's 64-hex blob shape (`.meta`
/// sidecars, the lock file and transient put files never match).
fn is_blob_name(name: &str) -> bool {
    name.len() == 64 && is_lower_hex(name)
}

/// Whether every byte is a lowercase hex digit.
pub(crate) fn is_lower_hex(name: &str) -> bool {
    name.bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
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
    /// the cache root) with an unlimited quota — the default posture, no
    /// admission gate runs.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the store cannot open;
    /// [`CasproxyError::FrameMalformed`] when the bind or the server
    /// thread fails (an exhausted sandbox).
    pub fn spawn(cache_dir: &Path) -> CasproxyResult<Self> {
        Self::spawn_with_quota(cache_dir, ReapiQuota::unlimited())
    }

    /// Spawns the server bound to `bind` (the packaging binary's
    /// posture: `0.0.0.0:<port>`, the metrics endpoint and the HTTP lane
    /// on the same port). An unlimited quota and no token reproduce
    /// [`ReapiCasServer::spawn`]'s posture on a fixed address.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the store cannot open;
    /// [`CasproxyError::FrameMalformed`] when the bind is malformed or
    /// the server thread or bind fails.
    pub fn spawn_on_with_auth(
        bind: &str,
        cache_dir: &Path,
        quota: ReapiQuota,
        token: Option<hbr_model::Secret<String>>,
    ) -> CasproxyResult<Self> {
        let bind_addr: SocketAddr = bind.parse().map_err(|_| CasproxyError::FrameMalformed {
            detail: format!("the bind address does not parse: {bind}"),
        })?;
        Self::spawn_bound_with_auth(bind_addr, cache_dir, quota, token)
    }

    /// Spawns the server over one cache directory under a byte quota
    /// (HM-100 A2): every content put is admitted through the LRU gate —
    /// eviction first, the pinned-recent protection honored, the
    /// unadmittable put refused `HBR-2004`. An unlimited quota
    /// ([`ReapiQuota::unlimited`]) reproduces [`ReapiCasServer::spawn`]
    /// bit-for-bit.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the store cannot open;
    /// [`CasproxyError::FrameMalformed`] when the bind or the server
    /// thread fails (an exhausted sandbox).
    pub fn spawn_with_quota(cache_dir: &Path, quota: ReapiQuota) -> CasproxyResult<Self> {
        Self::spawn_with_auth(cache_dir, quota, None)
    }

    /// Spawns the server with the A3 token gate armed (HM-100 A3:
    /// "Unauthenticated writes are refused when tokens are required"):
    /// every write verb — the gRPC `BatchUpdateBlobs` /
    /// `UpdateActionResult` and the HTTP lane's PUT — presents
    /// `Bearer <token>` or is refused typed. Reads stay open (the gate is
    /// a write gate). The token lives in the secrets layer
    /// ([`Secret`]: zeroized on drop, never `Debug`, never logged — the
    /// server journals method shapes only, never headers).
    ///
    /// # Errors
    ///
    /// As [`ReapiCasServer::spawn_with_quota`].
    pub fn spawn_with_auth(
        cache_dir: &Path,
        quota: ReapiQuota,
        token: Option<hbr_model::Secret<String>>,
    ) -> CasproxyResult<Self> {
        Self::spawn_bound_with_auth(
            SocketAddr::from(([127, 0, 0, 1], 0)),
            cache_dir,
            quota,
            token,
        )
    }

    /// The spawn core: opens the store, builds the shared state and runs
    /// the real server on `bind_addr` (loopback-ephemeral for the tests'
    /// [`ReapiCasServer::spawn_with_auth`], the operator's address for
    /// [`ReapiCasServer::spawn_on_with_auth`]).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the store cannot open;
    /// [`CasproxyError::FrameMalformed`] when the bind or the server
    /// thread fails (an exhausted sandbox).
    fn spawn_bound_with_auth(
        bind_addr: SocketAddr,
        cache_dir: &Path,
        quota: ReapiQuota,
        token: Option<hbr_model::Secret<String>>,
    ) -> CasproxyResult<Self> {
        let store =
            hbr_cas::CasStore::open(cache_dir).map_err(|error| CasproxyError::StoreFailed {
                detail: error.to_string(),
            })?;
        let state = Arc::new(Mutex::new(ServerState {
            results_dir: cache_dir.join(RESULTS_DIR),
            store,
            advertised: vec![DigestFunction::Blake3],
            requests: Vec::new(),
            quota,
            lru: LruIndex::default(),
            pins: PinWindow::new(quota.pin_window),
            last_eviction: EvictionReport::default(),
            token: token.map(TokenGuard::new),
            metrics: MetricsCounters::default(),
        }));
        let (addr_tx, addr_rx) = std::sync::mpsc::channel::<Result<SocketAddr, String>>();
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
                    let listener = match tokio::net::TcpListener::bind(bind_addr).await {
                        Ok(listener) => listener,
                        Err(error) => {
                            let _ = addr_tx.send(Err(format!("bind {bind_addr}: {error}")));
                            return;
                        }
                    };
                    let addr = match listener.local_addr() {
                        Ok(addr) => addr,
                        Err(error) => {
                            let _ = addr_tx.send(Err(format!("the bound address: {error}")));
                            return;
                        }
                    };
                    let _ = addr_tx.send(Ok(addr));
                    // The gRPC services keep their axum routes; the plain-
                    // HTTP lane (the metrics endpoint and the REST blob
                    // grammar) becomes the router's fallback, so ONE real
                    // server serves both transports (HM-100 scope: "over
                    // gRPC and HTTP"). accept_http1 opens the door for the
                    // HTTP/1.1 REST client; the gRPC clients keep speaking
                    // HTTP/2.
                    let mut routes = tonic::service::Routes::default()
                        .add_service(CapabilitiesSvc::new(Arc::clone(&thread_state)))
                        .add_service(CasSvc::new(Arc::clone(&thread_state)))
                        .add_service(ByteStreamSvc::new(Arc::clone(&thread_state)))
                        .add_service(ActionCacheSvc::new(Arc::clone(&thread_state)));
                    let stripped = std::mem::take(routes.axum_router_mut());
                    *routes.axum_router_mut() =
                        stripped.fallback_service(crate::http::ToGrpcBody::new(
                            crate::http::TopDispatch::new(Arc::clone(&thread_state)),
                        ));
                    let mut builder = Server::builder().accept_http1(true);
                    let composed = builder.add_routes(routes);
                    let server = composed.serve_with_incoming(TcpListenerStream::new(listener));
                    tokio::select! {
                        _ = shutdown_rx => {}
                        result = server => { let _ = result; }
                    }
                });
            })
            .map_err(|source| CasproxyError::FrameMalformed {
                detail: format!("spawn reference server thread: {source}"),
            })?;
        let addr = addr_rx
            .recv()
            .map_err(|_| CasproxyError::FrameMalformed {
                detail: "the reference server did not report its address".to_owned(),
            })?
            .map_err(|detail| CasproxyError::FrameMalformed { detail })?;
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

    /// The live total of the content blobs the server holds, in bytes
    /// (the A2 quota's accounting basis, read through the same sorted
    /// walk the admission gate uses).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the walk fails.
    pub fn content_bytes(&self) -> CasproxyResult<u64> {
        let entries = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .content_entries()
            .map_err(|status| CasproxyError::StoreFailed {
                detail: status.message().to_owned(),
            })?;
        Ok(entries.iter().map(|(_, size)| size).sum())
    }

    /// The last eviction pass's report (the A2 witness: what the quota
    /// gate removed, in blobs and bytes — empty until the first pass
    /// ran).
    #[must_use]
    pub fn last_eviction(&self) -> EvictionReport {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last_eviction
    }

    /// The rendered A4 metrics scrape — byte-for-byte what `GET /metrics`
    /// serves (the endpoint is the real surface; this accessor exists for
    /// the runnable demo and the operators' scripting).
    #[must_use]
    pub fn metrics_scrape(&self) -> String {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::metrics::render_scrape(&guard.metrics)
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
                            // The A3 write gate: a write while tokens are
                            // required presents the bearer credential or
                            // is refused typed before any store work.
                            let presented = request
                                .metadata()
                                .get("authorization")
                                .and_then(|value| value.to_str().ok());
                            {
                                let guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard
                                    .check_write_auth(presented)
                                    .map_err(|error| auth_status(&error))?;
                            }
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
                                let response = match store_entry(&mut guard, &entry) {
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
    state: &mut ServerState,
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
                            let presented = request
                                .metadata()
                                .get("authorization")
                                .and_then(|value| value.to_str().ok());
                            {
                                let guard = state
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                guard
                                    .check_write_auth(presented)
                                    .map_err(|error| auth_status(&error))?;
                            }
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
                            guard.write_result(&digest, &result)?;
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
pub(crate) fn unimplemented_route() -> GrpcFuture {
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
