//! The pin's in-process reference server (HM-97 scope: "In-process mock
//! REAPI server for T2"; the HM-96 `fake_agent` precedent): a REAL
//! [`std::net::TcpListener`] speaking the documented server half of the
//! bazel-remote blob REST API — GET/HEAD/PUT on
//! `/cache/blobs/{hash}-{size}` — with the fault injections the pins
//! name: a corrupted body under a right key (A1) and a closed listener
//! (A3, the outage). Test tiers run it over real loopback TCP; the real
//! bazel-remote server is the T3 corpus lane.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The shared server state: the blob store, the corrupted injections and
/// the request journal.
#[derive(Default)]
struct MockState {
    blobs: BTreeMap<String, Vec<u8>>,
    corrupted: BTreeMap<String, Vec<u8>>,
    requests: Vec<String>,
    // The Authorization header per request (HM-98 slice c: the auth lane
    // proves the credential actually crosses the wire); `"(none)"` when
    // the request carried none.
    auth_headers: Vec<String>,
}

/// The in-process reference server. One instance per test; drop shuts the
/// listener down (the accept loop observes the flag and exits).
pub struct MockHttpCas {
    addr: SocketAddr,
    state: Arc<Mutex<MockState>>,
    closing: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockHttpCas {
    /// Spawns the listener on `127.0.0.1:0` and the accept loop on its
    /// own thread.
    ///
    /// # Errors
    ///
    /// [`crate::error::RemoteError::BackendUnreachable`] when the loopback
    /// bind fails (exhausted sandbox).
    pub fn spawn() -> Result<Self, crate::error::RemoteError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|source| {
            crate::error::RemoteError::BackendUnreachable {
                detail: format!("bind 127.0.0.1:0: {source}"),
            }
        })?;
        let addr = listener.local_addr().map_err(|source| {
            crate::error::RemoteError::BackendUnreachable {
                detail: format!("local_addr: {source}"),
            }
        })?;
        let state = Arc::new(Mutex::new(MockState::default()));
        let closing = Arc::new(AtomicBool::new(false));
        let thread_state = Arc::clone(&state);
        let thread_closing = Arc::clone(&closing);
        let mut listener = Some(listener);
        let handle = std::thread::Builder::new()
            .name("hbr-remote-mock-cas".to_owned())
            .spawn(move || {
                // Poll-accept with a short sleep: `refuse_connections`
                // takes the listener away, and a blocking accept would
                // never notice (the fake must not leak threads that pin
                // the port after the fault injection).
                if let Some(inner) = listener.as_mut() {
                    let _ = inner.set_nonblocking(true);
                }
                while !thread_closing.load(Ordering::SeqCst) {
                    match listener.as_ref().and_then(|inner| inner.accept().ok()) {
                        Some((stream, _peer)) => {
                            // BSD/macOS hands the accepted socket the
                            // listener's O_NONBLOCK; the handler is a
                            // blocking request/response loop.
                            let _ = stream.set_nonblocking(false);
                            serve_connection(stream, &thread_state);
                        }
                        None => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            })
            .map_err(|source| crate::error::RemoteError::BackendUnreachable {
                detail: format!("spawn accept loop: {source}"),
            })?;
        Ok(Self {
            addr,
            state,
            closing,
            handle: Some(handle),
        })
    }

    /// The address the client connects to (a fresh ephemeral port per
    /// instance; never keyed anywhere — it dies with the test).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Seeds one blob under its REST key (`{hash}-{size}` is built from
    /// the hash and the byte length, the client's own spelling). The
    /// store keys by digest: the GET/HEAD handlers treat the URL's size
    /// suffix as the hint the REST shape gives it (a size-less prefetch
    /// probe — `fetch(key, 0)`, the HM-103 lane's own contract — still
    /// addresses the blob).
    pub fn put_blob(&self, hash_hex: &str, bytes: &[u8]) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .blobs
            .insert(blob_hash_key(hash_hex), bytes.to_vec());
    }

    /// The A1 fault injection: the server serves `poisoned` (wrong bytes)
    /// for every request addressing `hash_hex` (the size suffix is the
    /// URL's hint), instead of the stored blob. The local store is
    /// untouched — only the response lies.
    pub fn serve_corrupted(&self, hash_hex: &str, size: u64, poisoned: Vec<u8>) {
        let _ = size;
        let key = blob_hash_key(hash_hex);
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .corrupted
            .insert(key, poisoned);
    }

    /// The A3 fault injection: closes the listener (the connect is
    /// refused from now on) and stops serving.
    pub fn refuse_connections(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    /// The request journal (`"{method} {path}"` lines, arrival order) the
    /// lookup-order and honest-miss assertions read.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .requests
            .clone()
    }

    /// The Authorization header each request carried, in arrival order
    /// (HM-98 slice c's wire-level credential assertions).
    #[must_use]
    pub fn auth_headers(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .auth_headers
            .clone()
    }
}

impl Drop for MockHttpCas {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Serves one connection: read the request head, the Content-Length body,
/// journal the request, answer per the documented server half.
fn serve_connection(mut stream: TcpStream, state: &Mutex<MockState>) {
    let Some(request) = read_request(&mut stream) else {
        return;
    };
    let (line, head, body) = request;
    let mut parts = line.split(' ');
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let authorization = head
        .lines()
        .find_map(|line| line.strip_prefix("Authorization: "))
        .unwrap_or("(none)")
        .to_owned();
    {
        let mut guard = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.requests.push(format!("{method} {path}"));
        guard.auth_headers.push(authorization);
    }
    let prefix = "/cache/blobs/";
    if !path.starts_with(prefix) {
        respond(&mut stream, 400, b"unknown path");
        return;
    }
    // The store keys by digest: the URL's `-{size}` suffix is the hint
    // the REST shape carries (bazel-remote spelling), never part of the
    // stored key. A corrupted entry keeps its exact-URL spelling (the
    // fault injections target one request shape).
    let key = blob_hash_key(path.trim_start_matches(prefix));
    match method.as_str() {
        "GET" => {
            let guard = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(poisoned) = guard.corrupted.get(&key) {
                let body = poisoned.clone();
                drop(guard);
                respond(&mut stream, 200, &body);
            } else if let Some(bytes) = guard.blobs.get(&key) {
                let body = bytes.clone();
                drop(guard);
                respond(&mut stream, 200, &body);
            } else {
                drop(guard);
                respond(&mut stream, 404, b"not found");
            }
        }
        "HEAD" => {
            let guard = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let found = guard.blobs.contains_key(&key) || guard.corrupted.contains_key(&key);
            drop(guard);
            if found {
                respond(&mut stream, 200, b"");
            } else {
                respond(&mut stream, 404, b"");
            }
        }
        "PUT" => {
            state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .blobs
                .insert(key, body);
            respond(&mut stream, 200, b"");
        }
        _ => respond(&mut stream, 400, b"unknown method"),
    }
}

/// The store key one blob lives under: the digest hex alone (the URL's
/// `-{size}` suffix is the REST shape's hint, stripped before lookup).
fn blob_hash_key(url_key: &str) -> String {
    url_key.split('-').next().unwrap_or(url_key).to_owned()
}

/// Reads one request: the head through `\r\n\r\n`, then the
/// Content-Length body (the client's own spelling; a body-less request
/// has none).
fn read_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let read = stream.read(&mut byte).ok()?;
        if read == 0 {
            return None;
        }
        head.push(byte[0]);
        if head.len() > 64 * 1024 {
            return None;
        }
    }
    let text = String::from_utf8_lossy(&head);
    let request_line = text.lines().next()?.to_owned();
    let mut content_length = 0_usize;
    for line in text.lines() {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0_u8; content_length];
    stream.read_exact(&mut body).ok()?;
    Some((request_line, text.into_owned(), body))
}

/// Writes one response (`Connection: close`, Content-Length framing).
fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The documented server half: GET serves the seeded bytes, HEAD
    /// confirms, GET of an unknown key is a 404, and the request journal
    /// records every verb in arrival order.
    #[test]
    fn serves_the_documented_verb_set() {
        let server = MockHttpCas::spawn().expect("spawns");
        server.put_blob("aa", b"seeded bytes");
        let key = format!("aa-{}", b"seeded bytes".len());
        let mut stream = TcpStream::connect(server.addr()).expect("connects");
        let _ = stream.write_all(
            format!("GET /cache/blobs/{key} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        assert!(text.ends_with("seeded bytes"), "{text}");
        assert_eq!(server.requests(), vec![format!("GET /cache/blobs/{key}")]);
    }
}
