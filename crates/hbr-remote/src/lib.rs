//! `hbr-remote` — the REAPI cache client for hobereau (HM-97; ADR-0010
//! decision D10, ADR-0030 for the digest-function decision).
//!
//! The row's goal line: "Share cache across machines through REAPI (and
//! bazel-remote style HTTP), always content-verified." Slice a lands the
//! digest-function vocabulary and negotiation (spike S8's recorded
//! decision), the persisted BLAKE3↔SHA-256 mapping, the backend seam and
//! the first real lane (the bazel-remote-style HTTP client over real
//! TCP), and the local-then-remote cache facade with the verified fetch,
//! quarantine and journaled outage degradation. The gRPC (tonic REAPI)
//! lane — `Capabilities`, `ContentAddressableStorage`, `ByteStream`,
//! `ActionCache` — and the recorded REAPI wire fixtures of pin A5 ride
//! their slices; the async-upload and retry/timeout policies likewise.
//!
//! The seams:
//!
//! - [`digest::DigestFunction`]: the REAPI subset hobereau speaks
//!   (SHA256 = 1, BLAKE3 = 9) and the negotiation decision.
//! - [`backend::BlobBackend`]: the lane seam the gRPC and HTTP backends
//!   implement.
//! - [`http::HttpCasBackend`]: the http(s) lane — a hand-rolled HTTP/1.1
//!   client over a real `TcpStream` (no new dependency, the HM-95
//!   precedent).
//! - [`mapping::DigestMap`]: the persisted digest map under the cache
//!   root.
//! - [`facade::RemoteCache`]: local-then-remote lookup, verified
//!   materialization, quarantine, journaled degradation.
//! - [`mock_cas::MockHttpCas`]: the pin's in-process reference server
//!   (T2) — a real `TcpListener` speaking the documented server half.
//! - [`policy::CacheMode`] + [`policy::WriteGate`] (HM-98): the modes
//!   read|write|readwrite|off and the CI-ref-aware write gate — the
//!   refused direction issues no RPC at all (A1).
//! - [`trust`]: the poisoning defense (HM-98 A2) — writer-signed action
//!   results (keyed BLAKE3 over the canonical bytes, riding
//!   `auxiliary_metadata` on the wire), the toolchain-fingerprint
//!   namespaces, the enforcement option (strict / deterministic
//!   sampling), quarantine and the journaled poisoning suspects.
//! - [`auth`]: the credentials via the secrets layer (HM-98 A3) —
//!   bearer tokens and the OIDC client (acquire + refresh through the
//!   explicit transport seam), the tokens reaching logs only scrubbed.
//! - [`audit::MetadataAudit`]: the uploaded-metadata scan (HM-98 A4) —
//!   no absolute paths, usernames or registered secrets travel.
//!
//! Honesty note: the sandbox has no macOS host and no live REAPI server;
//! the T2 lane exercises the real wire bytes end to end against the
//! reference server, and the real servers (`bazel-remote`, `NativeLink`,
//! Buildbarn) are the T3 corpus lane (`#[ignore]` + feature-gated, CI
//! owned), per A.12.

pub mod action;
pub mod audit;
pub mod auth;
pub mod autoscaler;
pub mod backend;
pub mod digest;
pub mod error;
pub mod exec;
pub mod facade;
pub mod grpc;
pub mod http;
pub mod image;
pub mod mapping;
pub mod merkle;
pub mod mock_cas;
pub mod mock_reapi;
pub mod policy;
pub mod pool;
pub mod reapi;
mod rpc_server;
pub mod runner;
pub mod sandbox;
pub mod trust;
pub mod worker;
pub mod worker_serve;
pub mod worker_server;

pub use action::ActionSpec;
pub use audit::MetadataAudit;
pub use auth::{
    AuthScheme, CredentialProvider, HttpTokenTransport, MtlsIdentity, OidcClient, OidcConfig,
    TokenResponse, TokenTransport,
};
pub use autoscaler::{PoolState, QueueDepth, Scale, ScaleDecision, ScalePolicy, decide};
pub use backend::BlobBackend;
pub use digest::{DigestFunction, RemoteDigest};
pub use error::{RemoteError, RemoteResult};
pub use exec::{
    ExecutionOutcome, PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT, RemoteExecutor,
};
pub use facade::{
    FetchOutcome, PingVerdict, PushOutcome, RemoteCache, RemoteStats, RemoteStatsSnapshot,
    RemoteStatus, VerifyReport,
};
pub use grpc::{GrpcCasBackend, UploadReport};
pub use http::HttpCasBackend;
pub use image::{DeclaredFingerprint, ImageVerdict, recipe_verdict};
pub use mapping::DigestMap;
pub use merkle::MerkleTree;
pub use mock_cas::MockHttpCas;
pub use mock_reapi::MockReapiServer;
pub use policy::{CacheMode, WriteGate};
pub use pool::{PoolManager, PoolSpec, WorkerHandle};
pub use sandbox::{SandboxExecution, WorkerSandbox};
pub use trust::{Enforcement, PoisonGuard, SignedEntry, TrustVerdict, TrustedWriters, WriterKey};
pub use worker_serve::{ENROLLMENT_RECORD_SCHEMA, EXECUTION_SCHEMA, STARTUP_SCHEMA};
pub use worker_server::WorkerServer;
