//! `hbr-casproxy` — the LLVM `RemoteCacheProto` compile-cache proxy for
//! hobereau (HM-62, ADR-0024). Lets teams that stay on Xcode use hobereau's
//! cache: a local service speaking the compilation-cache remote service
//! protocol, backed by the real [`hbr_cas`] store.
//!
//! Slice a (this crate's first slice) lands the **T2-provable protocol
//! seam** (ADR-0024 §"Consequences"): a sans-IO request/response decoder
//! for the `KeyValueDB` + `CASDBService` + `SetSession` frames, backed by
//! the real [`hbr_cas::ActionCache`] (the action cache) and
//! [`hbr_cas::CasStore`] (the content-addressed blob store), rejecting
//! unknown protocol versions with a typed [`CasproxyError`] (HM-62 A1:
//! "The proxy answers the recorded request/response frames from the
//! protocol fixtures (T2) and rejects unknown protocol versions with a
//! typed diagnostic."). The real gRPC server over a Unix socket and the
//! real `xcodebuild` exchange are the T3 macOS-only parts (the
//! `corpus`-feature-gated, `#[ignore]`d tests that ride
//! `.github/workflows/macos.yml`).
//!
//! The decoder mirrors `fixtures/casproxy/protocol-frames.yaml` exactly:
//! the `version` field every request carries, the hex action key the
//! `KeyValueDB` keys on, and the domain-separated
//! `cas-build-cache:blob:v1:`/`cas-build-cache:object:v1:` digest the
//! `CASDBService` keys on (the `CASBuildCache` server's domain separation,
//! ADR-0024 §"Method and evidence").
//!
//! Plan pins carried by this crate:
//! - HM-62 A1: "The proxy answers the recorded request/response frames
//!   from the protocol fixtures (T2) and rejects unknown protocol versions
//!   with a typed diagnostic."
//! - HM-62 A4: "Proxy storage is the hbr-cas store; GC and quota apply."
//!
//! The `hobereau cas proxy`, `hobereau cas gc` and `hobereau xcode-env` CLI
//! surfaces live in `hbr-cli` (the additive A.11 surface); this crate owns
//! the protocol noun the CLI drives.

#![deny(missing_docs)]

mod error;
mod http;
mod metrics;
mod proto;
mod quota;
mod reapi;
mod remote_cache;
mod store;
mod token;

pub use error::{CasproxyError, CasproxyResult};
/// The mark-sweep report the proxy's [`Casproxy::gc`] returns, re-exported
/// from `hbr-cas` (HM-10) so the casproxy public API is self-contained.
pub use hbr_cas::SweepReport;
pub use metrics::MetricsCounters;
pub use proto::{
    BLOB_PREFIX, CasDigestKind, CasRequest, GetResponse, GetValueResponse, KeyValueRequest,
    OBJECT_PREFIX, PROTO_VERSION, PutResponse, PutValueResponse, Request, Response,
    SetSessionRequest, SetSessionResponse, accept_version, decode_hex, methods,
    validate_action_key, validate_cas_digest,
};
pub use quota::{EvictionReport, LruIndex, PinWindow, ReapiQuota};
pub use reapi::ReapiCasServer;
/// The LLVM `RemoteCacheProto` gRPC daemon (HM-62, ADR-0024 §"Decision" 3):
/// the real tonic server over the real Unix domain socket and the real
/// tonic client that speaks the real protos' wire schema.
pub use remote_cache::{LlvmCacheClient, LlvmCacheServer, cas, kv};
pub use store::{Casproxy, Quota};
pub use token::TokenGuard;
