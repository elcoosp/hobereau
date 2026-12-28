//! The REAPI `Execution` service client (HM-99 scope: "REAPI
//! Execute/WaitExecution"): the hand-written tonic client over a real
//! HTTP/2 channel, riding the generated message vocabulary
//! ([`crate::reapi`]) — the same shape as the cache lane's
//! [`crate::grpc::GrpcCasBackend`] (the generated glue cannot hold the
//! workspace's pedantic bar; see that module's documentation for the
//! why).
//!
//! The exchange: `Execute` opens a server-streaming
//! `google.longrunning.Operation` stream — the queued updates arrive as
//! not-done operations, the completion as a done operation whose
//! response Any carries the `ExecuteResponse` (the action result) or
//! whose error carries the failure — and `WaitExecution` re-attaches to
//! a named operation's stream (the reconnect after a dropped stream).
//! A completed-with-status execution (no result) and an errored
//! operation are both the typed [`RemoteError::ExecFailed`] (`HBR-1913`)
//! — never a silent drop.
//!
//! Sync bridge: the runner seam ([`hbr_exec::ToolDriver`]) is
//! synchronous, so the executor owns a single-worker tokio runtime and
//! drives each exchange with [`tokio::runtime::Runtime::block_on`], the
//! same discipline as the cache backend.

use std::net::SocketAddr;
use std::time::Duration;

use prost::Message as _;
use tonic::client::Grpc;
use tonic::transport::{Channel, Endpoint};

use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::{RemoteError, RemoteResult};
use crate::grpc::RetryPolicy;
use crate::reapi::build::bazel::remote::execution::v2 as reapi;
use crate::reapi::google::longrunning;

/// The `Execution` service paths (the `gRPC` path spelling of the scope's
/// two verbs).
const EXECUTE_PATH: &str = "/build.bazel.remote.execution.v2.Execution/Execute";
const WAIT_EXECUTION_PATH: &str = "/build.bazel.remote.execution.v2.Execution/WaitExecution";

/// The `Command.platform` property name the toolchain fingerprint rides
/// (HM-99 A2: "Platform properties include toolchain and SDK
/// fingerprints"): the runner writes it into the lowered `Command`, the
/// worker advertisement echoes it, and the executor queues the action
/// only on a worker whose advertised value matches.
pub const PROPERTY_TOOLCHAIN_FINGERPRINT: &str = "hbr.toolchain-fingerprint";

/// The platform property name the SDK fingerprint rides (A2; absent when
/// the probed layout carried no SDK).
pub const PROPERTY_SDK_FINGERPRINT: &str = "hbr.sdk-fingerprint";

/// The `type_url` suffix a completion Any must name to decode as an
/// `ExecuteResponse` (the documented REAPI Any convention; the match is
/// on the fully-qualified message name, tolerant of the
/// `type.googleapis.com/` prefix spelling).
const EXECUTE_RESPONSE_TYPE: &str = "build.bazel.remote.execution.v2.ExecuteResponse";

/// The connect timeout for the `gRPC` channel (the cache lane's outage
/// discipline: a dead peer is the typed outage, never a hang).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The outcome of one [`RemoteExecutor::execute`]: the action result the
/// worker reported, whether it came from the execution cache, and how
/// many queued updates streamed before the completion.
#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionOutcome {
    /// The reported result (the exit code, the streams, the outputs).
    pub result: reapi::ActionResult,
    /// `true` when the result came from the executor's action cache (the
    /// `ExecuteResponse.cached_result` wire flag).
    pub cached: bool,
    /// How many not-done operations streamed before the completion (the
    /// polling-loop progress the reference server journals).
    pub updates: usize,
}

/// The REAPI `Execution` client: one channel to one server, the digest
/// function negotiated from the server's live `Capabilities`, the
/// `Execute`/`WaitExecution` streaming verbs of the HM-99 scope.
pub struct RemoteExecutor {
    runtime: tokio::runtime::Runtime,
    channel: Channel,
    instance: String,
    function: DigestFunction,
    policy: RetryPolicy,
}

impl RemoteExecutor {
    /// Connects to one REAPI endpoint and negotiates the digest function
    /// from its live `Capabilities` (the shared negotiation, one server
    /// one vocabulary).
    ///
    /// # Errors
    ///
    /// [`RemoteError::BackendUnreachable`] when the channel or the
    /// `Capabilities` call fails (the outage class);
    /// [`RemoteError::NegotiationEmpty`] when the server advertises no
    /// digest function hobereau speaks (`HBR-1905`).
    pub fn connect(addr: SocketAddr, instance_name: &str) -> RemoteResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC runtime cannot start: {source}"),
            })?;
        let (channel, function) = runtime.block_on(async move {
            let endpoint = Endpoint::from_shared(format!("http://{addr}"))
                .map_err(|source| RemoteError::BackendUnreachable {
                    detail: format!("the endpoint is malformed: {source}"),
                })?
                .connect_timeout(CONNECT_TIMEOUT);
            let channel =
                endpoint
                    .connect()
                    .await
                    .map_err(|source| RemoteError::BackendUnreachable {
                        detail: format!("connect {addr}: {source}"),
                    })?;
            let function = crate::grpc::negotiate(&channel, instance_name).await?;
            Ok::<_, RemoteError>((channel, function))
        })?;
        Ok(Self {
            runtime,
            channel,
            instance: instance_name.to_owned(),
            function,
            policy: RetryPolicy::default(),
        })
    }

    /// Overrides the call policy (the deadline the streaming exchanges
    /// ride — the outage tests keep it short).
    #[must_use]
    pub fn with_policy(mut self, policy: RetryPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// The negotiated digest function (the shared vocabulary).
    #[must_use]
    pub fn digest_function(&self) -> DigestFunction {
        self.function
    }

    /// The `Execute` verb: opens the operation stream, reads it to the
    /// completion (queued updates count, the done operation decodes),
    /// and surfaces the action result. The whole wait is capped by the
    /// policy deadline — an expired deadline is the outage class (the
    /// runner's fallback trigger, A3).
    ///
    /// # Errors
    ///
    /// [`RemoteError::ExecFailed`] (`HBR-1913`) when the completion
    /// carries a failure (a completed-with-status execution or an
    /// errored operation); [`RemoteError::BackendUnreachable`] on the
    /// outage class (an unreachable executor, an expired deadline);
    /// [`RemoteError::ResponseInvalid`] when the stream ends without a
    /// completion or the completion Any is outside the documented shape.
    pub fn execute(&self, action_digest: &RemoteDigest) -> RemoteResult<ExecutionOutcome> {
        self.execute_with_skip_cache_lookup(action_digest, false)
    }

    /// The `Execute` verb with the wire `skip_cache_lookup` field set
    /// (HM-129 slice j): the server re-executes the action even when its
    /// action cache holds a stored result, so the answer is a fresh
    /// execution (`cached: false`). The decoded outcome is the same
    /// shape as [`RemoteExecutor::execute`].
    ///
    /// # Errors
    ///
    /// As [`RemoteExecutor::execute`].
    pub fn execute_skipping_cache(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<ExecutionOutcome> {
        self.execute_with_skip_cache_lookup(action_digest, true)
    }

    fn execute_with_skip_cache_lookup(
        &self,
        action_digest: &RemoteDigest,
        skip_cache_lookup: bool,
    ) -> RemoteResult<ExecutionOutcome> {
        let request = reapi::ExecuteRequest {
            instance_name: self.instance.clone(),
            skip_cache_lookup,
            action_digest: Some(reapi::Digest {
                hash: action_digest.hash.clone(),
                size_bytes: i64::try_from(action_digest.size).unwrap_or(i64::MAX),
            }),
            digest_function: self.function.reapi_value(),
            ..reapi::ExecuteRequest::default()
        };
        self.runtime.block_on(async move {
            let ops = self
                .stream_operations(EXECUTE_PATH, request, "the Execute call")
                .await?;
            decode_completion(&ops, self.policy.timeout)
        })
    }

    /// The `WaitExecution` verb: re-attaches to a named operation's
    /// stream (the reconnect after a dropped stream) and reads it to the
    /// completion — the same decode as [`RemoteExecutor::execute`].
    ///
    /// # Errors
    ///
    /// As [`RemoteExecutor::execute`].
    pub fn wait_execution(&self, name: &str) -> RemoteResult<ExecutionOutcome> {
        let request = reapi::WaitExecutionRequest {
            name: name.to_owned(),
        };
        self.runtime.block_on(async move {
            let ops = self
                .stream_operations(WAIT_EXECUTION_PATH, request, "the WaitExecution call")
                .await?;
            decode_completion(&ops, self.policy.timeout)
        })
    }

    /// Opens one server-streaming exchange over the `Execution` service
    /// and collects the operation stream. The per-exchange deadline is
    /// the policy timeout (an execution wait is long-lived; the deadline
    /// caps the whole wait, the outage class on expiry).
    async fn stream_operations<Req: prost::Message + 'static>(
        &self,
        path: &'static str,
        request: Req,
        context: &'static str,
    ) -> RemoteResult<Vec<longrunning::Operation>> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let codec = tonic_prost::ProstCodec::<Req, longrunning::Operation>::default();
        let response = tokio::time::timeout(
            self.policy.timeout,
            grpc.server_streaming(tonic::Request::new(request), path_and_query(path), codec),
        )
        .await
        .map_err(|_elapsed| RemoteError::BackendUnreachable {
            detail: format!(
                "{context} exceeded its {} deadline",
                self.policy.timeout.as_secs_f64()
            ),
        })?
        .map_err(|status| crate::grpc::map_status(context, &status))?;
        let mut stream: tonic::codec::Streaming<longrunning::Operation> = response.into_inner();
        let mut ops = Vec::new();
        loop {
            match tokio::time::timeout(self.policy.timeout, stream.message()).await {
                Err(_elapsed) => {
                    return Err(RemoteError::BackendUnreachable {
                        detail: format!(
                            "{context} exceeded its {} deadline mid-stream",
                            self.policy.timeout.as_secs_f64()
                        ),
                    });
                }
                Ok(Err(status)) => {
                    return Err(crate::grpc::map_status(context, &status));
                }
                Ok(Ok(None)) => break,
                Ok(Ok(Some(operation))) => ops.push(operation),
            }
        }
        Ok(ops)
    }
}

/// Decodes the operation stream into the outcome: the done operation's
/// response Any is the `ExecuteResponse` (result or completed-with-
/// status), its error variant is the operation failure; the not-done
/// operations are the queued updates. A stream that ends without a done
/// operation is a response outside the documented shape.
fn decode_completion(
    ops: &[longrunning::Operation],
    _deadline: Duration,
) -> RemoteResult<ExecutionOutcome> {
    let updates = ops.iter().filter(|op| !op.done).count();
    let completed = ops
        .iter()
        .find(|op| op.done)
        .ok_or_else(|| RemoteError::ResponseInvalid {
            detail: "the operation stream ended without a completion".to_owned(),
        })?;
    match &completed.result {
        Some(longrunning::operation::Result::Error(status)) => Err(RemoteError::ExecFailed {
            detail: format!("the operation ended in an error: {}", status.message),
        }),
        Some(longrunning::operation::Result::Response(any)) => {
            if !any.type_url.ends_with(EXECUTE_RESPONSE_TYPE) {
                return Err(RemoteError::ResponseInvalid {
                    detail: format!(
                        "the completion names {}, not the ExecuteResponse Any",
                        any.type_url
                    ),
                });
            }
            let response =
                reapi::ExecuteResponse::decode(any.value.as_slice()).map_err(|source| {
                    RemoteError::ResponseInvalid {
                        detail: format!("the ExecuteResponse Any does not decode: {source}"),
                    }
                })?;
            let result =
                response.result.ok_or_else(|| {
                    // The completed-with-status shape: a FAILED_PRECONDITION
                    // is the worker pool's refusal (the platform properties
                    // no worker advertises, A2 — the action was never
                    // selected); every other status is the execution's own
                    // failure (HBR-1913).
                    let detail = match response.status.as_ref() {
                        Some(status) => format!(
                            "the execution completed with status {}: {}",
                            status.code, status.message
                        ),
                        None => "the execution completed with no result and no status".to_owned(),
                    };
                    if response.status.as_ref().is_some_and(|status| {
                        status.code == i32::from(tonic::Code::FailedPrecondition)
                    }) {
                        RemoteError::WorkerUnavailable { detail }
                    } else {
                        RemoteError::ExecFailed { detail }
                    }
                })?;
            Ok(ExecutionOutcome {
                result,
                cached: response.cached_result,
                updates,
            })
        }
        None => Err(RemoteError::ResponseInvalid {
            detail: "the completion carries neither a response nor an error".to_owned(),
        }),
    }
}

/// Builds the `gRPC` request path for one method (the cache lane's
/// spelling helper).
fn path_and_query(path: &'static str) -> tonic::codegen::http::uri::PathAndQuery {
    tonic::codegen::http::uri::PathAndQuery::from_static(path)
}
