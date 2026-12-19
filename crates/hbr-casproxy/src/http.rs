//! The reference server's plain-HTTP lane (HM-100 scope: "CAS and
//! `ActionCache` over `gRPC` and `HTTP`") and its metrics endpoint (A4:
//! "The metrics endpoint reports hit, miss and byte counters (golden
//! scrape)"). Everything rides the SAME real tonic server: the four gRPC
//! services keep their axum routes, and this module becomes the router's
//! fallback — `GET /metrics` serves the Prometheus text, the
//! `/cache/blobs/{hash}-{size}` REST grammar (the documented shape the
//! hbr-remote HTTP client speaks, `crate` `hbr-remote/src/http.rs`) serves
//! GET/HEAD/PUT against the real store, and every other unmatched path
//! gets the exact `gRPC` UNIMPLEMENTED answer tonic's own fallback gave
//! before the lane landed (slice-a behavior preserved bit-for-bit).
//!
//! The REST PUT is a full peer of the gRPC write: the same identity check
//! (`HBR-2005`), the same A2 quota admission, the same A3 token gate —
//! one server, one contract, two transports.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use http_body_util::{BodyExt, Full};
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::{Method, Request, Response};
use tonic::codegen::{Body as HttpBody, Bytes, StdError};

use crate::error::CasproxyError;
use crate::reapi::{ServerState, is_lower_hex, unimplemented_route};

/// The REST blob grammar prefix the hbr-remote HTTP client spells.
const BLOB_PREFIX: &str = "/cache/blobs/";

/// The metrics path the Prometheus scrape convention fixes.
const METRICS_PATH: &str = "/metrics";

/// The content type the Prometheus text exposition serves.
const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// The content type the blob bytes serve under.
const OCTET_STREAM: &str = "application/octet-stream";

/// Builds one plain-HTTP response body (the `Full` constructor tonic's
/// own body plumbing uses — no hand-rolled `http_body` impl).
fn full_body(bytes: Vec<u8>) -> Body {
    Body::new(Full::new(Bytes::from(bytes)))
}

/// Builds one plain response with a fixed status, content type and body.
fn plain(status: u16, content_type: &'static str, body: Vec<u8>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(full_body(body))
        .expect("a static status, content type and body always build")
}

/// The fallback dispatch: the metrics endpoint, the REST blob lane and
/// the preserved `gRPC` UNIMPLEMENTED answer for everything else.
#[derive(Clone)]
pub(crate) struct TopDispatch {
    state: Arc<Mutex<ServerState>>,
}

impl TopDispatch {
    pub(crate) fn new(state: Arc<Mutex<ServerState>>) -> Self {
        Self { state }
    }
}

impl tonic::codegen::Service<Request<Body>> for TopDispatch {
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let (parts, body) = req.into_parts();
            let path = parts.uri.path().to_owned();
            let method = parts.method.clone();
            match (method, path.as_str()) {
                (Method::GET, METRICS_PATH) => {
                    let scrape = {
                        let guard = state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard.scrape()
                    };
                    Ok(plain(200, PROMETHEUS_CONTENT_TYPE, scrape.into_bytes()))
                }
                (Method::HEAD, METRICS_PATH) => Ok(plain(200, PROMETHEUS_CONTENT_TYPE, Vec::new())),
                (method, path) if path.starts_with(BLOB_PREFIX) => {
                    Ok(blob_lane(&state, &method, path, &parts.headers, body).await)
                }
                _ => unimplemented_route().await,
            }
        })
    }
}

/// One REST blob exchange (the hbr-remote HTTP client's documented verb
/// set: GET fetches, HEAD consults, PUT stores under the digest the body
/// must hash to).
async fn blob_lane(
    state: &Arc<Mutex<ServerState>>,
    method: &Method,
    path: &str,
    headers: &tonic::codegen::http::HeaderMap,
    body: Body,
) -> Response<Body> {
    let Some((hash, size)) = parse_blob_path(path) else {
        return plain(
            400,
            "text/plain; charset=utf-8",
            b"the blob path is outside the /cache/blobs/{hash}-{size} grammar".to_vec(),
        );
    };
    match *method {
        Method::GET => {
            let lookup = {
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.lookup(&reapi_digest(&hash, size))
            };
            match lookup {
                Ok(Some(bytes)) => plain(200, OCTET_STREAM, bytes),
                Ok(None) => plain(404, "text/plain; charset=utf-8", Vec::new()),
                Err(error) => refusal_response(&error),
            }
        }
        Method::HEAD => {
            let lookup = {
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.lookup(&reapi_digest(&hash, size))
            };
            match lookup {
                Ok(Some(_)) => plain(200, OCTET_STREAM, Vec::new()),
                Ok(None) => plain(404, "text/plain; charset=utf-8", Vec::new()),
                Err(error) => refusal_response(&error),
            }
        }
        Method::PUT => {
            // The presented credential rides the HTTP header; the gate is
            // the same guard the gRPC write verbs consult.
            let presented = headers
                .get("authorization")
                .and_then(|value| value.to_str().ok());
            let collected = body.collect().await;
            let bytes = match collected {
                Ok(collected) => collected.to_bytes().to_vec(),
                Err(_) => Vec::new(),
            };
            let mut guard = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(error) = guard.check_write_auth(presented) {
                return auth_response(&error);
            }
            match guard.store_blob(&reapi_digest(&hash, size), &bytes) {
                Ok(()) => plain(200, OCTET_STREAM, Vec::new()),
                Err(error) => refusal_response(&error),
            }
        }
        _ => plain(
            405,
            "text/plain; charset=utf-8",
            b"the blob lane speaks GET, HEAD and PUT".to_vec(),
        ),
    }
}

/// Maps the shared decision layer's `gRPC` status onto its HTTP status
/// AND its registered diagnostic message (the body): an invalid-argument
/// refusal (the identity contract `HBR-2005`, the quota refusal
/// `HBR-2004`) is `400`, a store failure (`HBR-2003`) is `500` — the
/// same typed vocabulary the gRPC lane answers with, never a bare
/// status.
fn refusal_response(status: &Status) -> Response<Body> {
    let message = status.message().to_owned();
    let http = match status.code() {
        tonic::Code::Internal => 500,
        _ => 400,
    };
    plain(http, "text/plain; charset=utf-8", message.into_bytes())
}

/// Maps the write-auth refusal onto its HTTP status: no credential is
/// `401`, a mismatching credential is `403` — the same typed split the
/// gRPC lane answers with (`UNAUTHENTICATED` / `PERMISSION_DENIED`).
fn auth_response(error: &CasproxyError) -> Response<Body> {
    let message = error.diagnostic().message().to_owned();
    match error {
        CasproxyError::WriteUnauthenticated { .. } => {
            plain(401, "text/plain; charset=utf-8", message.into_bytes())
        }
        _ => plain(403, "text/plain; charset=utf-8", message.into_bytes()),
    }
}

/// Parses the `/cache/blobs/{hash}-{size}` grammar the client spells
/// (the hash is the store's 64-hex identity; the size is advisory — the
/// stored bytes' own length is the truth).
fn parse_blob_path(path: &str) -> Option<(String, u64)> {
    let rest = path.strip_prefix(BLOB_PREFIX)?;
    let (hash, size) = rest.split_once('-')?;
    if !is_lower_hex(hash) || hash.len() != 64 {
        return None;
    }
    let size = size.parse().ok()?;
    Some((hash.to_owned(), size))
}

/// Builds the generated `reapi::Digest` the store verbs take.
fn reapi_digest(
    hash: &str,
    size: u64,
) -> hbr_remote::reapi::build::bazel::remote::execution::v2::Digest {
    hbr_remote::reapi::build::bazel::remote::execution::v2::Digest {
        hash: hash.to_owned(),
        size_bytes: i64::try_from(size).unwrap_or(i64::MAX),
    }
}

/// The body-map adapter the axum fallback needs: axum hands the request
/// over with ITS body type; the gRPC-shaped dispatch wants the tonic
/// `Body` — the same conversion `Routes::add_service` performs for the
/// gRPC services, spelled out for the fallback.
#[derive(Clone)]
pub(crate) struct ToGrpcBody<S> {
    inner: S,
}

impl<S> ToGrpcBody<S> {
    pub(crate) fn new(inner: S) -> Self {
        Self { inner }
    }
}

impl<S, B> tonic::codegen::Service<Request<B>> for ToGrpcBody<S>
where
    B: HttpBody<Data = Bytes> + Send + 'static,
    B::Error: Into<StdError>,
    S: tonic::codegen::Service<
            Request<Body>,
            Response = Response<Body>,
            Error = std::convert::Infallible,
        > + Clone
        + Send
        + Sync
        + 'static,
    S::Future: Send + 'static,
{
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<B>) -> Self::Future {
        let req = req.map(Body::new);
        Box::pin(self.inner.call(req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blob-path grammar: the documented shape parses, a foreign
    /// shape or a non-hex hash refuses.
    #[test]
    fn the_blob_path_grammar_is_the_client_spelling() {
        let hash = "a".repeat(64);
        let parsed = parse_blob_path(&format!("/cache/blobs/{hash}-26")).expect("parses");
        assert_eq!(parsed, (hash, 26));
        assert!(parse_blob_path("/cache/blobs/short-1").is_none());
        assert!(parse_blob_path("/cache/blobs/not-a-digest").is_none());
        assert!(parse_blob_path("/metrics").is_none());
    }

    /// The `HBR-2007`/`HBR-2008` split maps onto `401`/`403` — the same
    /// typed split the gRPC lane answers with.
    #[test]
    fn the_auth_split_is_the_typed_one() {
        let unauthenticated = CasproxyError::WriteUnauthenticated {
            detail: "no credential".to_owned(),
        };
        let invalid = CasproxyError::TokenInvalid {
            detail: "mismatch".to_owned(),
        };
        assert_eq!(auth_response(&unauthenticated).status(), 401);
        assert_eq!(auth_response(&invalid).status(), 403);
    }
}
