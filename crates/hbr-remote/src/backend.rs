//! The backend seam (ADR-0030 decision 4): every remote cache lane — the
//! gRPC REAPI client (tonic, later slice) and the http(s) bazel-remote
//! lane ([`crate::http::HttpCasBackend`]) — implements this trait, and the
//! cache facade ([`crate::facade::RemoteCache`]) is written against it.
//! The seam carries the negotiated digest function plus the three blob
//! verbs the HM-97 scope line names for the cache path; the
//! `ActionCache` and `ByteStream` verbs join with their slices.

use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::RemoteResult;
use crate::reapi::build::bazel::remote::execution::v2 as reapi;

/// One remote CAS backend.
pub trait BlobBackend: Send + Sync {
    /// The digest function this backend keys on — the negotiation outcome
    /// (Capabilities for the gRPC lane, the configured function for the
    /// HTTP lane, ADR-0030 decision 4).
    fn digest_function(&self) -> DigestFunction;

    /// Fetches one blob by its remote key (`hash_hex` plus the size the
    /// caller's metadata carries). `Ok(None)` is an honest miss; an
    /// unreachable backend is the typed `HBR-1901` refusal (the facade
    /// degrades to local-only on exactly that variant, HM-97 A3).
    ///
    /// # Errors
    ///
    /// [`crate::error::RemoteError::BackendUnreachable`] when the wire fails;
    /// [`crate::error::RemoteError::ResponseInvalid`] when the answer is outside the
    /// documented protocol shape.
    fn fetch(&self, hash_hex: &str, size: u64) -> RemoteResult<Option<Vec<u8>>>;

    /// Asks whether the backend holds one blob. A `true` answer is a
    /// hint, never a guarantee: the fetch still verifies content (A1).
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    fn contains(&self, hash_hex: &str, size: u64) -> RemoteResult<bool>;

    /// Uploads one blob under its remote key. Idempotent backends accept
    /// a re-put of identical bytes silently (the bazel-remote REST shape
    /// does); the caller always sends the verified bytes.
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    fn put(&self, hash_hex: &str, bytes: &[u8]) -> RemoteResult<()>;

    /// The `ActionCache` read verb (HM-129 slice j): the stored action
    /// result under the action digest, or `None` for the documented
    /// miss. The default is the honest cache-less lane (a lane that
    /// carries no action cache never finds an entry); the gRPC REAPI
    /// lane overrides it with its real `ActionCache` client.
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    fn get_action_result(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        let _ = action_digest;
        Ok(None)
    }

    /// The `ActionCache` write verb (HM-129 slice j): stores the action
    /// result under the action digest. The default cache-less lane
    /// stores nothing (the action still ran and its result is returned;
    /// the cache is optional per REAPI).
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    fn update_action_result(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
    ) -> RemoteResult<()> {
        let _ = (action_digest, result);
        Ok(())
    }
}
