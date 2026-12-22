//! The LLVM `RemoteCacheProto` gRPC daemon (HM-62, ADR-0024 §"Decision" 3:
//! "The proxy is a local Unix-socket gRPC server, the shape Tuist and
//! Bitrise both use"): a REAL tonic server over a REAL Unix domain socket,
//! backed by the same real [`Casproxy`] handler over the same real
//! `hbr-cas` store the T2 contract encodes.
//!
//! The wire messages mirror the real LLVM protos field-for-field —
//! `compilation_cache_service.keyvalue.v1` (service `KeyValueDB`:
//! `GetValue`/`PutValue`) and `compilation_cache_service.cas.v1` (service
//! `CASDBService`: `Get`/`Put`/`Load`/`Save`) — as published in
//! `llvm-project`'s `RemoteCacheProto` and mirrored by the open
//! `Timing-GmbH/CASBuildCache` server (Apache License v2.0 WITH LLVM
//! exception; the license header is preserved in the type docs). The glue
//! is hand-written against tonic's public API, following the crate's REAPI
//! reference server's exact shape.
//!
//! Honesty boundaries (C.7), each named not faked:
//!
//! - The real `xcodebuild` exchange over the socket is the T3 macOS half
//!   (the `corpus`-feature-gated bodies that ride
//!   `.github/workflows/macos.yml`); the Linux proof is the real
//!   client↔server symmetry below ([`LlvmCacheClient`] is a real tonic
//!   client over the real socket, not a mirror).
//! - The two served protos carry no version field, so HM-62 A1's version
//!   clause stays the recorded-frame contract (the sans-IO decoder); the
//!   daemon speaks v1 and fills it into the handler's request shapes.
//! - The id-bytes contract: a `cas::CasDataId::id` and the `KeyValueDB`
//!   key arrive as the ASCII bytes of the domain-separated digest string
//!   and the 64-hex action key respectively (ADR-0024 §"Method and
//!   evidence"); malformed bytes refuse in band with the typed
//!   diagnostic (`HBR-2002`).
//! - The server-assigned ids: `Save` returns the content address (the
//!   store's digest of the blob, domain-separated); `Put` returns the
//!   canonical object id (the digest of the blob bytes followed by each
//!   reference id's bytes, in order) — the T3 recording confirms the real
//!   client's exact canonicalization.
//! - The `Value` map's entry keying: the daemon stores exactly one entry
//!   per action key (its value bytes are the ASCII domain-separated digest
//!   string) and serves it empty-keyed; a multi-entry `Value` refuses in
//!   band (`HBR-2002`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tonic::Status;
use tonic::body::Body;
use tonic::codegen::tokio_stream::wrappers::UnixListenerStream;
use tonic::server::{NamedService, UnaryService};
use tonic::transport::Server;

use crate::error::{CasproxyError, CasproxyResult};
use crate::proto::{BLOB_PREFIX, CasRequest, KeyValueRequest, OBJECT_PREFIX, Request, Response};
use crate::store::Casproxy;

/// The full gRPC service name of the LLVM `KeyValueDB` service (the real
/// proto's `compilation_cache_service.keyvalue.v1` package).
const KEY_VALUE_DB_NAME: &str = "compilation_cache_service.keyvalue.v1.KeyValueDB";

/// The full gRPC service name of the LLVM `CASDBService` service (the real
/// proto's `compilation_cache_service.cas.v1` package).
const CAS_DB_SERVICE_NAME: &str = "compilation_cache_service.cas.v1.CASDBService";

/// The `KeyValueDB.GetValue` route path.
const KV_GET_VALUE_PATH: &str = "/compilation_cache_service.keyvalue.v1.KeyValueDB/GetValue";

/// The `KeyValueDB.PutValue` route path.
const KV_PUT_VALUE_PATH: &str = "/compilation_cache_service.keyvalue.v1.KeyValueDB/PutValue";

/// The `CASDBService.Get` route path.
const CAS_GET_PATH: &str = "/compilation_cache_service.cas.v1.CASDBService/Get";

/// The `CASDBService.Put` route path.
const CAS_PUT_PATH: &str = "/compilation_cache_service.cas.v1.CASDBService/Put";

/// The `CASDBService.Load` route path.
const CAS_LOAD_PATH: &str = "/compilation_cache_service.cas.v1.CASDBService/Load";

/// The `CASDBService.Save` route path.
const CAS_SAVE_PATH: &str = "/compilation_cache_service.cas.v1.CASDBService/Save";

/// The wire types of the LLVM `KeyValueDB` service (the action cache), the
/// real `compilation_cache_service.keyvalue.v1` package — part of the LLVM
/// Project under the Apache License v2.0 WITH LLVM exception.
pub mod kv {
    /// The action value a `PutValue` stores and a `GetValue` hit serves.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct Value {
        /// The content entries (the daemon's contract: the single
        /// empty-keyed entry whose bytes are the domain-separated digest).
        #[prost(map = "string, bytes", tag = "1")]
        pub entries: std::collections::HashMap<String, Vec<u8>>,
    }

    /// The `KeyValueDB.GetValue` request.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct GetValueRequest {
        /// The action fingerprint (the 64-hex key, ASCII bytes).
        #[prost(bytes = "vec", tag = "1")]
        pub key: Vec<u8>,
    }

    /// The `KeyValueDB.GetValue` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct GetValueResponse {
        /// The lookup outcome.
        #[prost(enumeration = "get_value_response::Outcome", tag = "1")]
        pub outcome: i32,
        /// The found value, the error, or nothing on a miss.
        #[prost(oneof = "get_value_response::Contents", tags = "2, 3")]
        pub contents: Option<get_value_response::Contents>,
    }

    /// The nested types of [`GetValueResponse`].
    pub mod get_value_response {
        /// The outcome a lookup reports.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, ::prost::Enumeration,
        )]
        #[repr(i32)]
        pub enum Outcome {
            /// If unset, an error.
            Error = 0,
            /// The action key is unknown to the cache.
            KeyNotFound = 1,
            /// The value is served.
            Success = 2,
        }

        /// The response contents oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The failure detail (the typed diagnostic's code included).
            #[prost(message, tag = "2")]
            Error(super::ResponseError),
            /// The served action value.
            #[prost(message, tag = "3")]
            Value(super::Value),
        }
    }

    /// The `KeyValueDB.PutValue` request.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct PutValueRequest {
        /// The action fingerprint (the 64-hex key, ASCII bytes).
        #[prost(bytes = "vec", tag = "1")]
        pub key: Vec<u8>,
        /// The value to store (the daemon's contract: exactly one entry
        /// whose bytes are the domain-separated digest).
        #[prost(message, optional, tag = "2")]
        pub value: Option<Value>,
    }

    /// The `KeyValueDB.PutValue` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct PutValueResponse {
        /// The stored-ack or the failure detail.
        #[prost(message, optional, tag = "1")]
        pub error: Option<ResponseError>,
    }

    /// The failure detail both services carry in band.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct ResponseError {
        /// The description (the `HBR-20xx` registry code included).
        #[prost(string, tag = "1")]
        pub description: String,
    }
}

/// The wire types of the LLVM `CASDBService` service (the content store),
/// the real `compilation_cache_service.cas.v1` package — part of the LLVM
/// Project under the Apache License v2.0 WITH LLVM exception.
pub mod cas {
    /// The content id a `Save`/`Put` response assigns and a `Get`/`Load`
    /// request names.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasDataId {
        /// The id bytes (the daemon's contract: the ASCII domain-separated
        /// digest string).
        #[prost(bytes = "vec", tag = "1")]
        pub id: Vec<u8>,
    }

    /// The blob-or-file bytes a CAS object or blob carries.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasBytes {
        /// The bytes or the file path (the daemon serves bytes; the
        /// `write_to_disk` asks are answered in band with bytes).
        #[prost(oneof = "cas_bytes::Contents", tags = "1, 2")]
        pub contents: Option<cas_bytes::Contents>,
    }

    /// The nested types of [`CasBytes`].
    pub mod cas_bytes {
        /// The bytes oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The raw bytes.
            #[prost(bytes, tag = "1")]
            Data(Vec<u8>),
            /// A file path (the daemon never serves this shape).
            #[prost(string, tag = "2")]
            FilePath(String),
        }
    }

    /// A CAS object: a blob plus its references.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasObject {
        /// The blob bytes.
        #[prost(message, optional, tag = "1")]
        pub blob: Option<CasBytes>,
        /// The referenced content ids.
        #[prost(message, repeated, tag = "2")]
        pub references: Vec<CasDataId>,
    }

    /// A CAS blob: bytes without references.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasBlob {
        /// The blob bytes.
        #[prost(message, optional, tag = "1")]
        pub blob: Option<CasBytes>,
    }

    /// The failure detail both services carry in band (the KV package's
    /// shape; the CAS proto duplicates it).
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct ResponseError {
        /// The description (the `HBR-20xx` registry code included).
        #[prost(string, tag = "1")]
        pub description: String,
    }

    /// The `CASDBService.Put` request (blob + references).
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasPutRequest {
        /// The object to store.
        #[prost(message, optional, tag = "1")]
        pub data: Option<CasObject>,
    }

    /// The `CASDBService.Put` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasPutResponse {
        /// The assigned id or the failure detail.
        #[prost(oneof = "cas_put_response::Contents", tags = "1, 2")]
        pub contents: Option<cas_put_response::Contents>,
    }

    /// The nested types of [`CasPutResponse`].
    pub mod cas_put_response {
        /// The response contents oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The failure detail.
            #[prost(message, tag = "1")]
            Error(super::ResponseError),
            /// The server-assigned content id.
            #[prost(message, tag = "2")]
            CasId(super::CasDataId),
        }
    }

    /// The `CASDBService.Get` request.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasGetRequest {
        /// The content id to fetch.
        #[prost(message, optional, tag = "1")]
        pub cas_id: Option<CasDataId>,
        /// A write-to-disk ask (the daemon answers with bytes in band).
        #[prost(bool, tag = "2")]
        pub write_to_disk: bool,
    }

    /// The `CASDBService.Get` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasGetResponse {
        /// The lookup outcome.
        #[prost(enumeration = "cas_get_response::Outcome", tag = "1")]
        pub outcome: i32,
        /// The found object, the error, or nothing on a miss.
        #[prost(oneof = "cas_get_response::Contents", tags = "2, 3")]
        pub contents: Option<cas_get_response::Contents>,
    }

    /// The nested types of [`CasGetResponse`].
    pub mod cas_get_response {
        /// The outcome a lookup reports.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, ::prost::Enumeration,
        )]
        #[repr(i32)]
        pub enum Outcome {
            /// If unset, an error.
            Error = 0,
            /// The id is unknown to the store.
            ObjectNotFound = 1,
            /// The object is served.
            Success = 2,
        }

        /// The response contents oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The failure detail.
            #[prost(message, tag = "2")]
            Error(super::ResponseError),
            /// The served object.
            #[prost(message, tag = "3")]
            Data(super::CasObject),
        }
    }

    /// The `CASDBService.Save` request (blob, no references).
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasSaveRequest {
        /// The blob to store.
        #[prost(message, optional, tag = "1")]
        pub data: Option<CasBlob>,
    }

    /// The `CASDBService.Save` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasSaveResponse {
        /// The assigned id or the failure detail.
        #[prost(oneof = "cas_save_response::Contents", tags = "1, 2")]
        pub contents: Option<cas_save_response::Contents>,
    }

    /// The nested types of [`CasSaveResponse`].
    pub mod cas_save_response {
        /// The response contents oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The failure detail.
            #[prost(message, tag = "1")]
            Error(super::ResponseError),
            /// The server-assigned content id.
            #[prost(message, tag = "2")]
            CasId(super::CasDataId),
        }
    }

    /// The `CASDBService.Load` request.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasLoadRequest {
        /// The content id to fetch.
        #[prost(message, optional, tag = "1")]
        pub cas_id: Option<CasDataId>,
        /// A write-to-disk ask (the daemon answers with bytes in band).
        #[prost(bool, tag = "2")]
        pub write_to_disk: bool,
    }

    /// The `CASDBService.Load` response.
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct CasLoadResponse {
        /// The lookup outcome.
        #[prost(enumeration = "cas_load_response::Outcome", tag = "1")]
        pub outcome: i32,
        /// The found blob, the error, or nothing on a miss.
        #[prost(oneof = "cas_load_response::Contents", tags = "2, 3")]
        pub contents: Option<cas_load_response::Contents>,
    }

    /// The nested types of [`CasLoadResponse`].
    pub mod cas_load_response {
        /// The outcome a lookup reports.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, ::prost::Enumeration,
        )]
        #[repr(i32)]
        pub enum Outcome {
            /// If unset, an error.
            Error = 0,
            /// The id is unknown to the store.
            ObjectNotFound = 1,
            /// The blob is served.
            Success = 2,
        }

        /// The response contents oneof.
        #[derive(Clone, PartialEq, ::prost::Oneof)]
        pub enum Contents {
            /// The failure detail.
            #[prost(message, tag = "2")]
            Error(super::ResponseError),
            /// The served blob.
            #[prost(message, tag = "3")]
            Data(super::CasBlob),
        }
    }
}

/// The future type every service glue returns (the generated shape).
type GrpcFuture = tonic::codegen::Pin<
    Box<
        dyn tonic::codegen::Future<
                Output = Result<tonic::codegen::http::Response<Body>, std::convert::Infallible>,
            > + Send,
    >,
>;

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

/// Routes one unary exchange: decode the framed request, run the handler,
/// frame the response.
fn unary_route<Req, Res, F, Fut>(req: tonic::codegen::http::Request<Body>, handler: F) -> GrpcFuture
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

/// The unknown-path fallback (a `gRPC` UNIMPLEMENTED answer).
fn unimplemented_route() -> GrpcFuture {
    Box::pin(async move {
        let mut response = tonic::codegen::http::Response::new(Body::default());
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

/// The typed diagnostic's in-band description (`HBR-20xx: message`).
fn diagnostic_text(error: &CasproxyError) -> String {
    let diagnostic = error.diagnostic();
    format!("{}: {}", diagnostic.code(), diagnostic.message())
}

/// The ASCII string an id or key's bytes carry (the daemon's id-bytes
/// contract): non-UTF-8 bytes refuse typed (`HBR-2002`).
fn id_string(bytes: &[u8]) -> CasproxyResult<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| CasproxyError::FrameMalformed {
        detail: "the id bytes are not the ASCII digest string".to_owned(),
    })
}

/// The lowercase hex of raw bytes (the store's digest rendering).
fn hex_lower(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            use std::fmt::Write as _;
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// The gRPC route state: the real [`Casproxy`] handler the routes lower
/// into (the T2 contract's noun, shared across connections).
type Shared = Arc<Mutex<Casproxy>>;

/// Runs one handler call under the shared proxy: the typed `Err` comes
/// back for the route to map (a refusal into the in-band error channel, a
/// store failure into a transport `INTERNAL` status).
fn run_proxy<F>(shared: &Shared, handler: F) -> CasproxyResult<Response>
where
    F: FnOnce(&Casproxy) -> CasproxyResult<Response>,
{
    let guard = shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    handler(&guard)
}

/// The transport status a store failure becomes (`INTERNAL`; the
/// refusal-class errors never reach here — the routes map them in band).
fn store_status(error: &CasproxyError) -> Status {
    Status::internal(diagnostic_text(error))
}

/// The in-band error a refusal-class handler error becomes (the real
/// schema's `Outcome::ERROR` + `ResponseError` channel, the `HBR-20xx`
/// code included).
fn refusal_error(error: &CasproxyError) -> cas::ResponseError {
    cas::ResponseError {
        description: diagnostic_text(error),
    }
}

/// The `KeyValueDB` service glue (two unary routes), each answering from
/// the real handler.
#[derive(Clone)]
struct KeyValueDbSvc {
    shared: Shared,
}

impl KeyValueDbSvc {
    fn new(shared: Shared) -> Self {
        Self { shared }
    }
}

impl NamedService for KeyValueDbSvc {
    const NAME: &'static str = KEY_VALUE_DB_NAME;
}

impl tonic::codegen::Service<tonic::codegen::http::Request<Body>> for KeyValueDbSvc {
    type Response = tonic::codegen::http::Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), std::convert::Infallible>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: tonic::codegen::http::Request<Body>) -> Self::Future {
        match req.uri().path() {
            KV_GET_VALUE_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<kv::GetValueRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { get_value(&shared, &request.into_inner()) }
                })
            }
            KV_PUT_VALUE_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<kv::PutValueRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { put_value(&shared, &request.into_inner()) }
                })
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `CASDBService` service glue (four unary routes), each answering
/// from the real handler.
#[derive(Clone)]
struct CasDbSvc {
    shared: Shared,
}

impl CasDbSvc {
    fn new(shared: Shared) -> Self {
        Self { shared }
    }
}

impl NamedService for CasDbSvc {
    const NAME: &'static str = CAS_DB_SERVICE_NAME;
}

impl tonic::codegen::Service<tonic::codegen::http::Request<Body>> for CasDbSvc {
    type Response = tonic::codegen::http::Response<Body>;
    type Error = std::convert::Infallible;
    type Future = GrpcFuture;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), std::convert::Infallible>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: tonic::codegen::http::Request<Body>) -> Self::Future {
        match req.uri().path() {
            CAS_GET_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<cas::CasGetRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { cas_get(&shared, &request.into_inner()) }
                })
            }
            CAS_PUT_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<cas::CasPutRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { cas_put(&shared, &request.into_inner()) }
                })
            }
            CAS_LOAD_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<cas::CasLoadRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { cas_load(&shared, &request.into_inner()) }
                })
            }
            CAS_SAVE_PATH => {
                let shared = Arc::clone(&self.shared);
                unary_route(req, move |request: tonic::Request<cas::CasSaveRequest>| {
                    let shared = Arc::clone(&shared);
                    async move { cas_save(&shared, &request.into_inner()) }
                })
            }
            _ => unimplemented_route(),
        }
    }
}

/// The `KeyValueDB.GetValue` lowering: the ASCII key bytes become the
/// sans-IO `GetValue` frame (the daemon speaks v1 — the served protos
/// carry no version field), and the handler's hit serves as the single
/// empty-keyed `Value` entry.
fn get_value(
    shared: &Shared,
    request: &kv::GetValueRequest,
) -> Result<tonic::Response<kv::GetValueResponse>, Status> {
    let handled = run_proxy(shared, |proxy| {
        proxy.handle(&Request::GetValue(KeyValueRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            key: id_string(&request.key)?,
            value_digest: None,
        }))
    });
    match handled {
        Ok(Response::GetValue(get)) => {
            let response = if get.found {
                kv::GetValueResponse {
                    outcome: kv::get_value_response::Outcome::Success as i32,
                    contents: Some(kv::get_value_response::Contents::Value(kv::Value {
                        entries: std::collections::HashMap::from([(
                            String::new(),
                            get.value_digest.unwrap_or_default().into_bytes(),
                        )]),
                    })),
                }
            } else {
                kv::GetValueResponse {
                    outcome: kv::get_value_response::Outcome::KeyNotFound as i32,
                    contents: None,
                }
            };
            Ok(tonic::Response::new(response))
        }
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(kv::GetValueResponse {
                outcome: kv::get_value_response::Outcome::Error as i32,
                contents: Some(kv::get_value_response::Contents::Error(kv::ResponseError {
                    description: diagnostic_text(&error),
                })),
            })),
        },
    }
}

/// The `KeyValueDB.PutValue` lowering: the `Value` map must carry exactly
/// one entry whose bytes are the ASCII domain-separated digest string (the
/// T2 handler stores one value digest per action key); a multi-entry map
/// refuses in band.
fn put_value(
    shared: &Shared,
    request: &kv::PutValueRequest,
) -> Result<tonic::Response<kv::PutValueResponse>, Status> {
    let lowered = |proxy: &Casproxy| -> CasproxyResult<Response> {
        let key = id_string(&request.key)?;
        let value = request
            .value
            .as_ref()
            .ok_or(CasproxyError::FrameMalformed {
                detail: "PutValue requires a value".to_owned(),
            })?;
        if value.entries.len() != 1 {
            return Err(CasproxyError::FrameMalformed {
                detail: format!(
                    "PutValue carries exactly one entry, got {} (the handler stores one value \
                     digest per action key)",
                    value.entries.len()
                ),
            });
        }
        let digest = String::from_utf8(value.entries.values().next().cloned().unwrap_or_default())
            .map_err(|_| CasproxyError::FrameMalformed {
                detail: "the value entry bytes are not the ASCII digest string".to_owned(),
            })?;
        proxy.handle(&Request::PutValue(KeyValueRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            key,
            value_digest: Some(digest),
        }))
    };
    let handled = run_proxy(shared, lowered);
    match handled {
        Ok(Response::PutValue(_)) => Ok(tonic::Response::new(kv::PutValueResponse { error: None })),
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(kv::PutValueResponse {
                error: Some(kv::ResponseError {
                    description: diagnostic_text(&error),
                }),
            })),
        },
    }
}

/// The `CASDBService.Get` lowering: the id bytes become the sans-IO `Get`
/// frame; the hit serves the blob (the T2 handler's reference shape).
fn cas_get(
    shared: &Shared,
    request: &cas::CasGetRequest,
) -> Result<tonic::Response<cas::CasGetResponse>, Status> {
    let handled = run_proxy(shared, |proxy| {
        proxy.handle(&Request::Get(CasRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            digest: cas_id_string(request.cas_id.as_ref())?,
            blob_hex: None,
            references: Vec::new(),
        }))
    });
    match handled {
        Ok(Response::Get(get)) => Ok(tonic::Response::new(get_response(get))),
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(cas::CasGetResponse {
                outcome: cas::cas_get_response::Outcome::Error as i32,
                contents: Some(cas::cas_get_response::Contents::Error(refusal_error(
                    &error,
                ))),
            })),
        },
    }
}

/// The `CASDBService.Put` lowering: the server assigns the id — the
/// canonical object hash is the digest of the blob bytes followed by each
/// reference id's bytes, in order — and the sans-IO `Put` frame records
/// the id → content mapping with the references.
fn cas_put(
    shared: &Shared,
    request: &cas::CasPutRequest,
) -> Result<tonic::Response<cas::CasPutResponse>, Status> {
    let (digest, blob_hex, references) = match prepare_put(request) {
        Ok(prepared) => prepared,
        Err(error) => return Ok(put_refusal(&error)),
    };
    let handled = run_proxy(shared, |proxy| {
        proxy.handle(&Request::Put(CasRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            digest: digest.clone(),
            blob_hex: Some(blob_hex),
            references: references.clone(),
        }))
    });
    match handled {
        Ok(Response::Put(_)) => Ok(tonic::Response::new(cas::CasPutResponse {
            contents: Some(cas::cas_put_response::Contents::CasId(cas::CasDataId {
                id: digest.into_bytes(),
            })),
        })),
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(cas::CasPutResponse {
                contents: Some(cas::cas_put_response::Contents::Error(refusal_error(
                    &error,
                ))),
            })),
        },
    }
}

/// The canonical `Put` preparation: the object's blob bytes, the
/// server-assigned id (the blob-then-references digest) and the reference
/// digest strings.
fn prepare_put(request: &cas::CasPutRequest) -> CasproxyResult<(String, String, Vec<String>)> {
    let object = request.data.as_ref().ok_or(CasproxyError::FrameMalformed {
        detail: "Put requires data".to_owned(),
    })?;
    let blob = object_blob_bytes(object.blob.as_ref())?;
    let mut canonical = blob.clone();
    let mut references = Vec::with_capacity(object.references.len());
    for reference in &object.references {
        let digest = id_string(&reference.id)?;
        canonical.extend_from_slice(reference.id.as_slice());
        references.push(digest);
    }
    let hex = hbr_cas::Digest::of_bytes(&canonical).to_hex();
    Ok((
        format!("{OBJECT_PREFIX}{hex}"),
        hex_lower(&blob),
        references,
    ))
}

/// The in-band refusal a failed `Put` preparation becomes.
fn put_refusal(error: &CasproxyError) -> tonic::Response<cas::CasPutResponse> {
    tonic::Response::new(cas::CasPutResponse {
        contents: Some(cas::cas_put_response::Contents::Error(refusal_error(error))),
    })
}

/// The `CASDBService.Load` lowering: a blob-kind id only (the T2
/// handler's kind gate), served as `CASBlob` bytes.
fn cas_load(
    shared: &Shared,
    request: &cas::CasLoadRequest,
) -> Result<tonic::Response<cas::CasLoadResponse>, Status> {
    let handled = run_proxy(shared, |proxy| {
        proxy.handle(&Request::Load(CasRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            digest: cas_id_string(request.cas_id.as_ref())?,
            blob_hex: None,
            references: Vec::new(),
        }))
    });
    match handled {
        Ok(Response::Get(get)) => Ok(tonic::Response::new(load_response(get))),
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(cas::CasLoadResponse {
                outcome: cas::cas_load_response::Outcome::Error as i32,
                contents: Some(cas::cas_load_response::Contents::Error(refusal_error(
                    &error,
                ))),
            })),
        },
    }
}

/// The `CASDBService.Save` lowering: the server assigns the content id —
/// the store's digest of the blob bytes, domain-separated — and the
/// sans-IO `Save` frame stores the blob under it.
fn cas_save(
    shared: &Shared,
    request: &cas::CasSaveRequest,
) -> Result<tonic::Response<cas::CasSaveResponse>, Status> {
    let (digest, blob_hex) = match prepare_save(request) {
        Ok(prepared) => prepared,
        Err(error) => {
            return Ok(tonic::Response::new(cas::CasSaveResponse {
                contents: Some(cas::cas_save_response::Contents::Error(refusal_error(
                    &error,
                ))),
            }));
        }
    };
    let handled = run_proxy(shared, |proxy| {
        proxy.handle(&Request::Save(CasRequest {
            version: crate::proto::PROTO_VERSION.to_owned(),
            digest: digest.clone(),
            blob_hex: Some(blob_hex),
            references: Vec::new(),
        }))
    });
    match handled {
        Ok(Response::Put(_)) => Ok(tonic::Response::new(cas::CasSaveResponse {
            contents: Some(cas::cas_save_response::Contents::CasId(cas::CasDataId {
                id: digest.into_bytes(),
            })),
        })),
        Ok(_) => Err(Status::internal("the handler answered the wrong shape")),
        Err(error) => match &error {
            CasproxyError::StoreFailed { .. } => Err(store_status(&error)),
            _ => Ok(tonic::Response::new(cas::CasSaveResponse {
                contents: Some(cas::cas_save_response::Contents::Error(refusal_error(
                    &error,
                ))),
            })),
        },
    }
}

/// The canonical `Save` preparation: the server-assigned content id (the
/// store's digest of the blob bytes, domain-separated) and the lowercase
/// blob hex the sans-IO frame carries.
fn prepare_save(request: &cas::CasSaveRequest) -> CasproxyResult<(String, String)> {
    let blob = request.data.as_ref().ok_or(CasproxyError::FrameMalformed {
        detail: "Save requires data".to_owned(),
    })?;
    let bytes = object_blob_bytes(blob.blob.as_ref())?;
    let hex = hbr_cas::Digest::of_bytes(&bytes).to_hex();
    Ok((format!("{BLOB_PREFIX}{hex}"), hex_lower(&bytes)))
}

/// The id string a request's `cas_id` carries (the daemon's id-bytes
/// contract).
fn cas_id_string(cas_id: Option<&cas::CasDataId>) -> CasproxyResult<String> {
    let id = cas_id.ok_or(CasproxyError::FrameMalformed {
        detail: "the request requires a cas_id".to_owned(),
    })?;
    id_string(&id.id)
}

/// The blob bytes a request's blob field carries (`Data` contents only —
/// the daemon never serves or accepts the file-path shape).
fn object_blob_bytes(blob: Option<&cas::CasBytes>) -> CasproxyResult<Vec<u8>> {
    match blob {
        Some(cas::CasBytes {
            contents: Some(cas::cas_bytes::Contents::Data(bytes)),
        }) => Ok(bytes.clone()),
        _ => Err(CasproxyError::FrameMalformed {
            detail: "the blob must carry raw bytes".to_owned(),
        }),
    }
}

/// The wire `Get` response a sans-IO hit or miss becomes (the T2
/// handler's shape: the blob is served, the recorded references stay in
/// the mapping index).
fn get_response(get: crate::proto::GetResponse) -> cas::CasGetResponse {
    if get.found {
        let bytes = get
            .blob_hex
            .and_then(|hex| crate::proto::decode_hex(&hex).ok())
            .unwrap_or_default();
        cas::CasGetResponse {
            outcome: cas::cas_get_response::Outcome::Success as i32,
            contents: Some(cas::cas_get_response::Contents::Data(cas::CasObject {
                blob: Some(cas::CasBytes {
                    contents: Some(cas::cas_bytes::Contents::Data(bytes)),
                }),
                references: Vec::new(),
            })),
        }
    } else {
        cas::CasGetResponse {
            outcome: cas::cas_get_response::Outcome::ObjectNotFound as i32,
            contents: None,
        }
    }
}

/// The wire `Load` response a sans-IO hit or miss becomes.
fn load_response(get: crate::proto::GetResponse) -> cas::CasLoadResponse {
    if get.found {
        let bytes = get
            .blob_hex
            .and_then(|hex| crate::proto::decode_hex(&hex).ok())
            .unwrap_or_default();
        cas::CasLoadResponse {
            outcome: cas::cas_load_response::Outcome::Success as i32,
            contents: Some(cas::cas_load_response::Contents::Data(cas::CasBlob {
                blob: Some(cas::CasBytes {
                    contents: Some(cas::cas_bytes::Contents::Data(bytes)),
                }),
            })),
        }
    } else {
        cas::CasLoadResponse {
            outcome: cas::cas_load_response::Outcome::ObjectNotFound as i32,
            contents: None,
        }
    }
}

/// The HM-62 daemon: the bound Unix-socket server (ADR-0024 §"Decision" 3).
/// [`LlvmCacheServer::bind`] opens the real [`Casproxy`] over the cache
/// dir, binds the socket and serves until dropped; `Drop` shuts the
/// server down, joins its thread and removes the socket file (the
/// leak-test pattern).
pub struct LlvmCacheServer {
    socket: PathBuf,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LlvmCacheServer {
    /// Binds the daemon's Unix-socket gRPC server over the real proxy the
    /// `cache_dir` opens. An existing socket path fails the bind (the
    /// daemon never unlinks another process's socket).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the proxy cannot open the real
    /// store; [`CasproxyError::FrameMalformed`] when the bind or the
    /// server thread fails.
    pub fn bind(socket: &Path, cache_dir: &Path) -> CasproxyResult<Self> {
        let proxy = Casproxy::open(cache_dir)?;
        let shared: Shared = Arc::new(Mutex::new(proxy));
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let socket_path = socket.to_path_buf();
        let handle = std::thread::Builder::new()
            .name("hbr-casproxy-llvm-daemon".to_owned())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    let _ = ready_tx.send(Err("the daemon runtime cannot start".to_owned()));
                    return;
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::UnixListener::bind(&socket_path) {
                        Ok(listener) => listener,
                        Err(error) => {
                            let _ = ready_tx
                                .send(Err(format!("bind {}: {error}", socket_path.display())));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(()));
                    let routes = tonic::service::Routes::default()
                        .add_service(KeyValueDbSvc::new(Arc::clone(&shared)))
                        .add_service(CasDbSvc::new(shared));
                    let server = Server::builder()
                        .add_routes(routes)
                        .serve_with_incoming(UnixListenerStream::new(listener));
                    tokio::select! {
                        _ = shutdown_rx => {}
                        result = server => { let _ = result; }
                    }
                });
            })
            .map_err(|source| CasproxyError::FrameMalformed {
                detail: format!("spawn the daemon thread: {source}"),
            })?;
        ready_rx
            .recv()
            .map_err(|_| CasproxyError::FrameMalformed {
                detail: "the daemon did not report its bind".to_owned(),
            })?
            .map_err(|detail| CasproxyError::FrameMalformed { detail })?;
        Ok(Self {
            socket: socket.to_path_buf(),
            shutdown: Some(shutdown_tx),
            handle: Some(handle),
        })
    }

    /// The bound socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket
    }
}

impl Drop for LlvmCacheServer {
    fn drop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The real tonic client over the real Unix domain socket the daemon
/// bound (the Linux-provable half of the A2 exchange: a REAL gRPC client,
/// not a mirror — the `xcodebuild` half is the T3 macOS lane, C.7). The
/// client owns its runtime (the channel's tower buffer worker outlives
/// each call) and exposes the six RPC verbs as synchronous calls.
pub struct LlvmCacheClient {
    runtime: tokio::runtime::Runtime,
    channel: tonic::transport::Channel,
}

impl LlvmCacheClient {
    /// Connects over the socket path. The authority is a fixed
    /// placeholder — the UDS connector ignores it.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::FrameMalformed`] when the runtime or the channel
    /// cannot start (the socket is not listening).
    pub fn connect(socket: &Path) -> CasproxyResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|source| CasproxyError::FrameMalformed {
                detail: format!("the client runtime cannot start: {source}"),
            })?;
        let socket_path = socket.to_path_buf();
        let channel = runtime
            .block_on(async move {
                tonic::transport::Endpoint::from_static("http://hbr.casproxy.llvm")
                    .connect_with_connector(tower::service_fn(
                        move |_: tonic::codegen::http::Uri| {
                            let path = socket_path.clone();
                            async move {
                                tokio::net::UnixStream::connect(path)
                                    .await
                                    .map(hyper_util::rt::TokioIo::new)
                            }
                        },
                    ))
                    .await
            })
            .map_err(|source| CasproxyError::FrameMalformed {
                detail: format!("connect {}: {source}", socket.display()),
            })?;
        Ok(Self { runtime, channel })
    }

    /// The `KeyValueDB.GetValue` call (the hit serves the action value).
    ///
    /// # Errors
    ///
    /// [`CasproxyError::StoreFailed`] when the transport fails (an
    /// in-band refusal answers `Ok` with the error contents).
    pub fn get_value(&self, key: Vec<u8>) -> CasproxyResult<kv::GetValueResponse> {
        self.unary(KV_GET_VALUE_PATH, kv::GetValueRequest { key })
    }

    /// The `KeyValueDB.PutValue` call (the daemon's contract: one entry
    /// whose bytes are the domain-separated digest string).
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn put_value(
        &self,
        key: Vec<u8>,
        value_digest: String,
    ) -> CasproxyResult<kv::PutValueResponse> {
        self.unary(
            KV_PUT_VALUE_PATH,
            kv::PutValueRequest {
                key,
                value: Some(kv::Value {
                    entries: std::collections::HashMap::from([(
                        String::new(),
                        value_digest.into_bytes(),
                    )]),
                }),
            },
        )
    }

    /// The `KeyValueDB.PutValue` call with the raw `Value` map (the
    /// multi-entry refusal contract is the daemon's to prove).
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn put_value_multi(
        &self,
        key: Vec<u8>,
        entries: std::collections::HashMap<String, Vec<u8>>,
    ) -> CasproxyResult<kv::PutValueResponse> {
        self.unary(
            KV_PUT_VALUE_PATH,
            kv::PutValueRequest {
                key,
                value: Some(kv::Value { entries }),
            },
        )
    }

    /// The `CASDBService.Save` call (the daemon assigns the content id).
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn save_blob(&self, bytes: Vec<u8>) -> CasproxyResult<cas::CasSaveResponse> {
        self.unary(
            CAS_SAVE_PATH,
            cas::CasSaveRequest {
                data: Some(cas::CasBlob {
                    blob: Some(cas::CasBytes {
                        contents: Some(cas::cas_bytes::Contents::Data(bytes)),
                    }),
                }),
            },
        )
    }

    /// The `CASDBService.Load` call (a blob-kind id).
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn load(&self, id: Vec<u8>, write_to_disk: bool) -> CasproxyResult<cas::CasLoadResponse> {
        self.unary(
            CAS_LOAD_PATH,
            cas::CasLoadRequest {
                cas_id: Some(cas::CasDataId { id }),
                write_to_disk,
            },
        )
    }

    /// The `CASDBService.Put` call (the daemon assigns the object id).
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn put_object(
        &self,
        blob: Vec<u8>,
        references: Vec<Vec<u8>>,
    ) -> CasproxyResult<cas::CasPutResponse> {
        self.unary(
            CAS_PUT_PATH,
            cas::CasPutRequest {
                data: Some(cas::CasObject {
                    blob: Some(cas::CasBytes {
                        contents: Some(cas::cas_bytes::Contents::Data(blob)),
                    }),
                    references: references
                        .into_iter()
                        .map(|id| cas::CasDataId { id })
                        .collect(),
                }),
            },
        )
    }

    /// The `CASDBService.Get` call.
    ///
    /// # Errors
    ///
    /// As [`LlvmCacheClient::get_value`].
    pub fn get(&self, id: Vec<u8>, write_to_disk: bool) -> CasproxyResult<cas::CasGetResponse> {
        self.unary(
            CAS_GET_PATH,
            cas::CasGetRequest {
                cas_id: Some(cas::CasDataId { id }),
                write_to_disk,
            },
        )
    }

    /// One unary exchange over the channel (the hand-written client glue:
    /// real tonic codec, real path, real status mapping).
    fn unary<Req, Res>(&self, path: &'static str, request: Req) -> CasproxyResult<Res>
    where
        Req: prost::Message + Default + 'static,
        Res: prost::Message + Default + 'static,
    {
        self.runtime.block_on(async {
            let mut grpc: tonic::client::Grpc<tonic::transport::Channel> =
                tonic::client::Grpc::new(self.channel.clone());
            grpc.ready()
                .await
                .map_err(|source| CasproxyError::StoreFailed {
                    detail: format!("the gRPC channel is not ready: {source}"),
                })?;
            let codec: tonic_prost::ProstCodec<Req, Res> = tonic_prost::ProstCodec::default();
            grpc.unary(
                tonic::Request::new(request),
                tonic::codegen::http::uri::PathAndQuery::from_static(path),
                codec,
            )
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| CasproxyError::StoreFailed {
                detail: format!("{path}: {status}"),
            })
        })
    }
}
