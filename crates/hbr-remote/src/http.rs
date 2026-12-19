//! The bazel-remote-style HTTP CAS lane (HM-97 scope: "also http(s)
//! backends"): a hand-rolled HTTP/1.1 client over a real
//! [`std::net::TcpStream`], following the HM-95 precedent — no new
//! dependency where the documented surface is a fixed verb set. The
//! documented REST shape is GET/HEAD/PUT on `/cache/blobs/{hash}-{size}`:
//! `200` serves (or confirms) the bytes, `404` is an honest miss, any
//! other status is a typed invalid response (`HBR-1903`), and a dead
//! connection is the typed outage (`HBR-1901`). The real bazel-remote
//! server is the T3 corpus lane; the in-process reference server
//! ([`crate::mock_cas::MockHttpCas`]) is the T2 seam these bytes run
//! against in tests and CI.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use crate::backend::BlobBackend;
use crate::digest::DigestFunction;
use crate::error::{RemoteError, RemoteResult};

/// The response cap (1 GiB): a cache client must be able to receive a
/// linker artifact, but a runaway peer cannot stream unbounded bytes.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024 * 1024;

/// The read of one HTTP/1.1 exchange: status code plus body.
struct HttpResponse {
    status: u16,
    body: Vec<u8>,
}

/// The HTTP CAS backend: bazel-remote's documented blob REST API over
/// TCP. The backend's digest function is its configuration (the lane has
/// no Capabilities endpoint; the recorded table pins bazel-remote to
/// SHA-256, ADR-0030). The credential provider (HM-98 slice c) rides
/// every request: the `Authorization` header is built per exchange from
/// the secrets layer, never stored on the backend.
#[derive(Clone)]
pub struct HttpCasBackend {
    addr: SocketAddr,
    function: DigestFunction,
    io_timeout: Duration,
    credentials: Option<Arc<dyn crate::auth::CredentialProvider>>,
}

impl HttpCasBackend {
    /// Creates a backend for one server address. The I/O timeout covers
    /// connect, write and read (a stalled peer degrades as an outage,
    /// never as a hang).
    #[must_use]
    pub fn new(addr: SocketAddr, function: DigestFunction) -> Self {
        Self {
            addr,
            function,
            io_timeout: Duration::from_secs(10),
            credentials: None,
        }
    }

    /// Sets the credential provider (HM-98 slice c: "mTLS, bearer tokens
    /// and OIDC via the secrets layer"): every exchange asks the provider
    /// for its `Authorization` value at request time — the OIDC client
    /// refreshes here, on the request path.
    #[must_use]
    pub fn with_credentials(mut self, provider: Arc<dyn crate::auth::CredentialProvider>) -> Self {
        self.credentials = Some(provider);
        self
    }

    /// Overrides the I/O timeout (the outage tests keep it short).
    #[must_use]
    pub fn with_io_timeout(mut self, timeout: Duration) -> Self {
        self.io_timeout = timeout;
        self
    }

    /// One HTTP/1.1 exchange over a fresh connection (every request sends
    /// `Connection: close`, so the answer is the status line, the headers
    /// and the body until the peer closes).
    fn request(&self, method: &str, path: &str, body: Option<&[u8]>) -> RemoteResult<HttpResponse> {
        let mut stream =
            TcpStream::connect_timeout(&self.addr, self.io_timeout).map_err(|source| {
                RemoteError::BackendUnreachable {
                    detail: format!("connect {}: {source}", self.addr),
                }
            })?;
        stream
            .set_read_timeout(Some(self.io_timeout))
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("read timeout {}: {source}", self.addr),
            })?;
        stream
            .set_write_timeout(Some(self.io_timeout))
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("write timeout {}: {source}", self.addr),
            })?;
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            self.addr
        );
        if let Some(value) = self
            .credentials
            .as_ref()
            .and_then(|provider| provider.authorization_header())
        {
            request.push_str("Authorization: ");
            request.push_str(&value);
            request.push_str("\r\n");
        }
        if let Some(bytes) = body {
            request.push_str("Content-Length: ");
            request.push_str(&bytes.len().to_string());
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .map_err(|source| RemoteError::BackendUnreachable {
                detail: format!("write {}: {source}", self.addr),
            })?;
        if let Some(bytes) = body {
            stream
                .write_all(bytes)
                .map_err(|source| RemoteError::BackendUnreachable {
                    detail: format!("write {}: {source}", self.addr),
                })?;
        }
        let mut raw = Vec::new();
        let mut chunk = [0_u8; 16 * 1024];
        loop {
            let read = stream.read(&mut chunk).map_err(|source| {
                if source.kind() == ErrorKind::WouldBlock || source.kind() == ErrorKind::TimedOut {
                    RemoteError::BackendUnreachable {
                        detail: format!("read timed out after {:?}", self.io_timeout),
                    }
                } else {
                    RemoteError::BackendUnreachable {
                        detail: format!("read {}: {source}", self.addr),
                    }
                }
            })?;
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..read]);
            if raw.len() > MAX_RESPONSE_BYTES {
                return Err(RemoteError::ResponseInvalid {
                    detail: format!("response over the {MAX_RESPONSE_BYTES}-byte cap"),
                });
            }
        }
        parse_response(&raw)
    }
}

impl BlobBackend for HttpCasBackend {
    fn digest_function(&self) -> DigestFunction {
        self.function
    }

    fn fetch(&self, hash_hex: &str, size: u64) -> RemoteResult<Option<Vec<u8>>> {
        let path = format!("/cache/blobs/{hash_hex}-{size}");
        let response = self.request("GET", &path, None)?;
        match response.status {
            200 => Ok(Some(response.body)),
            404 => Ok(None),
            status => Err(RemoteError::ResponseInvalid {
                detail: format!("status {status} for GET {path}"),
            }),
        }
    }

    fn contains(&self, hash_hex: &str, size: u64) -> RemoteResult<bool> {
        let path = format!("/cache/blobs/{hash_hex}-{size}");
        let response = self.request("HEAD", &path, None)?;
        match response.status {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(RemoteError::ResponseInvalid {
                detail: format!("status {status} for HEAD {path}"),
            }),
        }
    }

    fn put(&self, hash_hex: &str, bytes: &[u8]) -> RemoteResult<()> {
        let path = format!("/cache/blobs/{hash_hex}-{}", bytes.len());
        let response = self.request("PUT", &path, Some(bytes))?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(RemoteError::ResponseInvalid {
                detail: format!("status {} for PUT {path}", response.status),
            })
        }
    }
}

/// Parses the status line, the headers (Content-Length is honored when
/// present) and the body from one raw response.
fn parse_response(raw: &[u8]) -> RemoteResult<HttpResponse> {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| RemoteError::ResponseInvalid {
            detail: "no header terminator".to_owned(),
        })?;
    let headers =
        std::str::from_utf8(&raw[..header_end]).map_err(|source| RemoteError::ResponseInvalid {
            detail: format!("headers are not UTF-8: {source}"),
        })?;
    let mut lines = headers.lines();
    let status_line = lines.next().ok_or_else(|| RemoteError::ResponseInvalid {
        detail: "empty response".to_owned(),
    })?;
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| RemoteError::ResponseInvalid {
            detail: format!("unreadable status line: {status_line:?}"),
        })?;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = raw[header_end + 4..].to_vec();
    if let Some(len) = content_length.filter(|len| body.len() > *len) {
        body.truncate(len);
    }
    Ok(HttpResponse { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parser's typed refusals: a missing header terminator and an
    /// unreadable status line are `HBR-1903`, never a guess.
    #[test]
    fn malformed_responses_are_typed() {
        assert!(parse_response(b"no terminator at all").is_err());
        let raw = b"HTTP/1.1 NONUMBER\r\n\r\n";
        assert!(parse_response(raw).is_err());
        let ok = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        let response = parse_response(ok).expect("parses");
        assert_eq!(response.status, 404);
        assert!(response.body.is_empty(), "a 404 carries no body");
    }

    /// Content-Length truncates the buffered body (a keep-alive peer that
    /// ignored `Connection: close` cannot smear the next frame into this
    /// body).
    #[test]
    fn content_length_bounds_the_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nreal-bytes-that-overrun";
        let response = parse_response(raw).expect("parses");
        assert_eq!(response.body, b"real-".to_vec());
    }
}
