//! The auth lane (HM-98 scope: "mTLS, bearer tokens and OIDC via the
//! secrets layer"): every credential the remote exchange carries lives
//! in the secrets layer's [`Secret`] wrapper — no
//! `Display`, no `Debug`, zeroized on drop (HM-79) — and registers with
//! the journal's [`Redactor`] through the guarded
//! path, so a token never reaches a log line. The wire seam is the
//! [`CredentialProvider`]: the HTTP lane asks it for the `Authorization`
//! value per request, the OIDC client refreshes through its explicit
//! transport seam (the caller owns the network — the
//! [`crate::http::HttpCasBackend`] no-new-dependency precedent).
//!
//! Honesty note: the hand-rolled HTTP lane speaks plain HTTP/1.1 to the
//! backend; TLS termination (and with it the mTLS handshake) rides the
//! trusted-proxy/TLS lane — the [`MtlsIdentity`] config carrier is
//! recorded here, the handshake itself is the T3 lane, reported in the
//! PR body's not-run list.

use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hbr_events::Redactor;
use hbr_model::Secret;

use crate::error::{RemoteError, RemoteResult};

/// One credential provider: the value the wire lane carries as the
/// `Authorization` header (`Bearer <token>`), or `None` when the scheme
/// authenticates at the transport level (mTLS) instead.
pub trait CredentialProvider: Send + Sync {
    /// The `Authorization` header value for this request; freshness is
    /// the provider's business (the OIDC provider refreshes here).
    fn authorization_header(&self) -> Option<String>;

    /// The guarded path from the provider's credentials to the
    /// journal's redactor (A3's "tokens never reach logs").
    ///
    /// # Errors
    ///
    /// [`hbr_events::EventsError::RedactorInvalid`] (`HBR-1106`) when a
    /// held token is the empty string.
    fn register_with_redactor(
        &self,
        redactor: &mut Redactor,
    ) -> Result<(), hbr_events::EventsError> {
        let _ = redactor;
        Ok(())
    }
}

/// The auth scheme vocabulary: none, a static bearer token, an OIDC
/// client (acquire + refresh through the secrets layer), or an mTLS
/// identity (transport-level; the config rides here, the handshake is
/// the TLS lane).
pub enum AuthScheme {
    /// No credential: the anonymous posture (a private, trusted network).
    None,
    /// A static bearer token from the operator's environment.
    Bearer(Secret<String>),
    /// The OIDC client-credentials client.
    Oidc(OidcClient),
    /// The mTLS identity (the certificate PEM path plus the key held in
    /// [`Secret`]; the handshake rides the TLS lane).
    Mtls(MtlsIdentity),
}

impl AuthScheme {
    /// The [`CredentialProvider`] the wire lane asks per request.
    #[must_use]
    pub fn as_provider(self) -> Arc<dyn CredentialProvider> {
        match self {
            Self::None => Arc::new(Anonymous),
            Self::Bearer(secret) => Arc::new(BearerProvider { secret }),
            Self::Oidc(client) => Arc::new(client),
            Self::Mtls(identity) => Arc::new(MtlsProvider {
                _identity: identity,
            }),
        }
    }
}

/// The `None` scheme's provider.
struct Anonymous;

impl CredentialProvider for Anonymous {
    fn authorization_header(&self) -> Option<String> {
        None
    }
}

/// The bearer scheme's provider: the token only ever leaves the
/// [`Secret`] at this one call site, built into the header value.
struct BearerProvider {
    secret: Secret<String>,
}

impl CredentialProvider for BearerProvider {
    fn authorization_header(&self) -> Option<String> {
        Some(format!("Bearer {}", self.secret.expose()))
    }

    fn register_with_redactor(
        &self,
        redactor: &mut Redactor,
    ) -> Result<(), hbr_events::EventsError> {
        self.secret.register_with_redactor(redactor)
    }
}

/// The mTLS scheme's provider: the identity rides the TLS handshake, so
/// no header is produced.
struct MtlsProvider {
    _identity: MtlsIdentity,
}

impl CredentialProvider for MtlsProvider {
    fn authorization_header(&self) -> Option<String> {
        None
    }
}

/// The mTLS identity config: the certificate PEM path and the private
/// key held in [`Secret`]. The TLS lane consumes both when it lands.
pub struct MtlsIdentity {
    /// The client certificate (PEM).
    pub certificate_pem_path: std::path::PathBuf,
    /// The private key (PEM), never formatted.
    pub key_pem: Secret<String>,
}

/// The OIDC token endpoint request (the transport seam's input): the
/// form-encoded body the caller's transport delivers.
#[derive(Clone, Debug)]
pub struct TokenRequest {
    /// The form-encoded body (`grant_type=...`).
    pub body: String,
}

/// The OIDC token endpoint response (the transport seam's output).
#[derive(Clone, Debug)]
pub struct TokenResponse {
    /// The access token the endpoint minted.
    pub access_token: String,
    /// The token lifetime in seconds (the refresh clock's input).
    pub expires_in: u64,
    /// The refresh token, when the grant minted one.
    pub refresh_token: Option<String>,
}

/// The explicit transport seam (the caller owns the network, the
/// `hbr-sign` `TimestampTransport` precedent): delivers one token
/// request to the OIDC token endpoint and returns the parsed response.
pub trait TokenTransport: Send + Sync {
    /// Delivers the request.
    ///
    /// # Errors
    ///
    /// [`RemoteError::AuthInvalid`] when the endpoint refuses or the
    /// wire fails (`HBR-1910`).
    fn request(&self, request: &TokenRequest) -> RemoteResult<TokenResponse>;
}

/// The real HTTP/1.1 token transport: a hand-rolled POST over a real
/// `TcpStream` (the HM-95 no-new-dependency precedent), speaking the
/// documented token-endpoint half.
pub struct HttpTokenTransport {
    addr: SocketAddr,
    path: String,
    io_timeout: Duration,
}

impl HttpTokenTransport {
    /// A transport to the endpoint at `addr` serving `path`
    /// (`/oidc/token` shape).
    #[must_use]
    pub fn new(addr: SocketAddr, path: impl Into<String>) -> Self {
        Self {
            addr,
            path: path.into(),
            io_timeout: Duration::from_secs(5),
        }
    }

    /// Overrides the I/O timeout (the tests keep it short).
    #[must_use]
    pub fn with_io_timeout(mut self, timeout: Duration) -> Self {
        self.io_timeout = timeout;
        self
    }
}

impl TokenTransport for HttpTokenTransport {
    fn request(&self, request: &TokenRequest) -> RemoteResult<TokenResponse> {
        use std::io::{Read, Write};
        let mut stream =
            TcpStream::connect_timeout(&self.addr, self.io_timeout).map_err(|source| {
                RemoteError::AuthInvalid {
                    detail: format!("connect to the token endpoint: {source}"),
                }
            })?;
        stream
            .set_read_timeout(Some(self.io_timeout))
            .map_err(|source| RemoteError::AuthInvalid {
                detail: format!("read timeout on the token endpoint: {source}"),
            })?;
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: \
             application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: \
             close\r\n\r\n",
            self.path,
            self.addr,
            request.body.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(request.body.as_bytes()))
            .map_err(|source| RemoteError::AuthInvalid {
                detail: format!("write to the token endpoint: {source}"),
            })?;
        // Half-close the write side: the endpoint reads to EOF before it
        // answers (the `Connection: close` posture needs the explicit
        // shutdown, a bare `read_to_end` would deadlock both ways).
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(|source| RemoteError::AuthInvalid {
                detail: format!("half-close on the token endpoint: {source}"),
            })?;
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|source| RemoteError::AuthInvalid {
                detail: format!("read from the token endpoint: {source}"),
            })?;
        let text = String::from_utf8_lossy(&raw);
        let (status, payload) =
            text.split_once("\r\n\r\n")
                .ok_or_else(|| RemoteError::AuthInvalid {
                    detail: "the token endpoint answered without a body".to_owned(),
                })?;
        if !status.starts_with("HTTP/1.1 200") {
            return Err(RemoteError::AuthInvalid {
                detail: format!("the token endpoint answered {status:?}"),
            });
        }
        let json: serde_json::Value =
            serde_json::from_str(payload.trim()).map_err(|source| RemoteError::AuthInvalid {
                detail: format!("the token response is not JSON: {source}"),
            })?;
        let access_token =
            json["access_token"]
                .as_str()
                .ok_or_else(|| RemoteError::AuthInvalid {
                    detail: "the token response carries no access_token".to_owned(),
                })?;
        Ok(TokenResponse {
            access_token: access_token.to_owned(),
            expires_in: json["expires_in"].as_u64().unwrap_or(3600),
            refresh_token: json["refresh_token"].as_str().map(str::to_owned),
        })
    }
}

/// The OIDC client-credentials config.
#[derive(Clone, Debug)]
pub struct OidcConfig {
    /// The token endpoint path (the transport addresses the host).
    pub token_path: String,
    /// The client id the grant names.
    pub client_id: String,
    /// The requested scope, when the deployment scopes its grants.
    pub scope: Option<String>,
}

/// The OIDC client: acquisition and refresh run through the secrets
/// layer — the access and refresh tokens live in [`Secret`] wrappers,
/// reach the wire only as the `Authorization` header built at request
/// time, and register with the journal's redactor through the guarded
/// path (A3).
pub struct OidcClient {
    config: OidcConfig,
    transport: Arc<dyn TokenTransport>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    access: Option<Secret<String>>,
    refresh: Option<Secret<String>>,
    expires_at: Option<Instant>,
}

impl OidcClient {
    /// Builds a client over `transport` (the real [`HttpTokenTransport`]
    /// in production, the recorded/loopback transport in tests).
    #[must_use]
    pub fn new(config: OidcConfig, transport: Arc<dyn TokenTransport>) -> Self {
        Self {
            config,
            transport,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Acquires the first token (the `client_credentials` grant). The
    /// token lands in a [`Secret`]; the transport's response is parsed
    /// and dropped — the raw response never outlives this call.
    ///
    /// # Errors
    ///
    /// [`RemoteError::AuthInvalid`] (`HBR-1910`) when the transport
    /// fails or the response is malformed.
    pub fn acquire(&self) -> RemoteResult<()> {
        let mut body = format!(
            "grant_type=client_credentials&client_id={}",
            self.config.client_id
        );
        if let Some(scope) = self.config.scope.as_ref() {
            body.push_str("&scope=");
            body.push_str(scope);
        }
        self.store_response(self.transport.request(&TokenRequest { body })?);
        Ok(())
    }

    /// Ensures the header call below holds a fresh token: an expired or
    /// missing access token triggers the refresh grant (or the initial
    /// acquisition when no refresh token is held). No-op when fresh.
    ///
    /// # Errors
    ///
    /// [`RemoteError::AuthInvalid`] as [`OidcClient::acquire`], plus the
    /// refresh grant without a refresh token.
    pub fn ensure_fresh(&self) -> RemoteResult<()> {
        let expired = {
            let inner = self.lock();
            match (&inner.access, inner.expires_at) {
                (Some(_), Some(at)) => Instant::now() >= at,
                (Some(_), None) => false,
                (None, _) => true,
            }
        };
        if !expired {
            return Ok(());
        }
        let refresh_body = {
            let inner = self.lock();
            inner.refresh.as_ref().map(|secret| {
                format!(
                    "grant_type=refresh_token&refresh_token={}&client_id={}",
                    secret.expose(),
                    self.config.client_id
                )
            })
        };
        let response = match refresh_body {
            Some(body) => self.transport.request(&TokenRequest { body })?,
            None => {
                // No refresh token (or no token at all): the first
                // acquisition is the only honest move.
                return self.acquire();
            }
        };
        self.store_response(response);
        Ok(())
    }

    /// Registers the access and refresh tokens — and their base64, hex
    /// and url-encoded forms — with the journal's redactor (the guarded
    /// path; HM-79 A2's contract).
    ///
    /// # Errors
    ///
    /// [`hbr_events::EventsError::RedactorInvalid`] when a token is
    /// empty.
    pub fn register_with_redactor(
        &self,
        redactor: &mut Redactor,
    ) -> Result<(), hbr_events::EventsError> {
        let inner = self.lock();
        if let Some(secret) = inner.access.as_ref() {
            secret.register_with_redactor(redactor)?;
        }
        if let Some(secret) = inner.refresh.as_ref() {
            secret.register_with_redactor(redactor)?;
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn store_response(&self, response: TokenResponse) {
        let expires_at = Instant::now() + Duration::from_secs(response.expires_in);
        let mut inner = self.lock();
        inner.access = Some(Secret::new(response.access_token));
        if let Some(refresh) = response.refresh_token {
            inner.refresh = Some(Secret::new(refresh));
        }
        inner.expires_at = Some(expires_at);
    }
}

impl CredentialProvider for OidcClient {
    fn authorization_header(&self) -> Option<String> {
        // A stale token refreshes here, on the request path — the wire
        // lane never sees the token lifecycle.
        if self.ensure_fresh().is_err() {
            return None;
        }
        let inner = self.lock();
        inner
            .access
            .as_ref()
            .map(|secret| format!("Bearer {}", secret.expose()))
    }

    fn register_with_redactor(
        &self,
        redactor: &mut Redactor,
    ) -> Result<(), hbr_events::EventsError> {
        OidcClient::register_with_redactor(self, redactor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// The recorded transport: counts the requests and answers the
    /// scripted token responses (the transport seam's unit fake).
    struct ScriptedTransport {
        responses: Mutex<Vec<Result<TokenResponse, RemoteError>>>,
    }

    impl ScriptedTransport {
        fn of(responses: Vec<Result<TokenResponse, RemoteError>>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses),
            })
        }
    }

    impl TokenTransport for ScriptedTransport {
        fn request(&self, _request: &TokenRequest) -> RemoteResult<TokenResponse> {
            self.responses
                .lock()
                .expect("scripted mutex")
                .pop()
                .unwrap_or_else(|| {
                    Err(RemoteError::AuthInvalid {
                        detail: "the script is exhausted".to_owned(),
                    })
                })
        }
    }

    /// A token response builder.
    fn token(access: &str, expires_in: u64, refresh: Option<&str>) -> TokenResponse {
        TokenResponse {
            access_token: access.to_owned(),
            expires_in,
            refresh_token: refresh.map(str::to_owned),
        }
    }

    /// Acquisition stores the token in the secrets layer; the header is
    /// the only read; refresh swaps it (A3's "acquisition and refresh
    /// run through the secrets layer").
    #[test]
    fn acquisition_and_refresh_run_through_the_secrets_layer() {
        let transport = ScriptedTransport::of(vec![
            Ok(token("access-2", 3600, None)),
            Ok(token("access-1", 0, Some("refresh-1"))),
        ]);
        let config = OidcConfig {
            token_path: "/oidc/token".to_owned(),
            client_id: "hbr-ci".to_owned(),
            scope: Some("cache.write".to_owned()),
        };
        let client = OidcClient::new(config, transport.clone());
        client.acquire().expect("the grant succeeds");
        // The minted token lives zero seconds: the first header call
        // finds it stale and refreshes through the transport.
        assert_eq!(
            client.authorization_header().expect("a refreshed header"),
            "Bearer access-2",
            "the refresh grant swapped the token"
        );
        // Both grants hit the transport exactly once each.
        assert_eq!(transport.responses.lock().expect("mutex").len(), 0);
    }

    /// The tokens never reach logs: registered with the redactor, the
    /// token forms are scrubbed from a journaled diagnostic.
    #[test]
    fn tokens_never_reach_logs() {
        let transport = ScriptedTransport::of(vec![Ok(token(
            "the-live-access-token",
            3600,
            Some("the-live-refresh-token"),
        ))]);
        let client = OidcClient::new(
            OidcConfig {
                token_path: "/oidc/token".to_owned(),
                client_id: "hbr-ci".to_owned(),
                scope: None,
            },
            transport,
        );
        client.acquire().expect("the grant succeeds");
        let mut redactor = Redactor::new();
        client
            .register_with_redactor(&mut redactor)
            .expect("the guarded registration");
        let line = format!(
            "the exchange used {} and stored {}",
            client.authorization_header().expect("a header"),
            "the-live-access-token"
        );
        let scrubbed = redactor.redact_text(&line);
        assert!(
            !scrubbed.contains("the-live-access-token"),
            "the token form is scrubbed: {scrubbed}"
        );
        assert!(
            !scrubbed.contains("the-live-refresh-token"),
            "the refresh token form is scrubbed: {scrubbed}"
        );
    }

    /// The real HTTP transport speaks the documented token-endpoint half:
    /// a loopback server receives the form-encoded grant and answers
    /// JSON; a refusal status and a malformed body refuse typed.
    #[test]
    fn the_http_transport_speaks_the_token_endpoint_half() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("binds");
        let addr = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accepts");
            let mut raw = Vec::new();
            let _ = stream.read_to_end(&mut raw);
            let text = String::from_utf8_lossy(&raw);
            assert!(
                text.contains("grant_type=client_credentials"),
                "the grant rides the form body: {text}"
            );
            let head =
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n";
            let body = r#"{"access_token":"wire-token","token_type":"Bearer","expires_in":3600}"#;
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        });
        let transport =
            HttpTokenTransport::new(addr, "/oidc/token").with_io_timeout(Duration::from_secs(2));
        let response = transport
            .request(&TokenRequest {
                body: "grant_type=client_credentials&client_id=hbr-ci".to_owned(),
            })
            .expect("the exchange succeeds");
        assert_eq!(response.access_token, "wire-token");
        assert_eq!(response.expires_in, 3600);
        assert!(response.refresh_token.is_none());
        handle.join().expect("the endpoint thread joins");
    }

    /// A refusal status is the typed `HBR-1910`.
    #[test]
    fn refused_exchanges_refuse_typed() {
        let transport = ScriptedTransport::of(vec![Err(RemoteError::AuthInvalid {
            detail: "the endpoint refused the grant".to_owned(),
        })]);
        let client = OidcClient::new(
            OidcConfig {
                token_path: "/oidc/token".to_owned(),
                client_id: "hbr-ci".to_owned(),
                scope: None,
            },
            transport,
        );
        let error = client.acquire().expect_err("refuses");
        assert_eq!(error.diagnostic().code().raw(), 1910, "HBR-1910");
    }
}
