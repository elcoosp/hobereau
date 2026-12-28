//! The `REAPI` `gRPC` lane (`HM-97` slice b, scope line: "`gRPC` (tonic):
//! `ContentAddressableStorage`, `ByteStream` with compressed blobs,
//! `ActionCache`, `Capabilities`"): a hand-written tonic client over a real
//! HTTP/2 channel, riding the generated message vocabulary
//! ([`crate::reapi`]). The lane is a REAL `gRPC` client — real tonic
//! transport, real `gRPC` framing, real zstd compressed blobs — exercised
//! end to end against the pin's in-process reference server
//! ([`crate::mock_reapi::MockReapiServer`], a real tonic server); the
//! real `REAPI` servers (`bazel-remote`, `NativeLink`, `Buildbarn`) are the T3
//! corpus lane (`#[ignore]` + feature-gated, CI-owned), per `A.12`.
//!
//! Why hand-written glue: the workspace forbids allow attributes (§6) and
//! the gate CLI pins `-D warnings` with pedantic enabled, which generated
//! client/server glue cannot pass (its Result methods carry no `# Errors`
//! sections and its routing match overruns the function-length heuristic).
//! The generated surface is therefore the MESSAGE vocabulary only; this
//! module and [`crate::mock_reapi`] hand-write the thin client/server
//! glue against tonic's public API, documented to the workspace standard.
//!
//! Sync bridge: [`crate::backend::BlobBackend`] is a synchronous trait
//! (the facade and the HTTP lane are sync), so the backend owns a
//! single-threaded tokio runtime and drives each exchange with
//! [`tokio::runtime::Runtime::block_on`]. The runtime never re-enters:
//! the backend methods are called from non-async contexts.

use std::error::Error as _;
use std::io::Read as _;
use std::net::SocketAddr;
use std::time::Duration;

use tonic::Status;
use tonic::client::Grpc;
use tonic::transport::{Channel, Endpoint};

use crate::backend::BlobBackend;
use crate::digest::{DigestFunction, RemoteDigest};
use crate::error::{RemoteError, RemoteResult};
use prost::Message;

use crate::reapi::build::bazel::remote::execution::v2 as reapi;
use crate::reapi::google::bytestream;

/// The `REAPI` service paths this client speaks (the `gRPC` path spelling of
/// the scope's four services; `Capabilities` and the CAS batch verbs ride
/// slice b, the `ActionCache` verbs ride slice c).
const CAPABILITIES_PATH: &str = "/build.bazel.remote.execution.v2.Capabilities/GetCapabilities";
const FIND_MISSING_PATH: &str =
    "/build.bazel.remote.execution.v2.ContentAddressableStorage/FindMissingBlobs";
const BATCH_UPDATE_PATH: &str =
    "/build.bazel.remote.execution.v2.ContentAddressableStorage/BatchUpdateBlobs";
const BATCH_READ_PATH: &str =
    "/build.bazel.remote.execution.v2.ContentAddressableStorage/BatchReadBlobs";
const BYTE_STREAM_READ_PATH: &str = "/google.bytestream.ByteStream/Read";
const GET_ACTION_PATH: &str = "/build.bazel.remote.execution.v2.ActionCache/GetActionResult";
const UPDATE_ACTION_PATH: &str = "/build.bazel.remote.execution.v2.ActionCache/UpdateActionResult";

/// The zstd compressor value the lane negotiates for (the `REAPI`
/// `Compressor.Value.ZSTD` enum number, the vendored proto's spelling).
const COMPRESSOR_ZSTD: i32 = 1;

/// The connect timeout for the `gRPC` channel (the HTTP lane's outage
/// discipline: a dead peer is the typed outage, never a hang).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The slice-c call policy (the scope line's "retries, timeouts"): an
/// UNAVAILABLE (or transport-broken) answer is retried with capped
/// exponential backoff, and every exchange is capped by a client-side
/// deadline (an expired deadline is the outage class — a backend too slow
/// to serve is degraded exactly like an unreachable one). Backoff
/// durations are pacing only; nothing keyed or persisted reads the clock.
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    /// Attempts per exchange (the first try plus this many retries).
    pub max_attempts: u32,
    /// The first backoff; doubles up to [`RetryPolicy::max_backoff`].
    pub initial_backoff: Duration,
    /// The backoff ceiling.
    pub max_backoff: Duration,
    /// The client-side deadline per attempt.
    pub timeout: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_backoff: Duration::from_millis(50),
            max_backoff: Duration::from_secs(2),
            timeout: Duration::from_secs(10),
        }
    }
}

/// The `REAPI` `gRPC` cache client: one channel to one server, the digest
/// function negotiated from the server's live `Capabilities` (A4's live
/// half), the CAS batch verbs and the `ByteStream` compressed-blob lane of
/// the `HM-97` scope.
pub struct GrpcCasBackend {
    runtime: tokio::runtime::Runtime,
    channel: Channel,
    instance: String,
    function: DigestFunction,
    policy: RetryPolicy,
}

impl GrpcCasBackend {
    /// Connects to one `REAPI` endpoint and negotiates the digest function
    /// from its live `Capabilities` (`HM-97` A4: "`Digest`-function negotiation
    /// selects `BLAKE3` when advertised, else `SHA-256`"). The
    /// `instance_name` is the server-configured prefix that rides every
    /// request and resource name (empty for the common root instance).
    ///
    /// # Errors
    ///
    /// [`RemoteError::BackendUnreachable`] when the channel or the
    /// `Capabilities` call fails (the outage class); [`RemoteError::
    /// NegotiationEmpty`] when the server advertises no digest function
    /// hobereau speaks (`HBR-1905`); [`RemoteError::ResponseInvalid`]
    /// when the `Capabilities` answer is outside the documented shape.
    pub fn connect(addr: SocketAddr, instance_name: &str) -> RemoteResult<Self> {
        // A multi-thread runtime: the tonic channel's tower buffer worker
        // is a spawned task, and driving it from the same worker-thread
        // pool as the caller keeps the permit discipline across the
        // block_on boundaries of the synchronous seam.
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
            let function = negotiate(&channel, instance_name).await?;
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

    /// Overrides the call policy (the outage tests keep it short).
    #[must_use]
    pub fn with_policy(mut self, policy: RetryPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// The negotiated digest function (A4's live outcome).
    #[must_use]
    pub fn digest_function(&self) -> DigestFunction {
        self.function
    }

    /// The `REAPI` CAS batch read verb: `BatchReadBlobs` with the zstd
    /// acceptable-compressor set. Every entry decompresses and is checked
    /// against the size its `Digest` names (the content-identity check
    /// itself stays with the caller's `BLAKE3` verification, A1). A
    /// per-entry `NOT_FOUND` is the documented miss (`None`).
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    pub fn batch_read(&self, digests: &[(String, u64)]) -> RemoteResult<Vec<Option<Vec<u8>>>> {
        self.runtime.block_on(self.batch_read_async(digests))
    }

    async fn batch_read_async(
        &self,
        digests: &[(String, u64)],
    ) -> RemoteResult<Vec<Option<Vec<u8>>>> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let request = tonic::Request::new(reapi::BatchReadBlobsRequest {
            instance_name: self.instance.clone(),
            digests: digests
                .iter()
                .map(|(hash, size)| reapi::Digest {
                    hash: hash.clone(),
                    size_bytes: i64::try_from(*size).unwrap_or(i64::MAX),
                })
                .collect(),
            acceptable_compressors: vec![COMPRESSOR_ZSTD],
            digest_function: self.function.reapi_value(),
        });
        let codec: tonic_prost::ProstCodec<
            reapi::BatchReadBlobsRequest,
            reapi::BatchReadBlobsResponse,
        > = tonic_prost::ProstCodec::default();
        let response = grpc
            .unary(request, unary_path(BATCH_READ_PATH), codec)
            .await
            .map_err(|status| map_status("the BatchReadBlobs call", &status))?;
        let mut out = Vec::with_capacity(digests.len());
        for entry in response.into_inner().responses {
            let data = match entry.status.as_ref().map_or(0, |status| status.code) {
                0 => {
                    let bytes = decode_entry(&entry.data, entry.compressor)?;
                    let named = entry.digest.as_ref().map_or(0_u64, |digest| {
                        u64::try_from(digest.size_bytes).unwrap_or(0)
                    });
                    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != named {
                        return Err(RemoteError::ResponseInvalid {
                            detail: format!(
                                "the batch entry served {} bytes its digest names {named}",
                                bytes.len()
                            ),
                        });
                    }
                    Some(bytes)
                }
                // A per-entry NOT_FOUND is the documented miss.
                code if code == grpc_not_found() => None,
                code => {
                    return Err(RemoteError::ResponseInvalid {
                        detail: format!("the batch entry failed with code {code}"),
                    });
                }
            };
            out.push(data);
        }
        Ok(out)
    }

    /// Reads one blob through the `ByteStream` lane with the `REAPI`
    /// compressed-blobs resource grammar:
    /// `{instance}/compressed-blobs/zstd/{hash}/{size}`. A `NOT_FOUND`
    /// status is the documented miss (`Ok(None)`); any other failure maps
    /// through [`map_status`].
    async fn read_compressed(&self, hash_hex: &str, size: u64) -> RemoteResult<Option<Vec<u8>>> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let request = tonic::Request::new(bytestream::ReadRequest {
            resource_name: format!("{}/compressed-blobs/zstd/{hash_hex}/{size}", self.instance),
            read_offset: 0,
            read_limit: 0,
        });
        let codec: tonic_prost::ProstCodec<bytestream::ReadRequest, bytestream::ReadResponse> =
            tonic_prost::ProstCodec::default();
        let response = grpc
            .server_streaming(request, unary_path(BYTE_STREAM_READ_PATH), codec)
            .await
            .map_err(|status| map_status("the ByteStream read", &status))?;
        let mut stream: tonic::codec::Streaming<bytestream::ReadResponse> = response.into_inner();
        let mut wire = Vec::new();
        loop {
            match stream.message().await {
                Ok(Some(chunk)) => wire.extend_from_slice(&chunk.data),
                Ok(None) => break,
                Err(status) => {
                    if status.code() == tonic::Code::NotFound {
                        return Ok(None);
                    }
                    return Err(map_status("the ByteStream read", &status));
                }
            }
        }
        let bytes = decode_entry(&wire, COMPRESSOR_ZSTD)?;
        Ok(Some(bytes))
    }

    /// Uploads one blob through the CAS batch lane with a zstd-compressed
    /// body (the `BatchUpdateBlobsRequest.Request.compressor` field).
    async fn write_compressed(&self, hash_hex: &str, bytes: &[u8]) -> RemoteResult<()> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let compressed =
            zstd::bulk::compress(bytes, 0).map_err(|source| RemoteError::ResponseInvalid {
                detail: format!("the upload body cannot compress: {source}"),
            })?;
        let request = tonic::Request::new(reapi::BatchUpdateBlobsRequest {
            instance_name: self.instance.clone(),
            requests: vec![reapi::batch_update_blobs_request::Request {
                digest: Some(reapi::Digest {
                    hash: hash_hex.to_owned(),
                    size_bytes: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                }),
                data: compressed,
                compressor: COMPRESSOR_ZSTD,
            }],
            digest_function: self.function.reapi_value(),
        });
        let codec: tonic_prost::ProstCodec<
            reapi::BatchUpdateBlobsRequest,
            reapi::BatchUpdateBlobsResponse,
        > = tonic_prost::ProstCodec::default();
        let response = grpc
            .unary(request, unary_path(BATCH_UPDATE_PATH), codec)
            .await
            .map_err(|status| map_status("the BatchUpdateBlobs call", &status))?;
        for entry in response.into_inner().responses {
            let code = entry.status.as_ref().map_or(0, |status| status.code);
            if code != 0 {
                let message = entry
                    .status
                    .as_ref()
                    .map_or(String::new(), |status| status.message.clone());
                return Err(RemoteError::ResponseInvalid {
                    detail: format!("the upload was refused with code {code}: {message}"),
                });
            }
        }
        Ok(())
    }

    /// Asks the CAS which of the named digests are missing
    /// (`FindMissingBlobs`); the `contains` verb of the backend seam.
    async fn missing(&self, digests: &[(String, u64)]) -> RemoteResult<Vec<String>> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let request = tonic::Request::new(reapi::FindMissingBlobsRequest {
            instance_name: self.instance.clone(),
            blob_digests: digests
                .iter()
                .map(|(hash, size)| reapi::Digest {
                    hash: hash.clone(),
                    size_bytes: i64::try_from(*size).unwrap_or(i64::MAX),
                })
                .collect(),
            digest_function: self.function.reapi_value(),
        });
        let codec: tonic_prost::ProstCodec<
            reapi::FindMissingBlobsRequest,
            reapi::FindMissingBlobsResponse,
        > = tonic_prost::ProstCodec::default();
        let response = grpc
            .unary(request, unary_path(FIND_MISSING_PATH), codec)
            .await
            .map_err(|status| map_status("the FindMissingBlobs call", &status))?;
        Ok(response
            .into_inner()
            .missing_blob_digests
            .into_iter()
            .map(|digest| digest.hash)
            .collect())
    }

    /// Uploads a batch of blobs through ONE `BatchUpdateBlobs` exchange
    /// with zstd-compressed bodies (the REAPI batch verb — the A4 input
    /// upload puts the missing subset as a single call, not one call per
    /// blob).
    async fn write_compressed_batch(&self, blobs: &[BlobUpload]) -> RemoteResult<()> {
        if blobs.is_empty() {
            return Ok(());
        }
        let mut requests = Vec::with_capacity(blobs.len());
        for blob in blobs {
            let compressed = zstd::bulk::compress(&blob.bytes, 0).map_err(|source| {
                RemoteError::ResponseInvalid {
                    detail: format!("the upload body cannot compress: {source}"),
                }
            })?;
            requests.push(reapi::batch_update_blobs_request::Request {
                digest: Some(reapi::Digest {
                    hash: blob.hash.clone(),
                    size_bytes: i64::try_from(blob.bytes.len()).unwrap_or(i64::MAX),
                }),
                data: compressed,
                compressor: COMPRESSOR_ZSTD,
            });
        }
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let request = tonic::Request::new(reapi::BatchUpdateBlobsRequest {
            instance_name: self.instance.clone(),
            requests,
            digest_function: self.function.reapi_value(),
        });
        let codec: tonic_prost::ProstCodec<
            reapi::BatchUpdateBlobsRequest,
            reapi::BatchUpdateBlobsResponse,
        > = tonic_prost::ProstCodec::default();
        let response = grpc
            .unary(request, unary_path(BATCH_UPDATE_PATH), codec)
            .await
            .map_err(|status| map_status("the BatchUpdateBlobs call", &status))?;
        for entry in response.into_inner().responses {
            let code = entry.status.as_ref().map_or(0, |status| status.code);
            if code != 0 {
                return Err(RemoteError::ResponseInvalid {
                    detail: format!("the batch upload was refused with code {code}"),
                });
            }
        }
        Ok(())
    }
}

/// One blob the upload lane carries: the digest key (`hash` is the
/// lowercase hex the negotiated function names, `size` the byte size the
/// REAPI `Digest` rides) and the bytes themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobUpload {
    /// The lowercase hex digest.
    pub hash: String,
    /// The blob size in bytes.
    pub size: u64,
    /// The blob bytes.
    pub bytes: Vec<u8>,
}

/// The outcome of one [`GrpcCasBackend::upload_missing`] (HM-99 A4): the
/// consult asked for `requested` blobs, the server named `missing` of
/// them, and exactly that subset crossed the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadReport {
    /// How many blobs the `FindMissingBlobs` consult named.
    pub requested: usize,
    /// How many of them the server reported missing.
    pub missing: usize,
    /// How many blobs the follow-up put carried (the missing subset).
    pub uploaded: usize,
}

impl GrpcCasBackend {
    /// The `GetActionResult` verb of the `ActionCache` service (slice c):
    /// the stored action result under the action digest, or `None` for
    /// the documented not-found miss. Retries and the deadline ride
    /// [`RetryPolicy`].
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    pub fn get_action_result(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        self.runtime
            .block_on(self.get_action_result_async(action_digest))
    }

    async fn get_action_result_async(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        let codec: tonic_prost::ProstCodec<reapi::GetActionResultRequest, reapi::ActionResult> =
            tonic_prost::ProstCodec::default();
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let mut attempt = 1_u32;
        let mut backoff = self.policy.initial_backoff;
        loop {
            grpc.ready()
                .await
                .map_err(|source| RemoteError::BackendUnreachable {
                    detail: format!("the gRPC channel is not ready: {source}"),
                })?;
            let exchange = tokio::time::timeout(
                self.policy.timeout,
                grpc.unary(
                    tonic::Request::new(reapi::GetActionResultRequest {
                        instance_name: self.instance.clone(),
                        action_digest: Some(reapi::Digest {
                            hash: action_digest.hash.clone(),
                            size_bytes: i64::try_from(action_digest.size).unwrap_or(i64::MAX),
                        }),
                        digest_function: self.function.reapi_value(),
                        ..reapi::GetActionResultRequest::default()
                    }),
                    unary_path(GET_ACTION_PATH),
                    codec.clone(),
                ),
            )
            .await;
            let outcome = match exchange {
                Err(_elapsed) => Err(RemoteError::BackendUnreachable {
                    detail: format!(
                        "the GetActionResult call exceeded its {} deadline",
                        self.policy.timeout.as_secs_f64()
                    ),
                }),
                Ok(Err(status)) if status.code() == tonic::Code::NotFound => return Ok(None),
                Ok(Err(status)) => Err(map_status("the GetActionResult call", &status)),
                Ok(Ok(response)) => Ok(response.into_inner()),
            };
            match outcome {
                Ok(result) => return Ok(Some(result)),
                Err(RemoteError::BackendUnreachable { .. })
                    if attempt < self.policy.max_attempts =>
                {
                    tokio::time::sleep(backoff).await;
                    backoff = backoff
                        .checked_mul(2)
                        .map_or(self.policy.max_backoff, |doubled| {
                            doubled.min(self.policy.max_backoff)
                        });
                    attempt += 1;
                }
                Err(RemoteError::ResponseInvalid { detail }) if detail.contains("NOT_FOUND") => {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// The `UpdateActionResult` verb: stores the result under the action
    /// digest (idempotent backends accept a re-put of the identical
    /// result silently).
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`].
    pub fn update_action_result(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
    ) -> RemoteResult<()> {
        self.runtime
            .block_on(self.update_action_result_async(action_digest, result))
    }

    /// The poisoning-defense write (HM-98 A2's writer half): seals the
    /// result under the named writer's key (namespace = the guard's
    /// toolchain-fingerprint namespace) and stores the SIGNED result —
    /// the signature rides `ExecutedActionMetadata.auxiliary_metadata`
    /// as a `prost_types::Any`, so the wire entry carries its own
    /// signature.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WriterSignatureInvalid`] (`HBR-1908`) when the
    /// writer is not registered; otherwise as
    /// [`GrpcCasBackend::update_action_result`].
    pub fn update_action_result_signed(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
        guard: &crate::trust::PoisonGuard,
        writers: &crate::trust::TrustedWriters,
        writer_id: &str,
    ) -> RemoteResult<()> {
        let payload = result.encode_to_vec();
        let entry =
            crate::trust::SignedEntry::seal(guard.namespace(), writer_id, &payload, writers)?;
        let mut sealed = result.clone();
        crate::trust::attach_signature(&mut sealed, entry);
        self.update_action_result(action_digest, &sealed)
    }

    /// The poisoning-defense read (HM-98 A2): fetches the action result,
    /// extracts the writer signature it carries, and submits it to the
    /// guard's enforcement — an entry with an invalid or missing
    /// signature (or a foreign namespace) is IGNORED (`None`, never an
    /// error) and journaled as a poisoning suspect (`HBR-1909`), while
    /// an accepted entry returns with the signature stripped (the
    /// canonical result the writer sealed).
    ///
    /// # Errors
    ///
    /// As [`GrpcCasBackend::get_action_result`].
    pub fn get_action_result_verified(
        &self,
        action_digest: &RemoteDigest,
        guard: &crate::trust::PoisonGuard,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        let Some(served) = self.get_action_result(action_digest)? else {
            return Ok(None);
        };
        let entry = crate::trust::extract_signature(&served);
        let payload = match entry {
            Some(_) => {
                let mut clean = served.clone();
                crate::trust::strip_signature(&mut clean);
                clean.encode_to_vec()
            }
            None => served.encode_to_vec(),
        };
        if guard.admit(&action_digest.hash, entry.as_ref(), &payload) {
            match entry {
                Some(_) => {
                    let mut clean = served;
                    crate::trust::strip_signature(&mut clean);
                    Ok(Some(clean))
                }
                None => Ok(Some(served)),
            }
        } else {
            // A2: the suspect entry is ignored — an honest `None`, the
            // caller falls back to executing the action locally.
            Ok(None)
        }
    }

    async fn update_action_result_async(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
    ) -> RemoteResult<()> {
        let mut grpc: Grpc<Channel> = Grpc::new(self.channel.clone());
        let codec: tonic_prost::ProstCodec<reapi::UpdateActionResultRequest, reapi::ActionResult> =
            tonic_prost::ProstCodec::default();
        grpc.ready()
            .await
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("the gRPC channel is not ready: {source}"),
            })?;
        let mut attempt = 1_u32;
        let mut backoff = self.policy.initial_backoff;
        loop {
            grpc.ready()
                .await
                .map_err(|source| RemoteError::BackendUnreachable {
                    detail: format!("the gRPC channel is not ready: {source}"),
                })?;
            let exchange = tokio::time::timeout(
                self.policy.timeout,
                grpc.unary(
                    tonic::Request::new(reapi::UpdateActionResultRequest {
                        instance_name: self.instance.clone(),
                        action_digest: Some(reapi::Digest {
                            hash: action_digest.hash.clone(),
                            size_bytes: i64::try_from(action_digest.size).unwrap_or(i64::MAX),
                        }),
                        action_result: Some(result.clone()),
                        digest_function: self.function.reapi_value(),
                        ..reapi::UpdateActionResultRequest::default()
                    }),
                    unary_path(UPDATE_ACTION_PATH),
                    codec.clone(),
                ),
            )
            .await;
            let outcome = match exchange {
                Err(_elapsed) => Err(RemoteError::BackendUnreachable {
                    detail: format!(
                        "the UpdateActionResult call exceeded its {} deadline",
                        self.policy.timeout.as_secs_f64()
                    ),
                }),
                Ok(Err(status)) => Err(map_status("the UpdateActionResult call", &status)),
                Ok(Ok(_response)) => Ok(()),
            };
            match outcome {
                Ok(()) => return Ok(()),
                Err(RemoteError::BackendUnreachable { .. })
                    if attempt < self.policy.max_attempts =>
                {
                    tokio::time::sleep(backoff).await;
                    backoff = backoff
                        .checked_mul(2)
                        .map_or(self.policy.max_backoff, |doubled| {
                            doubled.min(self.policy.max_backoff)
                        });
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

/// The backend seam implementation: every verb rides the real `gRPC` lane;
/// the negotiated function names the keys (the facade verifies content
/// against BOTH digests, A1).
impl BlobBackend for GrpcCasBackend {
    fn digest_function(&self) -> DigestFunction {
        self.function
    }

    fn fetch(&self, hash_hex: &str, size: u64) -> RemoteResult<Option<Vec<u8>>> {
        self.runtime.block_on(self.read_compressed(hash_hex, size))
    }

    fn contains(&self, hash_hex: &str, size: u64) -> RemoteResult<bool> {
        let missing = self
            .runtime
            .block_on(self.missing(&[(hash_hex.to_owned(), size)]))?;
        Ok(!missing.iter().any(|hash| hash == hash_hex))
    }

    fn put(&self, hash_hex: &str, bytes: &[u8]) -> RemoteResult<()> {
        self.runtime
            .block_on(self.write_compressed(hash_hex, bytes))
    }

    fn get_action_result(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        Self::get_action_result(self, action_digest)
    }

    fn update_action_result(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
    ) -> RemoteResult<()> {
        Self::update_action_result(self, action_digest, result)
    }
}

impl GrpcCasBackend {
    /// The input-tree upload (HM-99 A4: "Input trees upload only missing
    /// blobs"): consults `FindMissingBlobs` with the whole set first,
    /// then puts ONLY the missing subset through one batch exchange.
    /// An already-known blob never crosses the wire.
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::fetch`] (the consult or the put failing on the
    /// wire; the outage class degrades at the caller).
    pub fn upload_missing(&self, blobs: &[(reapi::Digest, Vec<u8>)]) -> RemoteResult<UploadReport> {
        let consult: Vec<(String, u64)> = blobs
            .iter()
            .map(|(digest, bytes)| {
                (
                    digest.hash.clone(),
                    u64::try_from(digest.size_bytes)
                        .unwrap_or(0)
                        .max(bytes.len() as u64),
                )
            })
            .collect();
        let missing = self.runtime.block_on(self.missing(&consult))?;
        let report = UploadReport {
            requested: blobs.len(),
            missing: missing.len(),
            uploaded: missing.len(),
        };
        let uploads: Vec<BlobUpload> = blobs
            .iter()
            .filter(|(digest, _)| missing.iter().any(|hash| hash == &digest.hash))
            .map(|(digest, bytes)| BlobUpload {
                hash: digest.hash.clone(),
                size: u64::try_from(digest.size_bytes).unwrap_or(0),
                bytes: bytes.clone(),
            })
            .collect();
        self.runtime
            .block_on(self.write_compressed_batch(&uploads))?;
        Ok(report)
    }
}

/// Builds the `gRPC` request path for one method.
fn unary_path(path: &'static str) -> tonic::codegen::http::uri::PathAndQuery {
    tonic::codegen::http::uri::PathAndQuery::from_static(path)
}

/// The live `Capabilities` negotiation over one established channel (the
/// A4 live half): the digest function the server advertises and
/// hobereau speaks. The cache backend and the execution client share the
/// one negotiation (one server, one digest vocabulary).
///
/// # Errors
///
/// [`RemoteError::BackendUnreachable`] when the channel is not ready or
/// the call fails (the outage class); [`RemoteError::NegotiationEmpty`]
/// when the server advertises no function hobereau speaks (`HBR-1905`).
pub(crate) async fn negotiate(
    channel: &Channel,
    instance_name: &str,
) -> RemoteResult<DigestFunction> {
    let mut grpc: Grpc<Channel> = Grpc::new(channel.clone());
    grpc.ready()
        .await
        .map_err(|source| RemoteError::BackendUnreachable {
            detail: format!("the gRPC channel is not ready: {source}"),
        })?;
    let codec: tonic_prost::ProstCodec<reapi::GetCapabilitiesRequest, reapi::ServerCapabilities> =
        tonic_prost::ProstCodec::default();
    let response = grpc
        .unary(
            tonic::Request::new(reapi::GetCapabilitiesRequest {
                instance_name: instance_name.to_owned(),
            }),
            unary_path(CAPABILITIES_PATH),
            codec,
        )
        .await
        .map_err(|status| map_status("the Capabilities call", &status))?;
    let advertised = response
        .into_inner()
        .cache_capabilities
        .map(|caps| caps.digest_functions)
        .unwrap_or_default();
    let spoken: Vec<DigestFunction> = advertised
        .iter()
        .filter_map(|value| DigestFunction::from_reapi_value(*value))
        .collect();
    DigestFunction::negotiate(&spoken).ok_or_else(|| RemoteError::NegotiationEmpty {
        detail: format!("the server advertised {spoken:?} of hobereau's set"),
    })
}

/// The `gRPC` `NOT_FOUND` status code number (the documented miss of the
/// `ByteStream` and per-entry CAS semantics).
fn grpc_not_found() -> i32 {
    i32::from(tonic::Code::NotFound)
}

/// Maps a tonic status onto the typed error vocabulary: an unreachable
/// peer is the outage class (the facade degrades, A3) — that covers the
/// explicit UNAVAILABLE and deadline codes AND the transport-level
/// failures a dropped channel surfaces as (the status source names the
/// transport error); a not-found code is the documented miss; everything
/// else is a response outside the shape the client can interpret
/// (`HBR-1903`).
pub(crate) fn map_status(context: &str, status: &Status) -> RemoteError {
    let transport_broken = status
        .source()
        .and_then(|source| source.downcast_ref::<tonic::transport::Error>())
        .is_some();
    match status.code() {
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded => {
            RemoteError::BackendUnreachable {
                detail: format!("{context}: {}", status.message()),
            }
        }
        tonic::Code::Unknown if transport_broken => RemoteError::BackendUnreachable {
            detail: format!("{context}: the gRPC transport failed: {}", status.message()),
        },
        _ => RemoteError::ResponseInvalid {
            detail: format!("{context}: {} ({})", status.message(), status.code()),
        },
    }
}

/// Decodes one wire body per its named compressor (the `REAPI`
/// compressed-blobs contract: the data is a zstd frame when the entry
/// names ZSTD, raw otherwise). The decompression is capped at the blob
/// cap, and the size or identity the body ends up carrying is NOT judged
/// here — the facade's verification is the A1 authority (a lying body is
/// quarantined, never a backend error).
fn decode_entry(data: &[u8], compressor: i32) -> RemoteResult<Vec<u8>> {
    match compressor {
        COMPRESSOR_ZSTD => {
            let decoder = zstd::stream::Decoder::new(data).map_err(|source| {
                RemoteError::ResponseInvalid {
                    detail: format!("the zstd body cannot decode: {source}"),
                }
            })?;
            let mut capped = decoder.take(MAX_BLOB_BYTES as u64);
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut capped, &mut bytes).map_err(|source| {
                RemoteError::ResponseInvalid {
                    detail: format!("the zstd body cannot decompress: {source}"),
                }
            })?;
            Ok(bytes)
        }
        0 => Ok(data.to_vec()),
        other => Err(RemoteError::ResponseInvalid {
            detail: format!("the entry names compressor {other}, which hobereau does not speak"),
        }),
    }
}

/// The blob-size cap (the HTTP lane's discipline: a cache client must be
/// able to receive a linker artifact, but a runaway peer cannot stream
/// unbounded bytes).
const MAX_BLOB_BYTES: usize = 1024 * 1024 * 1024;
