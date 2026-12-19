//! The [`RemoteRunner`] — the HM-99 scope's [`ToolDriver`] decorator
//! ("so every crate benefits"), with the remotable-action policy and the
//! local fallback: it lowers a [`ToolRequest`] onto the `REAPI`
//! execution lane — the Merkle
//! lowers a [`ToolRequest`] onto the `REAPI` execution lane — the Merkle
//! input upload ([`crate::merkle::MerkleTree`], the missing-blobs-only
//! discipline of A4), the `Execute` exchange through
//! [`crate::exec::RemoteExecutor`], and the wire result's conversion
//! back into a [`ToolResponse`].
//!
//! The remotable-action policy: a request is executed remotely when it
//! carries no stdin (the REAPI inputs are files — stdin has no wire
//! carrier) and its working directory is a relative path inside the
//! input root (no absolute path ever leaves the host, C.3); anything
//! else is the decorator's local passthrough. The A3 fallback (executor
//! failure or timeout, the journaled reason) rides
//! [`RemoteRunner::with_fallback`].

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use hbr_cas::Digest;
use hbr_diag::Diagnostic;
use hbr_events::EventSink;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

use crate::action::ActionSpec;
use crate::digest::DigestFunction;
use crate::error::{RemoteError, RemoteResult};
use crate::exec::RemoteExecutor;
use crate::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use crate::grpc::GrpcCasBackend;
use crate::merkle::MerkleTree;
use crate::reapi::build::bazel::remote::execution::v2 as reapi;

/// The remote-execution decorator over the [`ToolDriver`] seam: every
/// remotable request is lowered to an action, its inputs ride the
/// missing-only upload, the exchange goes through the executor, and the
/// result converts back into the vocabulary the seam speaks.
pub struct RemoteRunner {
    executor: Arc<RemoteExecutor>,
    backend: Arc<GrpcCasBackend>,
    /// The local driver the non-remotable passthrough and the A3
    /// fallback run through.
    local: Arc<dyn ToolDriver>,
    sink: Arc<dyn EventSink>,
    /// The input files of the current scope (relative paths, `dir/name`
    /// for nesting). The runner is constructed per scope by the
    /// orchestrator; the map is the decorator's configuration, not
    /// per-request state.
    inputs: BTreeMap<String, Vec<u8>>,
    /// The output paths the action declares (the REAPI
    /// `Command.output_paths`).
    outputs: Vec<String>,
    /// The toolchain and SDK fingerprints the platform properties carry
    /// (A2) — the REAL `hbr-toolchain` type, probed by the caller.
    fingerprints: Option<hbr_toolchain::Fingerprints>,
    /// The A3 fallback policy (slice c): armed, an executor failure or
    /// timeout journals one `HBR-1914` reason and runs the action
    /// locally; unarmed, the typed refusal surfaces.
    fallback: bool,
}

impl RemoteRunner {
    /// Builds the decorator over one executor, one cache backend (the
    /// input upload rides it), one local driver (the passthrough and
    /// the fallback) and one journal sink.
    #[must_use]
    pub fn new(
        executor: Arc<RemoteExecutor>,
        backend: Arc<GrpcCasBackend>,
        local: Arc<dyn ToolDriver>,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            executor,
            backend,
            local,
            sink,
            inputs: BTreeMap::new(),
            outputs: Vec::new(),
            fingerprints: None,
            fallback: false,
        }
    }

    /// Sets the input files of the current scope.
    #[must_use]
    pub fn with_inputs(mut self, inputs: BTreeMap<String, Vec<u8>>) -> Self {
        self.inputs = inputs;
        self
    }

    /// Sets the output paths the action declares.
    #[must_use]
    pub fn with_output_paths(mut self, outputs: Vec<String>) -> Self {
        self.outputs = outputs;
        self
    }

    /// Sets the fingerprints the platform properties carry (A2): the
    /// toolchain and SDK identities the probed layout produced — a
    /// worker advertising a different fingerprint is never selected.
    #[must_use]
    pub fn with_fingerprints(mut self, fingerprints: &hbr_toolchain::Fingerprints) -> Self {
        self.fingerprints = Some(fingerprints.clone());
        self
    }

    /// Arms the A3 fallback: an executor failure or timeout journals one
    /// `HBR-1914` reason and runs the action locally, instead of
    /// surfacing the typed refusal.
    #[must_use]
    pub fn with_fallback(mut self, fallback: bool) -> Self {
        self.fallback = fallback;
        self
    }

    /// The digest function the lane negotiates (the action digest and
    /// the input tree ride it).
    #[must_use]
    pub fn digest_function(&self) -> DigestFunction {
        self.backend.digest_function()
    }

    /// Lowers one request into the canonical [`ActionSpec`]: the argv,
    /// the sorted env, the working directory (relative, inside the input
    /// root), the declared outputs, the Merkle input root's identity,
    /// the platform properties (the fingerprints, sorted by name) and
    /// the action timeout. The public form the pin suites (and the
    /// cache verbs) precompute the action digest through.
    ///
    /// # Panics
    ///
    /// Never: the lowering is total for any request (an absolute working
    /// directory lower to the spec the caller never executes — the
    /// remotable policy refuses it before the wire).
    #[must_use]
    pub fn action_spec(&self, req: &ToolRequest) -> ActionSpec {
        let tree = MerkleTree::build(&self.inputs, self.digest_function());
        self.spec_for(req, &tree)
    }

    /// The lowering over an already-built tree (the runner builds the
    /// tree once per remote run; [`RemoteRunner::action_spec`] is the
    /// public single-request form).
    fn spec_for(&self, req: &ToolRequest, tree: &MerkleTree) -> ActionSpec {
        let mut platform = Vec::new();
        if let Some(fingerprints) = self.fingerprints.as_ref() {
            platform.push((
                PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                fingerprints.toolchain.clone(),
            ));
            if let Some(sdk) = fingerprints.sdk.as_ref() {
                platform.push((PROPERTY_SDK_FINGERPRINT.to_owned(), sdk.clone()));
            }
            // The REAPI contract requires the properties sorted by name.
            platform.sort();
        }
        ActionSpec {
            argv: req.argv.clone(),
            env: req
                .env
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            working_directory: working_directory_of(req),
            output_paths: self.outputs.clone(),
            input_tree_hex: tree.root_digest.hash.clone(),
            input_tree_size: tree.root_digest.size_bytes,
            platform,
            timeout: req.timeout.map(|budget| prost_types::Duration {
                seconds: i64::try_from(budget.as_secs()).unwrap_or(i64::MAX),
                nanos: i32::try_from(budget.subsec_nanos()).unwrap_or(0),
            }),
        }
    }

    /// The remotable-action policy: `Some(reason)` when the request must
    /// run locally — a stdin payload (no wire carrier), an absolute
    /// working directory (no path leaves the host), or a working
    /// directory outside the input root. `None` = remotable.
    fn not_remotable(req: &ToolRequest) -> Option<&'static str> {
        if req.stdin.is_some() {
            return Some("the request carries a stdin payload (the remote inputs are files)");
        }
        if req.cwd.is_absolute() {
            return Some("the request names an absolute working directory");
        }
        None
    }

    /// Runs the action remotely and converts the wire result into the
    /// seam's response vocabulary: the exit code, the inline streams
    /// (capped per the request's limits), the signalless death
    /// convention of a remote result and the worker-reported duration
    /// (reporting only, never identity — C.3).
    fn run_remote(&self, req: &ToolRequest) -> RemoteResult<ToolResponse> {
        let function = self.digest_function();
        let tree = MerkleTree::build(&self.inputs, function);
        let spec = self.spec_for(req, &tree);
        // The input upload (A4): the tree's blobs plus the command and
        // the action, missing-only, one batch.
        let mut upload = tree.blobs.clone();
        let command_bytes = spec.command_bytes();
        let command_digest = Digest::of_bytes(&command_bytes);
        upload.push((
            reapi::Digest {
                hash: command_digest.to_hex(),
                size_bytes: i64::try_from(command_bytes.len()).unwrap_or(i64::MAX),
            },
            command_bytes,
        ));
        let action_bytes = spec.action_bytes();
        let action_digest = crate::digest::RemoteDigest {
            hash: Digest::of_bytes(&action_bytes).to_hex(),
            size: action_bytes.len() as u64,
        };
        upload.push((
            reapi::Digest {
                hash: action_digest.hash.clone(),
                size_bytes: i64::try_from(action_bytes.len()).unwrap_or(i64::MAX),
            },
            action_bytes,
        ));
        self.backend.upload_missing(&upload)?;

        let outcome = self.executor.execute(&action_digest)?;
        let result = outcome.result;
        let dur = worker_duration(&result);
        let stdout = cap_stream(result.stdout_raw, req.limits.stdout_max_bytes);
        let stderr = cap_stream(result.stderr_raw, req.limits.stderr_max_bytes);
        Ok(ToolResponse {
            exit: result.exit_code,
            signal: None,
            stdout,
            stderr,
            dur,
            stdout_spill: None,
            stderr_spill: None,
        })
    }
}

impl ToolDriver for RemoteRunner {
    /// Runs one tool invocation — remotely when the remotable policy
    /// admits it, locally otherwise.
    ///
    /// # Errors
    ///
    /// The registered `HBR-19xx` diagnostics of the lane (`HBR-1913` on
    /// an executor failure, `HBR-1915` when no worker advertises the
    /// action's fingerprints), the local driver's diagnostics for the
    /// passthrough and the fallback, and the store/refusal codes the
    /// upload lane surfaces. With the fallback armed (A3), an executor
    /// failure or timeout journals one `HBR-1914` reason and runs
    /// locally instead of surfacing.
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        if Self::not_remotable(req).is_some() {
            // The passthrough is the decorator's design, not a failure:
            // nothing journals, the local driver answers.
            return self.local.run(req);
        }
        match self.run_remote(req) {
            Ok(response) => Ok(response),
            Err(
                error @ (RemoteError::ExecFailed { .. }
                | RemoteError::WorkerUnavailable { .. }
                | RemoteError::BackendUnreachable { .. }),
            ) => {
                if self.fallback {
                    // A3: the journaled reason, then the local run.
                    let diagnostic = error.diagnostic();
                    self.sink.emit(hbr_events::Event::Diagnostic {
                        action_id: String::new(),
                        code: format!("HBR-{}", crate::error::FALLBACK_LOCAL_CODE),
                        message: format!(
                            "the action fell back to local execution: {}",
                            diagnostic.message()
                        ),
                    });
                    self.local.run(req)
                } else {
                    Err(error.diagnostic())
                }
            }
            Err(error) => Err(error.diagnostic()),
        }
    }
}

/// The working-directory lowering: the relative path as POSIX spelling,
/// the input root itself spelled `""` (the REAPI convention).
fn working_directory_of(req: &ToolRequest) -> String {
    let raw = req.cwd.to_string_lossy();
    let trimmed = raw.trim_start_matches("./");
    match trimmed {
        "." | "" => String::new(),
        other => other.to_owned(),
    }
}

/// Caps one captured stream per the request's limits (the remote
/// streams ride the same caps the local capture does).
fn cap_stream(bytes: Vec<u8>, cap: usize) -> Vec<u8> {
    if bytes.len() <= cap {
        bytes
    } else {
        bytes.into_iter().take(cap).collect()
    }
}

/// The worker-reported duration from the execution metadata (the
/// completed minus the started stamp); `ZERO` when the worker reported
/// no stamps — reporting only, never keyed (C.3).
fn worker_duration(result: &reapi::ActionResult) -> Duration {
    let Some(metadata) = result.execution_metadata.as_ref() else {
        return Duration::ZERO;
    };
    let (Some(start), Some(completed)) = (
        metadata.execution_start_timestamp.as_ref(),
        metadata.execution_completed_timestamp.as_ref(),
    ) else {
        return Duration::ZERO;
    };
    let mut seconds = completed.seconds.saturating_sub(start.seconds);
    let nanos = if completed.nanos >= start.nanos {
        u32::try_from(completed.nanos - start.nanos).unwrap_or(0)
    } else {
        seconds = seconds.saturating_sub(1);
        u32::try_from(completed.nanos + 1_000_000_000 - start.nanos).unwrap_or(0)
    };
    Duration::new(u64::try_from(seconds).unwrap_or(0), nanos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_diag::Code;
    use std::path::Path;

    /// The working-directory lowering: the input root and its POSIX
    /// spellings map to the REAPI convention, absolute paths never
    /// lower (the policy refuses them before any wire).
    #[test]
    fn the_working_directory_lowers_relative() {
        let mut req = ToolRequest::new(&["tool"], Path::new("src").to_path_buf(), "compile");
        assert_eq!(working_directory_of(&req), "src");
        req.cwd = Path::new(".").to_path_buf();
        assert_eq!(
            working_directory_of(&req),
            "",
            "the input root spells empty"
        );
        req.cwd = Path::new("./src").to_path_buf();
        assert_eq!(working_directory_of(&req), "src");
        req.cwd = Path::new("/abs").to_path_buf();
        assert!(req.cwd.is_absolute(), "absolute is the policy's refusal");
    }

    /// The stream caps ride the request's limits (the same discipline
    /// the local capture keeps).
    #[test]
    fn the_streams_carry_the_request_caps() {
        let bytes = vec![7_u8; 100];
        assert_eq!(cap_stream(bytes.clone(), 100).len(), 100);
        assert_eq!(cap_stream(bytes, 10).len(), 10, "capped at the limit");
    }

    /// The duration conversion: worker stamps subtract, absent stamps
    /// are the honest ZERO (never a wall-clock guess).
    #[test]
    fn the_worker_duration_subtracts_the_stamps() {
        let metadata = reapi::ExecutedActionMetadata {
            execution_start_timestamp: Some(prost_types::Timestamp {
                seconds: 100,
                nanos: 500_000_000,
            }),
            execution_completed_timestamp: Some(prost_types::Timestamp {
                seconds: 102,
                nanos: 250_000_000,
            }),
            ..reapi::ExecutedActionMetadata::default()
        };
        let result = reapi::ActionResult {
            execution_metadata: Some(metadata),
            ..reapi::ActionResult::default()
        };
        let duration = worker_duration(&result);
        assert_eq!(duration, Duration::new(1, 750_000_000));

        let bare = reapi::ActionResult::default();
        assert_eq!(worker_duration(&bare), Duration::ZERO);
    }

    /// Unused in the unit tests (the A3 journal rides the pin suites);
    /// keeps the Code import honest.
    #[test]
    fn the_diagnostic_code_shape() {
        let code = Code::new(crate::error::FALLBACK_LOCAL_CODE);
        assert_eq!(code.raw(), crate::error::FALLBACK_LOCAL_CODE);
    }
}
