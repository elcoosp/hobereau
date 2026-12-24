//! HM-98 pin suite, slice c (the auth slice): the scope line's "mTLS,
//! bearer tokens and OIDC via the secrets layer" — A3 exercises the real
//! OIDC exchange end to end (a loopback token endpoint over real HTTP,
//! the credential riding the real CAS lane on loopback TCP), acquisition
//! and refresh running through the secrets layer, and the tokens never
//! reaching a log line (the journal's redactor).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::time::Duration;

use hbr_events::{Event, EventSink, RedactingSink, Redactor};
use hbr_model::Secret;
use hbr_remote::auth::{AuthScheme, HttpTokenTransport, OidcClient, OidcConfig};
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::DigestFunction;
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;

/// A capture sink underneath the redactor: the raw journal the
/// token-scrubbing assertions read.
#[derive(Default)]
struct CaptureSink {
    events: std::sync::Mutex<Vec<Event>>,
}

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

impl CaptureSink {
    fn messages(&self) -> Vec<String> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::Diagnostic { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }
}

/// One loopback token endpoint: answers each connection with the next
/// scripted JSON token response (real HTTP, real connections) and
/// journals the grant bodies it received.
struct TokenEndpoint {
    addr: SocketAddr,
    requests: Arc<std::sync::Mutex<Vec<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl TokenEndpoint {
    /// Serves `responses` in order.
    fn spawn(responses: &[&str]) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("binds");
        let addr = listener.local_addr().expect("addr");
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let thread_requests = Arc::clone(&requests);
        let scripted: Vec<String> = responses.iter().map(|body| (*body).to_owned()).collect();
        let handle = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            let mut served = 0_usize;
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while served < scripted.len() && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // BSD/macOS inherits O_NONBLOCK from the listener.
                        let _ = stream.set_nonblocking(false);
                        let mut raw = Vec::new();
                        let _ = stream.read_to_end(&mut raw);
                        let text = String::from_utf8_lossy(&raw).to_string();
                        thread_requests.lock().expect("requests mutex").push(text);
                        let body = scripted[served.min(scripted.len() - 1)].clone();
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: \
                                    application/json\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                        // The transport reads to EOF: close the half so
                        // the client read completes.
                        let _ = stream.flush();
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        served += 1;
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            addr,
            requests,
            handle: Some(handle),
        }
    }

    /// The grant bodies the endpoint received (the form bodies after the
    /// `\r\n\r\n` separator).
    fn grant_bodies(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("requests mutex")
            .iter()
            .filter_map(|request| request.split("\r\n\r\n").nth(1).map(str::to_owned))
            .collect()
    }
}

impl Drop for TokenEndpoint {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// HM-98 A3: "OIDC token acquisition and refresh run through the secrets
/// layer; tokens never reach logs." The full exchange: the client
/// acquires from the real loopback endpoint, the CAS lane carries the
/// `Authorization: Bearer <token>` header on the wire (the mock's
/// header journal), an expired token refreshes through the transport
/// (the endpoint sees the refresh grant), and the second wire request
/// carries the NEW token.
#[test]
fn a3_oidc_acquisition_and_refresh_run_through_the_secrets_layer() {
    let endpoint = TokenEndpoint::spawn(&[
        r#"{"access_token":"first-token","token_type":"Bearer","expires_in":1,"refresh_token":"refresh-1"}"#,
        r#"{"access_token":"second-token","token_type":"Bearer","expires_in":3600}"#,
    ]);
    let config = OidcConfig {
        token_path: "/oidc/token".to_owned(),
        client_id: "hbr-ci".to_owned(),
        scope: Some("cache.write".to_owned()),
    };
    let transport = HttpTokenTransport::new(endpoint.addr, "/oidc/token")
        .with_io_timeout(Duration::from_secs(2));
    let client = OidcClient::new(config, Arc::new(transport));

    // The first acquisition runs on the request path (the header call
    // ensures freshness): the wire request carries the minted token.
    let server = MockHttpCas::spawn().expect("reference server spawns");
    server.put_blob("aa", b"oidc bytes");
    let provider = AuthScheme::Oidc(client).as_provider();
    let backend =
        HttpCasBackend::new(server.addr(), DigestFunction::Blake3).with_credentials(provider);
    let fetched = backend.fetch("aa", 10).expect("the fetch proceeds");
    assert_eq!(fetched.as_deref(), Some(b"oidc bytes".as_slice()));
    assert_eq!(
        server.auth_headers(),
        vec!["Bearer first-token".to_owned()],
        "the token rides the wire as the Authorization header"
    );
    let grants = endpoint.grant_bodies();
    assert_eq!(grants.len(), 1);
    assert!(
        grants[0].contains("grant_type=client_credentials"),
        "the initial grant rides the body: {grants:?}"
    );

    // The token lives one second: the next wire request finds it stale,
    // refreshes through the transport (the endpoint sees the refresh
    // grant naming the refresh token — the refresh token travels only to
    // the token endpoint) and the wire carries the NEW token.
    std::thread::sleep(Duration::from_millis(1100));
    let fetched = backend.fetch("aa", 10).expect("the fetch proceeds");
    assert!(fetched.is_some());
    let grants = endpoint.grant_bodies();
    assert_eq!(grants.len(), 2);
    assert!(
        grants[1].contains("grant_type=refresh_token"),
        "the refresh grant rides the body: {grants:?}"
    );
    assert!(
        grants[1].contains("refresh_token=refresh-1"),
        "the refresh token travels only to the token endpoint: {grants:?}"
    );
    assert_eq!(
        server.auth_headers(),
        vec![
            "Bearer first-token".to_owned(),
            "Bearer second-token".to_owned()
        ],
        "the refreshed token rides the wire"
    );
}

/// The same wire, the static bearer scheme: the header rides every
/// request, built from the `Secret` at request time. The mTLS scheme
/// authenticates at the transport level — no header is produced, the
/// identity rides the TLS lane (the recorded config carrier).
#[test]
fn a3_bearer_and_mtls_schemes_shape_the_wire() {
    let server = MockHttpCas::spawn().expect("reference server spawns");
    server.put_blob("bb", b"bearer bytes");
    let backend = HttpCasBackend::new(server.addr(), DigestFunction::Blake3).with_credentials(
        AuthScheme::Bearer(Secret::new("static-bearer".to_owned())).as_provider(),
    );
    let fetched = backend.fetch("bb", 12).expect("the fetch proceeds");
    assert_eq!(fetched.as_deref(), Some(b"bearer bytes".as_slice()));
    assert_eq!(
        server.auth_headers(),
        vec!["Bearer static-bearer".to_owned()]
    );

    // mTLS: no Authorization header (the handshake is the TLS lane's).
    let identity = hbr_remote::MtlsIdentity {
        certificate_pem_path: std::path::PathBuf::from("client.pem"),
        key_pem: Secret::new("the-private-key".to_owned()),
    };
    let backend = HttpCasBackend::new(server.addr(), DigestFunction::Blake3)
        .with_credentials(AuthScheme::Mtls(identity).as_provider());
    let _ = backend.fetch("bb", 12).expect("the fetch proceeds");
    assert_eq!(
        server.auth_headers().last().expect("the journal"),
        "(none)",
        "mTLS produces no Authorization header"
    );
}

/// The log half of A3: the provider's guarded registration teaches the
/// journal's redactor the token forms, and every event through the
/// redacting sink is scrubbed — the raw token never lands in a log line.
#[test]
fn a3_tokens_never_reach_logs() {
    let token_value = "the-live-oidc-token";
    let scheme = AuthScheme::Bearer(Secret::new(token_value.to_owned()));
    let raw_sink = Arc::new(CaptureSink::default());
    let mut redactor = Redactor::new();
    scheme
        .as_provider()
        .register_with_redactor(&mut redactor)
        .expect("the guarded registration");
    let sink: Arc<dyn EventSink> = Arc::new(RedactingSink::new(raw_sink.clone(), redactor));

    // A diagnostic that quotes the token (an operator pasting the header
    // into a bug report, say) is scrubbed on the way into the journal.
    sink.emit(Event::Diagnostic {
        action_id: String::new(),
        code: "HBR-1901".to_owned(),
        message: format!("the exchange used Bearer {token_value} and failed"),
    });
    sink.emit(Event::Diagnostic {
        action_id: String::new(),
        code: "HBR-1902".to_owned(),
        message: "an unrelated diagnostic".to_owned(),
    });
    let messages = raw_sink.messages();
    assert_eq!(messages.len(), 2);
    assert!(
        !messages[0].contains(token_value),
        "the token never reaches the journal: {:?}",
        messages[0]
    );
    assert!(
        messages[1].contains("an unrelated diagnostic"),
        "unrelated text is untouched"
    );

    // The OIDC client's guarded path registers BOTH tokens (access and
    // refresh); its header-building never stores the token anywhere
    // formattable.
    let endpoint = TokenEndpoint::spawn(&[
        r#"{"access_token":"a-1","token_type":"Bearer","expires_in":3600,"refresh_token":"r-1"}"#,
    ]);
    let client = OidcClient::new(
        OidcConfig {
            token_path: "/oidc/token".to_owned(),
            client_id: "hbr-ci".to_owned(),
            scope: None,
        },
        Arc::new(HttpTokenTransport::new(endpoint.addr, "/oidc/token")),
    );
    client.acquire().expect("the grant succeeds");
    let mut redactor = Redactor::new();
    client
        .register_with_redactor(&mut redactor)
        .expect("the guarded registration");
    let scrubbed = redactor.redact_text("used Bearer a-1 with r-1 in flight");
    assert!(
        !scrubbed.contains("a-1") && !scrubbed.contains("r-1"),
        "both token forms are scrubbed: {scrubbed}"
    );
}
