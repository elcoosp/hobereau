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
//!
//! Honesty note: the sandbox has no macOS host and no live REAPI server;
//! the T2 lane exercises the real wire bytes end to end against the
//! reference server, and the real servers (`bazel-remote`, `NativeLink`,
//! Buildbarn) are the T3 corpus lane (`#[ignore]` + feature-gated, CI
//! owned), per A.12.

pub mod action;
pub mod backend;
pub mod digest;
pub mod error;
pub mod facade;
pub mod grpc;
pub mod http;
pub mod mapping;
pub mod mock_cas;
pub mod mock_reapi;
pub mod reapi;

pub use action::ActionSpec;
pub use backend::BlobBackend;
pub use digest::{DigestFunction, RemoteDigest};
pub use error::{RemoteError, RemoteResult};
pub use facade::{FetchOutcome, PushOutcome, RemoteCache};
pub use grpc::GrpcCasBackend;
pub use http::HttpCasBackend;
pub use mapping::DigestMap;
pub use mock_cas::MockHttpCas;
pub use mock_reapi::MockReapiServer;
