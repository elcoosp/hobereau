//! The sans-IO Notary API client (HM-85): submission, upload
//! credentials, status polling and log retrieval against the service
//! Apple documents at `appstoreconnect.apple.com/notary` (the Notary API
//! v2 paths ride under `/v2/submissions`). The client rides the same
//! ES256 JWT auth as the App Store Connect client — Apple's guide: "Use
//! the same key to sign tokens for the notary service that you use for
//! the App Store Connect API" — and never opens a socket: the transport
//! seam is [`NotaryTransport`], the recorded-fixture mock server
//! ([`NotaryReplayServer`](crate::notary_replay::NotaryReplayServer))
//! replays the
//! documented shapes at the T2 lane, and the real HTTPS edge rides the
//! T3/T4 lane.
//!
//! Plan pins, quoted verbatim from `milestones/HM-85.md`:
//!
//! > **A1** "The Notary API client submits, polls and fetches logs
//! > against a recorded-fixture mock server; every status maps to a
//! > typed outcome."
//!
//! > **A3** "Uploads and other write operations are dry-run by default
//! > and require --allow-writes."
//!
//! The write posture is the HM-81 [`WriteMode`]: the submission (the
//! operation that mints the S3 upload credentials) refuses with
//! `HBR-1503` in the default dry-run posture and previews through
//! [`NotaryClient::plan_submit`]; [`WriteMode::AllowWrites`] — the
//! `--allow-writes` CLI posture — emits it. The status and log reads
//! never gate.

use crate::auth::AscAuth;
use crate::client::{AscMethod, WriteMode};
use crate::error::{DistError, DistResult};
use crate::transport::AscResponse;
use hbr_model::Secret;
use serde_json::Value;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// The notary service origin Apple documents for the Notary API (the
/// v2 submission paths hang under it).
pub const NOTARY_API_ORIGIN: &str = "https://appstoreconnect.apple.com/notary";

/// The JSON content type every request body carries (the same shape the
/// ASC client rides).
const JSON_CONTENT_TYPE: &str = "application/json";

/// The spec of a notarization submission (the `NewSubmissionRequest`
/// body Apple documents): the file name (including its `.zip` or `.dmg`
/// extension), the SHA-256 of the exact bytes that ride the upload, and
/// the optional webhook targets the service notifies when notarization
/// finishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotarySubmissionSpec {
    /// The name of the file that is submitted (the service echoes it in
    /// the status and log responses).
    pub submission_name: String,
    /// The SHA-256 of the software to notarize: exactly 64 hexadecimal
    /// digits, computed from the exact version that rides the upload.
    pub sha256: String,
    /// The optional webhook targets (the documented `notifications`
    /// array; each entry serializes as `{"target": …}`).
    pub notification_targets: Vec<String>,
}

/// A fully-built Notary API request: everything an HTTP edge needs to
/// open the socket, minus the socket. Byte-deterministic for a fixed
/// clock: the bearer token rides the fixed clock and the body key-sorts
/// through `serde_json`'s `BTreeMap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryRequest {
    /// The HTTP method.
    pub method: AscMethod,
    /// The versioned API path under [`NOTARY_API_ORIGIN`], e.g.
    /// `/v2/submissions`.
    pub path: String,
    /// The query pairs in build order (already percent-encoded; the
    /// documented v2 paths carry none).
    pub query: Vec<(String, String)>,
    /// The ES256 bearer token (the same ASC JWT machinery).
    pub bearer_jwt: String,
    /// The JSON body, when the method carries one.
    pub body: Option<String>,
}

impl NotaryRequest {
    /// The full request URL: the notary origin, the path and the encoded
    /// query (no trailing `?` when the query is empty).
    #[must_use]
    pub fn url(&self) -> String {
        if self.query.is_empty() {
            format!("{}{}", NOTARY_API_ORIGIN, self.path)
        } else {
            let pairs = self
                .query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            format!("{}{}?{}", NOTARY_API_ORIGIN, self.path, pairs)
        }
    }

    /// The request headers in build order: the bearer authorization, the
    /// JSON content type when a body rides, and the JSON accept.
    #[must_use]
    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let mut headers = vec![("Authorization", format!("Bearer {}", self.bearer_jwt))];
        if self.body.is_some() {
            headers.push(("Content-Type", JSON_CONTENT_TYPE.to_owned()));
        }
        headers.push(("Accept", JSON_CONTENT_TYPE.to_owned()));
        headers
    }

    /// The one-line summary the dry-run previews and logs carry:
    /// `METHOD path` (never the bearer token).
    #[must_use]
    pub fn summary(&self) -> String {
        if self.query.is_empty() {
            format!("{} {}", self.method.as_str(), self.path)
        } else {
            let pairs = self
                .query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            format!("{} {}?{}", self.method.as_str(), self.path, pairs)
        }
    }
}

/// The temporary S3 upload credentials the service mints with a
/// submission (the documented `NewSubmissionResponse.Data.Attributes`).
/// They are credentials: they ride the HM-79 [`Secret`] wrapper
/// (zeroize on drop, no `Debug`, no serialization) and expire 12 hours
/// after minting (Apple's guide).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct NotaryUploadCredentials {
    /// The S3 access key id (`awsAccessKeyId`).
    pub aws_access_key_id: String,
    /// The S3 secret access key (`awsSecretAccessKey`).
    pub aws_secret_access_key: String,
    /// The S3 session token (`awsSessionToken`).
    pub aws_session_token: String,
    /// The S3 bucket the software uploads into (`bucket`).
    pub bucket: String,
    /// The object key that identifies the upload within the bucket
    /// (`object`).
    pub object: String,
}

impl std::fmt::Debug for NotaryUploadCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The HM-79 contract: a credential never debug-prints. The
        // fields stay hidden even when the struct is formatted
        // directly (outside the `Secret` wrapper).
        f.debug_struct("NotaryUploadCredentials")
            .finish_non_exhaustive()
    }
}

/// A parsed submission response: the submission identifier (the status
/// and log paths take it) plus the upload credentials.
pub struct NotarySubmission {
    /// The submission id (`data.id`).
    pub id: String,
    /// The temporary S3 upload credentials, sealed as a [`Secret`].
    pub upload: Secret<NotaryUploadCredentials>,
}

impl std::fmt::Debug for NotarySubmission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotarySubmission")
            .field("id", &self.id)
            .field("upload", &"<sealed>")
            .finish()
    }
}

/// The typed outcome of a submission status (the documented `status`
/// strings of `SubmissionResponse.Data.Attributes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotarySubmissionStatus {
    /// `In Progress`: the notary service is still processing.
    InProgress,
    /// `Accepted`: the software passed notarization.
    Accepted,
    /// `Rejected`: the notary service found issues (fetch the log).
    Rejected,
    /// `Invalid`: the submission failed processing (fetch the log).
    Invalid,
}

impl NotarySubmissionStatus {
    /// The wire text of the status (the documented string values).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "In Progress",
            Self::Accepted => "Accepted",
            Self::Rejected => "Rejected",
            Self::Invalid => "Invalid",
        }
    }

    /// Maps a documented wire status to its typed outcome; `None` for
    /// undocumented strings (the parse layer refuses them with the
    /// typed diagnostic).
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "In Progress" => Some(Self::InProgress),
            "Accepted" => Some(Self::Accepted),
            "Rejected" => Some(Self::Rejected),
            "Invalid" => Some(Self::Invalid),
            _ => None,
        }
    }
}

/// A parsed status response (the `SubmissionResponse.Data` shape): the
/// submission id, the status outcome and the echo of the submission
/// spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryStatusReport {
    /// The submission id (`data.id`).
    pub id: String,
    /// The start date the service echoes (`attributes.createdDate`,
    /// ISO 8601), when present.
    pub created_date: Option<String>,
    /// The submitted file name the service echoes (`attributes.name`),
    /// when present.
    pub name: Option<String>,
    /// The typed status outcome.
    pub status: NotarySubmissionStatus,
}

/// A parsed notary service error (the documented `ErrorResponse`):
/// `name`, `description` and the label list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryServiceError {
    /// The error's machine name (`name`).
    pub name: String,
    /// The human description (`description`).
    pub description: String,
    /// The label list (`labels`), empty when the service omits it.
    pub labels: Vec<String>,
}

/// The seam a real HTTP edge implements for the notary service. The
/// client never opens a socket; the recorded-fixture mock server
/// implements this trait at the T2 lane, the real HTTPS edge at the
/// T3/T4 lane.
pub trait NotaryTransport {
    /// Sends a built request and returns the response.
    ///
    /// # Errors
    ///
    /// A transport-level failure, typed as the implementor chooses
    /// within [`DistError`].
    fn send(&self, request: &NotaryRequest) -> DistResult<AscResponse>;
}

/// The Notary API client: the same ASC auth plus the write posture.
/// Reads always build; the submission refuses in the default dry-run
/// mode (A3).
pub struct NotaryClient {
    auth: AscAuth,
    write_mode: WriteMode,
}

impl NotaryClient {
    /// Builds a client in the default dry-run posture (A3: uploads and
    /// other write operations are dry-run by default).
    #[must_use]
    pub fn new(auth: AscAuth) -> Self {
        Self {
            auth,
            write_mode: WriteMode::default(),
        }
    }

    /// Builds a client with an explicit write posture
    /// ([`WriteMode::AllowWrites`] is what the `--allow-writes` flag
    /// maps to).
    #[must_use]
    pub fn with_write_mode(auth: AscAuth, write_mode: WriteMode) -> Self {
        Self { auth, write_mode }
    }

    /// The client's write posture.
    #[must_use]
    pub fn write_mode(&self) -> WriteMode {
        self.write_mode
    }

    /// Builds a status read (`GET /v2/submissions/{id}`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn status(&self, now_unix: u64, submission_id: &str) -> DistResult<NotaryRequest> {
        self.read_request(now_unix, &format!("/v2/submissions/{submission_id}"))
    }

    /// Builds a log-URL read (`GET /v2/submissions/{id}/logs`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn log_url(&self, now_unix: u64, submission_id: &str) -> DistResult<NotaryRequest> {
        self.read_request(now_unix, &format!("/v2/submissions/{submission_id}/logs"))
    }

    /// The dry-run preview of a submission (A3): builds the exact
    /// request the write would send, without requiring
    /// `--allow-writes`. Byte-identical to what [`NotaryClient::submit`]
    /// emits once writes are allowed.
    ///
    /// # Errors
    ///
    /// [`DistError::RequestInvalid`] when the spec violates the
    /// documented shapes (a non-hex or non-64-digit SHA-256, an empty
    /// submission name, an empty target);
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn plan_submit(
        &self,
        now_unix: u64,
        spec: &NotarySubmissionSpec,
    ) -> DistResult<NotaryRequest> {
        validate_spec(spec)?;
        let bearer_jwt = self.auth.bearer_token(now_unix)?;
        let mut notifications = Vec::new();
        for target in &spec.notification_targets {
            notifications.push(serde_json::json!({ "target": target }));
        }
        let mut body = serde_json::Map::new();
        body.insert(
            "submissionName".to_owned(),
            Value::String(spec.submission_name.clone()),
        );
        body.insert("sha256".to_owned(), Value::String(spec.sha256.clone()));
        if !notifications.is_empty() {
            body.insert("notifications".to_owned(), Value::Array(notifications));
        }
        Ok(NotaryRequest {
            method: AscMethod::Post,
            path: "/v2/submissions".to_owned(),
            query: Vec::new(),
            bearer_jwt,
            body: Some(Value::Object(body).to_string()),
        })
    }

    /// Emits the request a submission sends (A3: "Uploads and other
    /// write operations are dry-run by default and require
    /// --allow-writes"). In the default [`WriteMode::DryRun`] posture
    /// the submission refuses with `HBR-1503` and the caller previews
    /// via [`NotaryClient::plan_submit`]; in
    /// [`WriteMode::AllowWrites`] the built request is byte-identical to
    /// the preview.
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the client runs dry-run;
    /// [`DistError::RequestInvalid`] / [`DistError::JwtSignFailed`] as
    /// for the preview.
    pub fn submit(&self, now_unix: u64, spec: &NotarySubmissionSpec) -> DistResult<NotaryRequest> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!("POST /v2/submissions (notarize {:?})", spec.submission_name),
            });
        }
        self.plan_submit(now_unix, spec)
    }

    /// The shared read build: method, path and the signed bearer token
    /// (no body).
    fn read_request(&self, now_unix: u64, path: &str) -> DistResult<NotaryRequest> {
        let bearer_jwt = self.auth.bearer_token(now_unix)?;
        Ok(NotaryRequest {
            method: AscMethod::Get,
            path: path.to_owned(),
            query: Vec::new(),
            bearer_jwt,
            body: None,
        })
    }
}

/// Validates a submission spec against the documented shapes: the name
/// is non-empty, the SHA-256 is exactly 64 hexadecimal digits, every
/// notification target is non-empty.
fn validate_spec(spec: &NotarySubmissionSpec) -> DistResult<()> {
    if spec.submission_name.is_empty() {
        return Err(DistError::RequestInvalid {
            detail: "the submissionName must be the archive's file name (with its .zip or \
                     .dmg extension)"
                .to_owned(),
        });
    }
    if spec.sha256.len() != 64 || spec.sha256.bytes().any(|b| !b.is_ascii_hexdigit()) {
        return Err(DistError::RequestInvalid {
            detail: "the sha256 must be a string of 64 hexadecimal digits computed from \
                     the exact version that rides the upload"
                .to_owned(),
        });
    }
    if spec.notification_targets.iter().any(String::is_empty) {
        return Err(DistError::RequestInvalid {
            detail: "every notifications[].target must be a non-empty URL the notary \
                     service calls when notarization finishes"
                .to_owned(),
        });
    }
    Ok(())
}

/// Parses the submission response (the `NewSubmissionResponse` shape)
/// into the typed submission: the id plus the upload credentials sealed
/// as a [`Secret`].
///
/// # Errors
///
/// [`DistError::NotaryResponseInvalid`] when the body is not the
/// documented envelope (unparseable JSON, no `data` object, or the
/// missing credential fields).
pub fn parse_submission_response(body: &str) -> DistResult<NotarySubmission> {
    let envelope = parse_envelope(body)?;
    let data = envelope_data(&envelope)?;
    let id = string_member(data, "id")?;
    let attributes = data
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| missing("data.attributes"))?;
    let field = |key: &str| -> DistResult<String> {
        attributes
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| missing(&format!("data.attributes.{key}")))
    };
    Ok(NotarySubmission {
        id,
        upload: Secret::new(NotaryUploadCredentials {
            aws_access_key_id: field("awsAccessKeyId")?,
            aws_secret_access_key: field("awsSecretAccessKey")?,
            aws_session_token: field("awsSessionToken")?,
            bucket: field("bucket")?,
            object: field("object")?,
        }),
    })
}

/// Parses the status response (the `SubmissionResponse` shape) into the
/// typed status report: every documented status maps to its typed
/// outcome.
///
/// # Errors
///
/// [`DistError::NotaryResponseInvalid`] when the body is not the
/// documented envelope or the status string is undocumented (the detail
/// names the value).
pub fn parse_status_response(body: &str) -> DistResult<NotaryStatusReport> {
    let envelope = parse_envelope(body)?;
    let data = envelope_data(&envelope)?;
    let attributes = data
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| missing("data.attributes"))?;
    let status_wire = attributes
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("data.attributes.status"))?;
    let status = NotarySubmissionStatus::from_wire(status_wire).ok_or_else(|| {
        DistError::NotaryResponseInvalid {
            detail: format!(
                "the submission status {status_wire:?} is not a documented Notary API \
                 status (In Progress, Accepted, Rejected, Invalid)"
            ),
        }
    })?;
    Ok(NotaryStatusReport {
        id: string_member(data, "id")?,
        created_date: string_opt(attributes, "createdDate"),
        name: string_opt(attributes, "name"),
        status,
    })
}

/// Parses the log-URL response (the `SubmissionLogURLResponse` shape)
/// into the temporary developer log URL. The URL is valid for only a
/// few hours (Apple's guide): fetch the log immediately.
///
/// # Errors
///
/// [`DistError::NotaryResponseInvalid`] when the body is not the
/// documented envelope.
pub fn parse_log_url_response(body: &str) -> DistResult<String> {
    let envelope = parse_envelope(body)?;
    let data = envelope_data(&envelope)?;
    data.get("attributes")
        .and_then(|attributes| attributes.get("developerLogUrl"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| missing("data.attributes.developerLogUrl"))
}

/// Parses a notary service error body (the `ErrorResponse` shape) into
/// the typed error.
///
/// # Errors
///
/// [`DistError::NotaryResponseInvalid`] when the body carries no
/// `name`/`description` strings.
pub fn parse_error_response(body: &str) -> DistResult<NotaryServiceError> {
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DistError::NotaryResponseInvalid {
            detail: detail.to_string(),
        })?;
    let fields = envelope
        .as_object()
        .ok_or_else(|| missing("the {name, description} error object"))?;
    Ok(NotaryServiceError {
        name: string_member(fields, "name")?,
        description: string_member(fields, "description")?,
        labels: fields
            .get("labels")
            .and_then(Value::as_array)
            .map(|labels| {
                labels
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The shared envelope parse: the body is a JSON object (the
/// `{data, meta}` shape the documented responses carry).
fn parse_envelope(body: &str) -> DistResult<Value> {
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DistError::NotaryResponseInvalid {
            detail: detail.to_string(),
        })?;
    if !envelope.is_object() {
        return Err(missing("the {data, meta} envelope object"));
    }
    Ok(envelope)
}

/// The shared `data` extraction: a JSON object member.
fn envelope_data(envelope: &Value) -> DistResult<&serde_json::Map<String, Value>> {
    envelope
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| missing("data"))
}

/// Reads a required string member.
fn string_member(object: &serde_json::Map<String, Value>, key: &str) -> DistResult<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| missing(key))
}

/// Reads an optional string member (`None` when absent or not a
/// string).
fn string_opt(object: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// The shared refusal detail for a missing member.
fn missing(member: &str) -> DistError {
    DistError::NotaryResponseInvalid {
        detail: format!("the response carries no {member} member"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NOTARY_API_ORIGIN, NotaryRequest, NotarySubmission, NotarySubmissionSpec,
        NotarySubmissionStatus, NotaryUploadCredentials, parse_submission_response, validate_spec,
    };
    use crate::client::AscMethod;
    use crate::error::DistError;
    use hbr_model::Secret;

    #[test]
    fn the_notary_origin_is_the_documented_host() {
        assert_eq!(
            NOTARY_API_ORIGIN,
            "https://appstoreconnect.apple.com/notary"
        );
    }

    #[test]
    fn the_status_wire_round_trips_the_documented_strings() {
        for wire in ["In Progress", "Accepted", "Rejected", "Invalid"] {
            let status = NotarySubmissionStatus::from_wire(wire).expect("documented");
            assert_eq!(status.as_str(), wire);
        }
        assert_eq!(NotarySubmissionStatus::from_wire("Queued"), None);
    }

    #[test]
    fn the_request_url_and_summary_ride_the_notary_origin() {
        let request = NotaryRequest {
            method: AscMethod::Get,
            path: "/v2/submissions/SUB-1".to_owned(),
            query: Vec::new(),
            bearer_jwt: "token".to_owned(),
            body: None,
        };
        assert_eq!(
            request.url(),
            "https://appstoreconnect.apple.com/notary/v2/submissions/SUB-1"
        );
        assert_eq!(request.summary(), "GET /v2/submissions/SUB-1");
        assert_eq!(request.headers().len(), 2);
    }

    #[test]
    fn the_credentials_zeroize_and_the_debug_shape_hides_them() {
        // `Secret` deliberately carries no `Debug` (HM-79 A5: no Debug
        // that reveals a value); the sealed shapes the crate controls —
        // the bare credential struct's manual `Debug` and the
        // submission's — never carry the field values either.
        let credentials = NotaryUploadCredentials {
            aws_access_key_id: "AKIA-TEST".to_owned(),
            aws_secret_access_key: "SECRET-TEST".to_owned(),
            aws_session_token: "TOKEN-TEST".to_owned(),
            bucket: "bucket".to_owned(),
            object: "object".to_owned(),
        };
        let rendered = format!("{credentials:?}");
        assert!(!rendered.contains("AKIA-TEST"));
        assert!(!rendered.contains("SECRET-TEST"));
        let submission = NotarySubmission {
            id: "SUB-1".to_owned(),
            upload: Secret::new(credentials),
        };
        let rendered = format!("{submission:?}");
        assert!(!rendered.contains("SECRET-TEST"));
        drop(submission); // the zeroize-on-drop contract runs here
    }

    #[test]
    fn the_spec_validation_refuses_the_documented_violations() {
        let spec = NotarySubmissionSpec {
            submission_name: String::new(),
            sha256: "3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59729b".to_owned(),
            notification_targets: Vec::new(),
        };
        assert!(matches!(
            validate_spec(&spec),
            Err(DistError::RequestInvalid { .. })
        ));
        let spec = NotarySubmissionSpec {
            submission_name: "App.zip".to_owned(),
            sha256: "abc".to_owned(),
            notification_targets: Vec::new(),
        };
        assert!(matches!(
            validate_spec(&spec),
            Err(DistError::RequestInvalid { .. })
        ));
        let spec = NotarySubmissionSpec {
            submission_name: "App.zip".to_owned(),
            sha256: "3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59729b".to_owned(),
            notification_targets: vec![String::new()],
        };
        assert!(matches!(
            validate_spec(&spec),
            Err(DistError::RequestInvalid { .. })
        ));
    }

    #[test]
    fn malformed_submissions_refuse_with_the_notary_diagnostic() {
        for body in [
            "not json",
            "{}",
            r#"{"data": 3}"#,
            r#"{"data": {"id": "X", "attributes": {"awsAccessKeyId": "a"}}}"#,
        ] {
            match parse_submission_response(body) {
                Err(DistError::NotaryResponseInvalid { .. }) => {}
                other => panic!("a malformed body refuses typed, got {other:?}"),
            }
        }
    }
}
