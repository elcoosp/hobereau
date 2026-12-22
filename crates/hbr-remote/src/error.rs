//! The typed `hbr-remote` errors, mapped into the registry's `HBR-19xx`
//! block (HM-97, ADR-0030): a backend outage, a quarantined digest
//! mismatch, an invalid wire response, an unreadable digest map, an empty
//! negotiation and a local-store failure are stable diagnostics, never a
//! silent drop (the A.10 contract).

use hbr_cas::CasError;
use hbr_diag::codes::{
    REMOTE_POOL_WORKER_RETIRE_FAILED, REMOTE_POOL_WORKER_START_FAILED, REMOTE_REMOTE_AUTH_INVALID,
    REMOTE_REMOTE_BACKEND_UNREACHABLE, REMOTE_REMOTE_DIGEST_MAP_INVALID,
    REMOTE_REMOTE_DIGEST_MISMATCH, REMOTE_REMOTE_DIGEST_NEGOTIATION_EMPTY,
    REMOTE_REMOTE_ENTRY_FOREIGN_NAMESPACE, REMOTE_REMOTE_EXEC_FAILED, REMOTE_REMOTE_FALLBACK_LOCAL,
    REMOTE_REMOTE_METADATA_AUDIT_FAILED, REMOTE_REMOTE_RESPONSE_INVALID,
    REMOTE_REMOTE_STORE_FAILED, REMOTE_REMOTE_WORKER_UNAVAILABLE,
    REMOTE_REMOTE_WRITER_SIGNATURE_INVALID, REMOTE_WORKER_FINGERPRINT_MISMATCH,
    REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH, REMOTE_WORKER_IMAGE_RECIPE_INVALID,
    REMOTE_WORKER_PROBE_FAILED, REMOTE_WORKER_SANDBOX_ESCAPE, REMOTE_WORKER_SANDBOX_FAILED,
};
use hbr_diag::{Code, Diagnostic};

/// The registry code the runner's A3 fallback journals (`HBR-1914`): a
/// fallback is not a failure, so it rides the journal as a diagnostic
/// event, not an error variant.
pub const FALLBACK_LOCAL_CODE: u16 = REMOTE_REMOTE_FALLBACK_LOCAL;

/// The typed hbr-remote error (HM-97 deliverable): every variant maps to
/// its registry diagnostic via [`RemoteError::diagnostic`].
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// The remote cache backend could not be reached (`HBR-1901`, HM-97
    /// A3): the facade degrades to local-only with one journaled warning,
    /// never a build failure — this variant surfaces to direct backend
    /// users that bypass the facade.
    #[error("the remote cache backend is unreachable: {detail}")]
    BackendUnreachable {
        /// What exactly failed (connect or IO, with the OS reason).
        detail: String,
    },
    /// The fetched bytes do not hash to the digest the server named, or
    /// to the caller's BLAKE3 identity (`HBR-1902`, HM-97 A1): the facade
    /// quarantines the bytes and falls back to the local tier; the typed
    /// error surfaces to direct backend users.
    #[error("the fetched blob does not match its digest: {detail}")]
    DigestMismatch {
        /// Which digest refused the bytes and what mismatched.
        detail: String,
    },
    /// The backend answered outside the documented protocol shape
    /// (`HBR-1903`): a malformed status line, an unexpected status code,
    /// a body that overruns its cap.
    #[error("the remote cache backend sent an invalid response: {detail}")]
    ResponseInvalid {
        /// What exactly failed.
        detail: String,
    },
    /// The persisted digest map under the cache root does not read
    /// (`HBR-1904`, ADR-0030 decision 3): the map is advisory, so the
    /// operator rebuilds it by removal — the facade refuses to guess.
    #[error("the persisted digest mapping does not read: {detail}")]
    DigestMapInvalid {
        /// What exactly failed (parse or IO, with the reason).
        detail: String,
    },
    /// The server advertised no digest function hobereau speaks
    /// (`HBR-1905`, HM-97 A4): the negotiation refuses instead of
    /// guessing a hash the server does not key on.
    #[error("the server advertised no digest function hobereau speaks: {detail}")]
    NegotiationEmpty {
        /// The advertised set the negotiation rejected.
        detail: String,
    },
    /// The local `hbr-cas` store failed during the exchange (`HBR-1906`):
    /// the facade fronts the real store (HM-10), so a read or write
    /// failure is surfaced as a typed refusal, never silently swallowed.
    #[error("the local content store failed during a remote cache exchange: {detail}")]
    StoreFailed {
        /// What exactly failed.
        detail: String,
    },
    /// The action-result writer signature does not verify (`HBR-1908`,
    /// HM-98 A2): the sealing path refuses to sign under an unknown
    /// writer, the enforcement path treats the entry as untrusted.
    #[error("the action-result writer signature does not verify: {detail}")]
    WriterSignatureInvalid {
        /// Which writer failed and why.
        detail: String,
    },
    /// The action-result entry names a foreign namespace (`HBR-1912`,
    /// HM-98 A2's toolchain-fingerprint namespaces): entries are only
    /// trusted inside the namespace that sealed them.
    #[error("the action-result entry names a foreign namespace: {detail}")]
    ForeignNamespace {
        /// The entry's namespace and the guard's.
        detail: String,
    },
    /// The remote cache credential was refused (`HBR-1910`, HM-98 A3):
    /// the exchange stopped before any metadata or blob left the host.
    #[error("the remote cache credential was refused: {detail}")]
    AuthInvalid {
        /// Which credential failed and why.
        detail: String,
    },
    /// The uploaded metadata failed the audit (`HBR-1911`, HM-98 A4):
    /// nothing was uploaded; the metadata carries an absolute path, a
    /// username or a secret.
    #[error("the uploaded metadata failed the audit: {detail}")]
    MetadataAuditFailed {
        /// The violating field and the violation class.
        detail: String,
    },
    /// The remote execution produced no result (`HBR-1913`, HM-99 A3):
    /// the executor answered with a failure (a completed-with-status
    /// execution or an errored operation). The runner treats this as the
    /// fallback trigger when the fallback policy is armed, else the
    /// typed refusal surfaces.
    #[error("the remote execution failed: {detail}")]
    ExecFailed {
        /// What the executor reported (the status message and code).
        detail: String,
    },
    /// No remote worker advertises the fingerprints the action requires
    /// (`HBR-1915`, HM-99 A2): a mismatching worker never selects the
    /// action, so nothing was executed remotely.
    #[error("no remote worker advertises the fingerprints the action requires: {detail}")]
    WorkerUnavailable {
        /// The fingerprints the action required and the pool's verdict.
        detail: String,
    },
    /// The worker agent rejected the action (`HBR-1916`, HM-129 A1): a
    /// required fingerprint platform property disagrees with the
    /// agent's own advertised toolchain or SDK digest. The worker-side
    /// mirror of the pool selector's `HBR-1915`: a mismatching worker
    /// never executes the action.
    #[error("the worker agent rejected the action: {detail}")]
    WorkerFingerprint {
        /// The offending property with both digests (required and
        /// advertised).
        detail: String,
    },
    /// The worker agent could not fingerprint its host (`HBR-1917`,
    /// HM-129 A1): the real `hbr-toolchain` fingerprint walk failed
    /// I/O-wise. The agent never enrolls with a guessed fingerprint.
    #[error("the worker agent could not fingerprint its host: {detail}")]
    WorkerProbe {
        /// The underlying fingerprint diagnostic detail.
        detail: String,
    },
    /// The action names a path outside the worker sandbox (`HBR-1918`,
    /// HM-129 A2): a working directory or output path that escapes the
    /// ephemeral sandbox is an invalid action, refused before any
    /// sandbox exists — never a partial execution.
    #[error("the action names a path outside the worker sandbox: {detail}")]
    WorkerSandboxEscape {
        /// The offending path and which field named it.
        detail: String,
    },
    /// The ephemeral sandbox could not be created or removed
    /// (`HBR-1919`, HM-129 A2): the sandbox contract ("cleaned up
    /// afterwards") is broken, so the failure is typed — never a silent
    /// leak.
    #[error("the ephemeral sandbox could not be created or removed: {detail}")]
    WorkerSandbox {
        /// What exactly failed (create, remove or read, with the path
        /// class and the OS reason).
        detail: String,
    },
    /// The worker image's declared fingerprint manifest is invalid
    /// (`HBR-1920`, HM-129 A4): the manifest is the image's identity
    /// contract and is parsed fail-closed — a wrong schema stamp, an
    /// unknown property name, an unsorted property list, a missing
    /// toolchain fingerprint or a recorded value that is not 64-hex all
    /// refuse before any comparison.
    #[error("the worker image's declared fingerprint manifest is invalid: {detail}")]
    WorkerImageInvalid {
        /// Which rule the manifest broke.
        detail: String,
    },
    /// The image's probe fingerprint does not equal the declared one
    /// (`HBR-1921`, HM-129 A4): a worker image never joins the pool on
    /// an undeclared fingerprint.
    #[error("the worker image's probe fingerprint does not equal the declared one: {detail}")]
    WorkerImageMismatch {
        /// The declared and advertised digests that disagreed.
        detail: String,
    },
    /// The pool could not start a worker for a decided fingerprint
    /// (`HBR-1922`, HM-129 slice f): the autoscaler's decision is only
    /// as good as its actuation — a fingerprint no record provisions, a
    /// launch failure, a worker that dies before its readiness document
    /// or an advertisement that disagrees with the decision all refuse
    /// typed, and no half-started process is left behind.
    #[error("the pool could not start a worker for the decided fingerprint: {detail}")]
    PoolStart {
        /// Why the start failed (the missing record, the launch error,
        /// the pre-readiness exit or the advertisement mismatch).
        detail: String,
    },
    /// The pool could not retire a serving worker (`HBR-1923`, HM-129
    /// slice f): the leak contract ("the pool terminates idle workers")
    /// is broken, so the failure is typed — never a silent orphan
    /// process.
    #[error("the pool could not retire a serving worker: {detail}")]
    PoolRetire {
        /// Which worker (serial, pid) failed to terminate or reap, and
        /// the OS reason.
        detail: String,
    },
}

/// A convenience alias.
pub type RemoteResult<T> = Result<T, RemoteError>;

impl RemoteError {
    /// The registry diagnostic for this error (A.10: stable codes; the
    /// remediation never names an absolute path).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::BackendUnreachable { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_BACKEND_UNREACHABLE),
                format!("the remote cache backend is unreachable: {detail}"),
                "the cache degrades to local-only and journals one warning per outage, so \
                 the build continues without the remote tier; check the backend host and \
                 port in the configuration, restart or re-provision the server and rerun \
                 the build to restore remote hits",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::DigestMismatch { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_DIGEST_MISMATCH),
                format!("the fetched blob does not match its digest: {detail}"),
                "the offending bytes were written under the quarantine directory and never \
                 entered the content store, and the build fell back to the local tier; \
                 rerun the build after the server operator has repaired or purged the \
                 poisoned entry",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::ResponseInvalid { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_RESPONSE_INVALID),
                format!("the remote cache backend sent an invalid response: {detail}"),
                "the backend answered outside the documented protocol shape (status line, \
                 headers or body framing); compare the server version with the recorded \
                 protocol fixtures and correct the backend or proxy configuration before \
                 retrying",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::DigestMapInvalid { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_DIGEST_MAP_INVALID),
                format!("the persisted digest mapping does not read: {detail}"),
                "the mapping is advisory and every entry is recomputed on the next push or \
                 fetch, so remove the unreadable digest map from the cache directory and \
                 rerun the build to rebuild it",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::NegotiationEmpty { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_DIGEST_NEGOTIATION_EMPTY),
                format!("the server advertised no digest function hobereau speaks: {detail}"),
                "the client negotiates sha256 and blake3 only; configure the server to \
                 advertise one of those digest functions in its capabilities or point the \
                 configuration at a backend that does",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::StoreFailed { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_STORE_FAILED),
                format!("the local content store failed during a remote cache exchange: {detail}"),
                "the facade fronts the real hbr-cas store (HM-10); check the cache \
                 directory permissions and free space, then re-issue the exchange",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WriterSignatureInvalid { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_WRITER_SIGNATURE_INVALID),
                format!("the action-result writer signature does not verify: {detail}"),
                "the entry is treated as untrusted under the enforcement policy; confirm the \
                 writer is registered in the trust store and its key matches the one that \
                 sealed the entry before re-uploading",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::ForeignNamespace { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_ENTRY_FOREIGN_NAMESPACE),
                format!("the action-result entry names a foreign namespace: {detail}"),
                "entries are only trusted inside the toolchain fingerprint namespace that \
                 sealed them; rebuild with the matching toolchain or re-seal the entry under \
                 the current namespace",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::AuthInvalid { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_AUTH_INVALID),
                format!("the remote cache credential was refused: {detail}"),
                "the exchange stopped before any metadata or blob left the host; renew the \
                 credential or the oidc grant, then re-issue the exchange",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::MetadataAuditFailed { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_METADATA_AUDIT_FAILED),
                format!("the uploaded metadata failed the audit: {detail}"),
                "nothing was uploaded; strip the absolute paths, usernames or secrets from \
                 the metadata the build records, then re-issue the exchange",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::ExecFailed { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_EXEC_FAILED),
                format!("the remote execution failed: {detail}"),
                "the action produced no result; check the executor's health and the \
                 action's resource requirements, then re-issue the action when a worker \
                 is available (the armed fallback policy journals the local takeover \
                 instead)",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerUnavailable { detail } => Diagnostic::new(
                Code::new(REMOTE_REMOTE_WORKER_UNAVAILABLE),
                format!(
                    "no remote worker advertises the fingerprints the action requires: \
                     {detail}"
                ),
                "a mismatching worker never selects the action; enroll a worker whose \
                 toolchain and sdk fingerprints match the action's platform properties, \
                 then re-issue the action",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerFingerprint { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_FINGERPRINT_MISMATCH),
                format!("the worker agent rejected the action: {detail}"),
                "the worker agent never executes an action whose required platform \
                 properties disagree with its own advertised toolchain or sdk \
                 fingerprint; dispatch the action to a worker whose fingerprints \
                 match, or re-probe the pool after the toolchain moved",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerProbe { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_PROBE_FAILED),
                format!("the worker agent could not fingerprint its host: {detail}"),
                "the agent never enrolls with a guessed fingerprint; repair the \
                 toolchain or sdk tree the probe walks (permissions, missing files), \
                 then re-enroll the worker",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerSandboxEscape { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_SANDBOX_ESCAPE),
                format!("the action names a path outside the worker sandbox: {detail}"),
                "the action was refused before any sandbox existed and nothing \
                 executed; fix the action's working directory and output paths to \
                 be relative paths inside the input root, then re-issue the action",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerSandbox { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_SANDBOX_FAILED),
                format!("the ephemeral sandbox could not be created or removed: {detail}"),
                "the worker's ephemeral-sandbox contract is broken (the leak gate \
                 would fail); check the sandbox root's permissions and free space, \
                 remove any leftover hbr-sandbox-* directory, then re-enroll the \
                 worker",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerImageInvalid { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_IMAGE_RECIPE_INVALID),
                format!("the worker image's declared fingerprint manifest is invalid: {detail}"),
                "the manifest is the image's identity contract and is parsed fail-closed; \
                 fix the schema stamp, sort the properties, or record a 64-hex digest, \
                 then re-run the image lane",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::WorkerImageMismatch { detail } => Diagnostic::new(
                Code::new(REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH),
                format!(
                    "the worker image's probe fingerprint does not equal the declared \
                     one: {detail}"
                ),
                "a worker image never joins the pool on an undeclared fingerprint; \
                 rebuild the image from the reference recipe under the \
                 tools/worker-image directory, or update the declared manifest only \
                 when the pinned base or toolchain intentionally moved",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::PoolStart { detail } => Diagnostic::new(
                Code::new(REMOTE_POOL_WORKER_START_FAILED),
                format!("the pool could not start a worker for the decided fingerprint: {detail}"),
                "the pool never enrolls a worker with a guessed fingerprint and never \
                 leaves a half-started process behind; provision the fingerprint's \
                 worker-enrollment-record-v1 record in the pool spec (the nightly \
                 probe posts the records), or repair the worker binary's launch \
                 environment, then re-reconcile",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
            Self::PoolRetire { detail } => Diagnostic::new(
                Code::new(REMOTE_POOL_WORKER_RETIRE_FAILED),
                format!("the pool could not retire a serving worker: {detail}"),
                "the pool's leak contract requires every retired worker reaped; inspect \
                 the stuck process the diagnostic names, terminate it if needed, then \
                 re-reconcile so the pool state matches the autoscaler's target",
            )
            .with_context("origin", "hbr-remote")
            .with_context("detail", detail.as_str()),
        }
    }
}

/// The local store's typed failure rides through as the `HBR-1906`
/// variant: the facade fronts the real `hbr-cas` store (HM-10), and a
/// store read or write failure must surface, never be swallowed.
impl From<CasError> for RemoteError {
    fn from(source: CasError) -> Self {
        Self::StoreFailed {
            detail: source.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `HBR-19xx` variant renders the registry's message template
    /// and carries the remediation (A.10; the HM-62 mapping pattern).
    #[test]
    fn every_variant_maps_its_registry_code() {
        let cases = [
            (
                RemoteError::BackendUnreachable { detail: "x".into() },
                REMOTE_REMOTE_BACKEND_UNREACHABLE,
            ),
            (
                RemoteError::DigestMismatch { detail: "x".into() },
                REMOTE_REMOTE_DIGEST_MISMATCH,
            ),
            (
                RemoteError::ResponseInvalid { detail: "x".into() },
                REMOTE_REMOTE_RESPONSE_INVALID,
            ),
            (
                RemoteError::DigestMapInvalid { detail: "x".into() },
                REMOTE_REMOTE_DIGEST_MAP_INVALID,
            ),
            (
                RemoteError::NegotiationEmpty { detail: "x".into() },
                REMOTE_REMOTE_DIGEST_NEGOTIATION_EMPTY,
            ),
            (
                RemoteError::StoreFailed { detail: "x".into() },
                REMOTE_REMOTE_STORE_FAILED,
            ),
            (
                RemoteError::WriterSignatureInvalid { detail: "x".into() },
                REMOTE_REMOTE_WRITER_SIGNATURE_INVALID,
            ),
            (
                RemoteError::ForeignNamespace { detail: "x".into() },
                REMOTE_REMOTE_ENTRY_FOREIGN_NAMESPACE,
            ),
            (
                RemoteError::AuthInvalid { detail: "x".into() },
                REMOTE_REMOTE_AUTH_INVALID,
            ),
            (
                RemoteError::MetadataAuditFailed { detail: "x".into() },
                REMOTE_REMOTE_METADATA_AUDIT_FAILED,
            ),
            (
                RemoteError::ExecFailed { detail: "x".into() },
                REMOTE_REMOTE_EXEC_FAILED,
            ),
            (
                RemoteError::WorkerUnavailable { detail: "x".into() },
                REMOTE_REMOTE_WORKER_UNAVAILABLE,
            ),
            (
                RemoteError::WorkerImageInvalid { detail: "x".into() },
                REMOTE_WORKER_IMAGE_RECIPE_INVALID,
            ),
            (
                RemoteError::WorkerImageMismatch { detail: "x".into() },
                REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH,
            ),
            (
                RemoteError::PoolStart { detail: "x".into() },
                REMOTE_POOL_WORKER_START_FAILED,
            ),
            (
                RemoteError::PoolRetire { detail: "x".into() },
                REMOTE_POOL_WORKER_RETIRE_FAILED,
            ),
        ];
        for (error, code) in cases {
            let diagnostic = error.diagnostic();
            assert_eq!(diagnostic.code().raw(), code, "{error}");
        }
    }
}
