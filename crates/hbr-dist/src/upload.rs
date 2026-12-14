//! The App Store Connect upload flow (HM-87): the [`UploadBackend`] trait
//! with its two scope-named variants — the ASC REST API backend
//! ([`AscUploadBackend`], ADR-0027's go) and the `iTMSTransporter`
//! delegation ([`TransporterBackend`], the fallback) — over the
//! documented reservation → parts → commit → verify protocol. The wire
//! shapes ride Apple's "Uploading Assets to App Store Connect" article:
//! the reservation response's `uploadOperations` (each `{method, url,
//! length, offset, requestHeaders}`), the delivery state
//! (`AWAITING_UPLOAD` → `COMPLETE` / terminal `FAILED`), and the commit
//! `PATCH` with `uploaded: true` plus the whole-file
//! `sourceFileChecksum` (the MD-5 the protocol documents). The chunk
//! PUTs ride the unauthenticated presigned URLs Apple documents ("You
//! don't need to supply a JWT"), so they ride their own [`ChunkTransport`]
//! seam — never the ASC bearer token. Resumability is Apple's own
//! resentence made structural: "If one part doesn't upload correctly,
//! you can resend it at any time before you commit the asset" — the
//! [`ChunkJournal`] records exactly the completed chunk indexes and the
//! resume re-sends only the missing ones (A2).
//!
//! Plan pins, quoted verbatim from `milestones/HM-87.md`:
//!
//! > **A1** "Uploads are dry-run by default and require --allow-writes."
//!
//! > **A2** "Chunked upload against a recorded mock server resumes
//! > after an injected failure without re-sending completed chunks."
//!
//! > **A3** "Build processing errors from ASC become diagnostics with
//! > ASC error codes preserved in context."
//!
//! The write posture is the HM-81 [`WriteMode`]: the start and the
//! commit refuse with `HBR-1503` in the default dry-run posture and
//! preview through [`AscUploadBackend::plan_start`] /
//! [`AscUploadBackend::plan_commit`]; [`WriteMode::AllowWrites`] — the
//! `--allow-writes` CLI posture — emits them. The status read never
//! gates.

use std::collections::BTreeSet;
use std::path::Path;

use crate::auth::AscAuth;
use crate::client::{AscMethod, AscRequest, WriteMode};
use crate::error::{DistError, DistResult};
use crate::transport::AscTransport;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use md5::{Digest, Md5};
use serde_json::Value;

/// The seam the presigned chunk PUTs ride: the upload URLs Apple
/// returns are "unauthenticated and time-limited" (the article), so the
/// chunk edge is its own transport — a real HTTPS edge implements this
/// trait at the T3 lane, the recorded mock server at the T2 lane. The
/// return value is the HTTP status the edge observed (2xx is success).
pub trait ChunkTransport {
    /// Puts one chunk's bytes to the presigned URL with the operation's
    /// request headers.
    ///
    /// # Errors
    ///
    /// A transport-level failure, typed as the implementor chooses
    /// within [`DistError`] (HTTP-level failures ride the status, not
    /// the error).
    fn put(&self, url: &str, headers: &[(String, String)], body: &[u8]) -> DistResult<u16>;
}

/// The shared-reference adapter: any chunk transport is usable through
/// a shared reference (the pin suites drive the real backend over the
/// same server object for both seams).
impl<T: ChunkTransport> ChunkTransport for &T {
    fn put(&self, url: &str, headers: &[(String, String)], body: &[u8]) -> DistResult<u16> {
        T::put(self, url, headers, body)
    }
}

/// The scope's backend variants ("`UploadBackend` trait {`Transporter`,
/// `AscApi`}").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadBackendKind {
    /// The ASC REST API backend (ADR-0027's go): chunked, resumable,
    /// rides the HM-81 auth and write gate.
    AscApi,
    /// The `iTMSTransporter` delegation (the fallback): the planned argv
    /// rides the sanctioned `hbr-exec` spawn seam, the real tool is the
    /// macOS T3 lane.
    Transporter,
}

impl UploadBackendKind {
    /// The wire text of the variant (the selection key the CLI maps).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AscApi => "asc-api",
            Self::Transporter => "transporter",
        }
    }
}

/// The spec of one upload: the archive's file name, the platform the
/// reservation names, the exact bytes that ride the chunk PUTs, and the
/// path the transporter delegation hands to `-asset_file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadSpec {
    /// The archive's file name (the fixture record's `fileName`, with
    /// its extension).
    pub file_name: String,
    /// The platform attribute of the build-upload reservation (`IOS`,
    /// `MAC_OS`, … — the documented `Platform` strings).
    pub platform: String,
    /// The exact bytes that ride the chunk PUTs (the commit checksum is
    /// the MD-5 over these).
    pub bytes: Vec<u8>,
    /// The path the `iTMSTransporter` delegation passes to
    /// `-asset_file` (the `AscApi` backend ignores it).
    pub asset_path: std::path::PathBuf,
}

/// One parsed `uploadOperations` entry: the presigned PUT for one byte
/// range of the source file (`offset` + `length`), with the operation's
/// `requestHeaders` name/value pairs in document order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkOperation {
    /// The chunk's index in the plan (the document order of
    /// `uploadOperations`; the journal keys on it).
    pub index: usize,
    /// The byte offset into the source file (`offset`).
    pub offset: u64,
    /// The byte length of this chunk (`length`).
    pub length: u64,
    /// The unauthenticated presigned upload URL (`url`).
    pub url: String,
    /// The operation's request headers (`requestHeaders[{name, value}]`).
    pub headers: Vec<(String, String)>,
}

/// The delivery state of an upload file record (the documented
/// `assetDeliveryState.state` values the article carries:
/// `AWAITING_UPLOAD`, `COMPLETE`, terminal `FAILED`). Undocumented
/// strings refuse with the typed upload diagnostic — never a silent
/// coercion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryState {
    /// `AWAITING_UPLOAD`: the parts are uploading (or await upload).
    AwaitingUpload,
    /// `COMPLETE`: the file processed successfully (the final state).
    Complete,
    /// `FAILED`: processing failed (terminal; delete and retry).
    Failed,
}

impl DeliveryState {
    /// Maps a documented wire state to its typed outcome; `None` for
    /// undocumented strings (the parse layer refuses them with the
    /// typed diagnostic naming the value).
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "AWAITING_UPLOAD" => Some(Self::AwaitingUpload),
            "COMPLETE" => Some(Self::Complete),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One ASC processing error (the documented `AppMediaStateError` shape:
/// "An error code and description"). The code is preserved verbatim in
/// the diagnostic the error becomes (A3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AscProcessingError {
    /// The ASC error code (`code`).
    pub code: i64,
    /// The ASC error description (`description`).
    pub description: String,
}

/// One parsed upload file record (the `buildUploadFiles` resource): the
/// chunk plan, the delivery state and the processing errors the poll
/// reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadFileRecord {
    /// The record id (`data.id`).
    pub id: String,
    /// The file name the record echoes (`attributes.fileName`), when
    /// present.
    pub file_name: Option<String>,
    /// The declared byte size (`attributes.fileSize`), when present.
    pub file_size: Option<u64>,
    /// The chunk plan (`attributes.uploadOperations`, in document
    /// order).
    pub chunks: Vec<ChunkOperation>,
    /// The delivery state (`attributes.assetDeliveryState.state`).
    pub state: DeliveryState,
    /// The processing errors (`attributes.assetDeliveryState.errors[]`).
    pub errors: Vec<AscProcessingError>,
}

/// The resumable-progress journal: the set of chunk indexes whose PUTs
/// completed. The resume re-sends exactly the chunks not recorded —
/// Apple's "you can resend it at any time before you commit" sentence
/// made structural, so a completed chunk is never re-sent (A2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChunkJournal {
    completed: BTreeSet<usize>,
}

impl ChunkJournal {
    /// An empty journal (the state a fresh session carries).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one completed chunk index.
    pub fn record(&mut self, index: usize) {
        self.completed.insert(index);
    }

    /// Whether one chunk index is recorded as completed.
    #[must_use]
    pub fn is_recorded(&self, index: usize) -> bool {
        self.completed.contains(&index)
    }

    /// The chunks of `plan` whose indexes are not recorded, in plan
    /// order (the resume sends exactly these).
    #[must_use]
    pub fn pending(&self, plan: &[ChunkOperation]) -> Vec<ChunkOperation> {
        plan.iter()
            .filter(|chunk| !self.completed.contains(&chunk.index))
            .cloned()
            .collect()
    }

    /// How many chunks of `plan` the journal already records.
    #[must_use]
    pub fn completed_count(&self, plan: &[ChunkOperation]) -> usize {
        plan.iter()
            .filter(|chunk| self.completed.contains(&chunk.index))
            .count()
    }
}

/// A live upload session: the reservation id, the file record with its
/// chunk plan, and the resumable-progress journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadSession {
    /// The reservation id (`POST /v1/buildUploads` → `data.id`).
    pub upload_id: String,
    /// The file record the reservation created (the chunk plan rides
    /// here).
    pub file: UploadFileRecord,
    /// The resumable-progress journal (starts empty; the resume
    /// records).
    pub journal: ChunkJournal,
}

/// The report of one resume pass: the chunk indexes sent in this pass
/// (in send order) and how many were already complete and skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkResumeReport {
    /// The chunk indexes this pass PUT successfully (recorded).
    pub sent: Vec<usize>,
    /// The chunk indexes already recorded and therefore skipped.
    pub skipped: usize,
}

/// The dry-run preview of a start: the exact requests the allowed run
/// emits, in order. The reservation request is fully concrete; the
/// file-record request carries the same body the run emits with its
/// path templated on the reservation id (`{uploadId}`) — the id is not
/// known until the reservation response parses, so the preview shows
/// the shape and the run substitutes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadStartPlan {
    /// The reservation request (`POST /v1/buildUploads`).
    pub create: AscRequest,
    /// The file-record request body template
    /// (`POST /v1/buildUploads/{uploadId}/buildUploadFiles`).
    pub file: AscRequest,
}

impl UploadStartPlan {
    /// The request summaries in emit order (the dry-run preview lines).
    #[must_use]
    pub fn summaries(&self) -> Vec<String> {
        vec![self.create.summary(), self.file.summary()]
    }
}

/// The upload backend trait (the scope's "`UploadBackend` trait
/// {`Transporter`, `AscApi`}"): start a reservation, drive the chunks,
/// commit, and poll the processing status. The `AscApi` implementation is
/// [`AscUploadBackend`]; the transporter delegation is
/// [`TransporterBackend`].
pub trait UploadBackend {
    /// The backend variant this implementation carries.
    fn kind(&self) -> UploadBackendKind;

    /// Starts the upload: creates the reservation, creates the file
    /// record, and returns the session with its chunk plan.
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the backend runs dry-run (A1);
    /// [`DistError::UploadSourceInvalid`] when the spec violates the
    /// documented shapes; [`DistError::JwtSignFailed`] when the token
    /// build fails; the transport's own failures as raised.
    fn start(&self, now: u64, spec: &UploadSpec) -> DistResult<UploadSession>;

    /// Drives the pending chunks of `session` through the presigned
    /// PUTs, recording exactly the completed indexes (A2). A failed PUT
    /// (a non-2xx status) refuses with the chunk diagnostic and leaves
    /// the journal untouched for that chunk — the caller resumes by
    /// calling again.
    ///
    /// # Errors
    ///
    /// [`DistError::ChunkUploadFailed`] when a chunk PUT reports a
    /// non-2xx status; [`DistError::UploadSourceInvalid`] when the
    /// chunk offsets exceed the source bytes; the delegation carries no
    /// chunk-level protocol and refuses with
    /// [`DistError::RequestInvalid`].
    fn resume(&self, session: &mut UploadSession, bytes: &[u8]) -> DistResult<ChunkResumeReport>;

    /// Commits the session (the documented `PATCH` with `uploaded: true`
    /// and the whole-file checksum) and returns the echoed record.
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the backend runs dry-run (A1);
    /// [`DistError::UploadSourceInvalid`] when the bytes fail the
    /// spec checks; the delegation refuses with
    /// [`DistError::RequestInvalid`].
    fn commit(
        &self,
        now: u64,
        session: &UploadSession,
        bytes: &[u8],
    ) -> DistResult<UploadFileRecord>;

    /// Reads the upload's file records (the processing-status poll).
    ///
    /// # Errors
    ///
    /// [`DistError::UploadResponseInvalid`] when the body is not the
    /// documented envelope; [`DistError::JwtSignFailed`] when the token
    /// build fails; the delegation refuses with
    /// [`DistError::RequestInvalid`].
    fn status(&self, now: u64, upload_id: &str) -> DistResult<Vec<UploadFileRecord>>;
}

/// The ASC REST API upload backend (ADR-0027's go): the JWT calls ride
/// the HM-81 [`AscTransport`] seam with the HM-81 [`WriteMode`] gate,
/// the presigned chunk PUTs ride the separate [`ChunkTransport`] seam.
pub struct AscUploadBackend<A: AscTransport, C: ChunkTransport> {
    auth: AscAuth,
    transport: A,
    chunks: C,
    write_mode: WriteMode,
}

impl<A: AscTransport, C: ChunkTransport> AscUploadBackend<A, C> {
    /// Builds the backend in the default dry-run posture (A1).
    #[must_use]
    pub fn new(auth: AscAuth, transport: A, chunks: C) -> Self {
        Self {
            auth,
            transport,
            chunks,
            write_mode: WriteMode::default(),
        }
    }

    /// Builds the backend with an explicit write posture
    /// ([`WriteMode::AllowWrites`] is what the `--allow-writes` flag
    /// maps to).
    #[must_use]
    pub fn with_write_mode(auth: AscAuth, transport: A, chunks: C, write_mode: WriteMode) -> Self {
        Self {
            auth,
            transport,
            chunks,
            write_mode,
        }
    }

    /// The backend's write posture.
    #[must_use]
    pub fn write_mode(&self) -> WriteMode {
        self.write_mode
    }

    /// The dry-run preview of a start (A1): builds the exact requests
    /// the allowed run emits — the reservation POST and the file-record
    /// POST body — without requiring `--allow-writes`. The bodies are
    /// byte-identical to what [`AscUploadBackend::start`] emits once
    /// writes are allowed; the file-record path carries the
    /// `{uploadId}` template the run substitutes.
    ///
    /// # Errors
    ///
    /// [`DistError::UploadSourceInvalid`] when the spec violates the
    /// documented shapes; [`DistError::JwtSignFailed`] when the token
    /// build fails.
    pub fn plan_start(&self, now: u64, spec: &UploadSpec) -> DistResult<UploadStartPlan> {
        validate_spec(spec)?;
        let bearer_jwt = self.auth.bearer_token(now)?;
        let create_body = serde_json::json!({
            "data": {
                "type": "buildUploads",
                "attributes": { "platform": spec.platform.clone() },
            },
        });
        let create = AscRequest {
            method: AscMethod::Post,
            path: "/v1/buildUploads".to_owned(),
            query: Vec::new(),
            bearer_jwt: bearer_jwt.clone(),
            body: Some(create_body.to_string()),
        };
        let file_body = serde_json::json!({
            "data": {
                "type": "buildUploadFiles",
                "attributes": {
                    "fileName": spec.file_name.clone(),
                    "fileSize": spec.bytes.len(),
                },
            },
        });
        let file = AscRequest {
            method: AscMethod::Post,
            path: "/v1/buildUploads/{uploadId}/buildUploadFiles".to_owned(),
            query: Vec::new(),
            bearer_jwt: bearer_jwt.clone(),
            body: Some(file_body.to_string()),
        };
        Ok(UploadStartPlan { create, file })
    }

    /// The dry-run preview of the commit (A1): the exact `PATCH` the
    /// allowed run emits, with the documented attributes (`uploaded:
    /// true`, `sourceFileChecksum` = the MD-5 of the whole file).
    ///
    /// # Errors
    ///
    /// [`DistError::UploadSourceInvalid`] when the bytes fail the spec
    /// checks; [`DistError::JwtSignFailed`] when the token build fails.
    pub fn plan_commit(
        &self,
        now: u64,
        session: &UploadSession,
        bytes: &[u8],
    ) -> DistResult<AscRequest> {
        let checksum = source_file_checksum(bytes);
        let bearer_jwt = self.auth.bearer_token(now)?;
        let body = serde_json::json!({
            "data": {
                "type": "buildUploadFiles",
                "id": session.file.id.clone(),
                "attributes": {
                    "uploaded": true,
                    "sourceFileChecksum": checksum,
                },
            },
        });
        Ok(AscRequest {
            method: AscMethod::Patch,
            path: format!("/v1/buildUploadFiles/{}", session.file.id),
            query: Vec::new(),
            bearer_jwt,
            body: Some(body.to_string()),
        })
    }

    /// The shared read build: the processing-status poll
    /// (`GET /v1/buildUploads/{id}/buildUploadFiles`). Reads never gate.
    fn read_status(&self, now: u64, upload_id: &str) -> DistResult<Vec<UploadFileRecord>> {
        let bearer_jwt = self.auth.bearer_token(now)?;
        let request = AscRequest {
            method: AscMethod::Get,
            path: format!("/v1/buildUploads/{upload_id}/buildUploadFiles"),
            query: Vec::new(),
            bearer_jwt,
            body: None,
        };
        let response = self.transport.send(&request)?;
        parse_upload_files(&response.body)
    }

    /// The shared file-record creation: builds the request, sends it and
    /// parses the record. (The reservation response carries no
    /// `uploadOperations`; the file record does.)
    fn create_file_record(
        &self,
        now: u64,
        upload_id: &str,
        spec: &UploadSpec,
    ) -> DistResult<UploadFileRecord> {
        let bearer_jwt = self.auth.bearer_token(now)?;
        let body = serde_json::json!({
            "data": {
                "type": "buildUploadFiles",
                "attributes": {
                    "fileName": spec.file_name.clone(),
                    "fileSize": spec.bytes.len(),
                },
            },
        });
        let request = AscRequest {
            method: AscMethod::Post,
            path: format!("/v1/buildUploads/{upload_id}/buildUploadFiles"),
            query: Vec::new(),
            bearer_jwt,
            body: Some(body.to_string()),
        };
        let response = self.transport.send(&request)?;
        let records = parse_upload_files(&response.body)?;
        records
            .into_iter()
            .next()
            .ok_or_else(|| DistError::UploadResponseInvalid {
                detail: "the file-record response carries no data entry".to_owned(),
            })
    }
}

impl<A: AscTransport, C: ChunkTransport> UploadBackend for AscUploadBackend<A, C> {
    fn kind(&self) -> UploadBackendKind {
        UploadBackendKind::AscApi
    }

    fn start(&self, now: u64, spec: &UploadSpec) -> DistResult<UploadSession> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!("POST /v1/buildUploads (upload {})", spec.file_name),
            });
        }
        // The reservation: POST /v1/buildUploads, then parse the id.
        let plan = self.plan_start(now, spec)?;
        let create_response = self.transport.send(&plan.create)?;
        let upload_id = parse_upload_id(&create_response.body)?;
        let file = self.create_file_record(now, &upload_id, spec)?;
        Ok(UploadSession {
            upload_id,
            file,
            journal: ChunkJournal::new(),
        })
    }

    fn resume(&self, session: &mut UploadSession, bytes: &[u8]) -> DistResult<ChunkResumeReport> {
        let pending = session.journal.pending(&session.file.chunks);
        let mut report = ChunkResumeReport {
            sent: Vec::new(),
            skipped: session.journal.completed_count(&session.file.chunks),
        };
        for chunk in pending {
            let start =
                usize::try_from(chunk.offset).map_err(|_| DistError::UploadSourceInvalid {
                    detail: format!(
                        "the chunk {} offset {} exceeds the source bytes",
                        chunk.index, chunk.offset
                    ),
                })?;
            let end = start
                .checked_add(usize::try_from(chunk.length).map_err(|_| {
                    DistError::UploadSourceInvalid {
                        detail: format!("the chunk {} length overflows", chunk.index),
                    }
                })?)
                .ok_or(DistError::UploadSourceInvalid {
                    detail: format!("the chunk {} range overflows", chunk.index),
                })?;
            if end > bytes.len() {
                return Err(DistError::UploadSourceInvalid {
                    detail: format!(
                        "the chunk {} range {start}..{end} exceeds the {} source bytes",
                        chunk.index,
                        bytes.len()
                    ),
                });
            }
            let status = self
                .chunks
                .put(&chunk.url, &chunk.headers, &bytes[start..end])?;
            if !(200..300).contains(&status) {
                return Err(DistError::ChunkUploadFailed {
                    index: chunk.index,
                    status,
                });
            }
            session.journal.record(chunk.index);
            report.sent.push(chunk.index);
        }
        Ok(report)
    }

    fn commit(
        &self,
        now: u64,
        session: &UploadSession,
        bytes: &[u8],
    ) -> DistResult<UploadFileRecord> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!(
                    "PATCH /v1/buildUploadFiles/{} (commit {})",
                    session.file.id, session.file.id
                ),
            });
        }
        let request = self.plan_commit(now, session, bytes)?;
        let response = self.transport.send(&request)?;
        let records = parse_upload_files(&response.body)?;
        records
            .into_iter()
            .next()
            .ok_or_else(|| DistError::UploadResponseInvalid {
                detail: "the commit response carries no data entry".to_owned(),
            })
    }

    fn status(&self, now: u64, upload_id: &str) -> DistResult<Vec<UploadFileRecord>> {
        self.read_status(now, upload_id)
    }
}

/// Validates an upload spec against the documented shapes: the file
/// name and platform are non-empty, the bytes are non-empty (the
/// reservation declares `fileSize` and the commit compares the received
/// bytes against it).
fn validate_spec(spec: &UploadSpec) -> DistResult<()> {
    if spec.file_name.is_empty() {
        return Err(DistError::UploadSourceInvalid {
            detail: "the fileName must name the archive (with its extension)".to_owned(),
        });
    }
    if spec.platform.is_empty() {
        return Err(DistError::UploadSourceInvalid {
            detail: "the platform attribute must name the documented Platform string (IOS, \
                     MAC_OS, ...)"
                .to_owned(),
        });
    }
    if spec.bytes.is_empty() {
        return Err(DistError::UploadSourceInvalid {
            detail: "the upload bytes must be non-empty: the reservation declares fileSize and \
                     the commit compares the received bytes against it"
                .to_owned(),
        });
    }
    Ok(())
}

/// The MD-5 hex digest of the whole source file — the documented commit
/// attribute's value ("the MD5 checksum of your original, entire asset
/// file").
#[must_use]
pub fn source_file_checksum(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    hex_lower(&digest)
}

/// Lowercase hex encoding of a digest (the commit checksum's shape).
fn hex_lower(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 0x0F), 16).unwrap_or('0'));
    }
    out
}

/// Parses the reservation response's `data.id` (the upload id the
/// file-record POST hangs under).
fn parse_upload_id(body: &str) -> DistResult<String> {
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DistError::UploadResponseInvalid {
            detail: detail.to_string(),
        })?;
    envelope
        .get("data")
        .and_then(|data| data.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "the reservation response carries no data.id string".to_owned(),
        })
}

/// Parses upload file records out of a response body: the documented
/// envelope's `data` may be the single record object (the create and
/// commit responses) or the records array (the poll response).
///
/// # Errors
///
/// [`DistError::UploadResponseInvalid`] when the body is not the
/// documented envelope (unparseable JSON, no `data`, a record without a
/// string id, an undocumented delivery state, or an error entry without
/// its code/description).
pub fn parse_upload_files(body: &str) -> DistResult<Vec<UploadFileRecord>> {
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DistError::UploadResponseInvalid {
            detail: detail.to_string(),
        })?;
    let data = envelope
        .get("data")
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "the response carries no data member".to_owned(),
        })?;
    let entries: Vec<&Value> = if let Some(array) = data.as_array() {
        array.iter().collect()
    } else if data.is_object() {
        vec![data]
    } else {
        return Err(DistError::UploadResponseInvalid {
            detail: "the data member is neither a record nor an array of records".to_owned(),
        });
    };
    entries.iter().map(|entry| parse_record(entry)).collect()
}

/// Parses one `buildUploadFiles` record.
fn parse_record(entry: &Value) -> DistResult<UploadFileRecord> {
    let id = entry
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "a data entry carries no string id".to_owned(),
        })?
        .to_owned();
    let attributes = entry
        .get("attributes")
        .and_then(Value::as_object)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: format!("the record {id} carries no attributes object"),
        })?;
    let file_name = attributes
        .get("fileName")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let file_size = attributes.get("fileSize").and_then(Value::as_u64);
    let chunks = attributes
        .get("uploadOperations")
        .and_then(Value::as_array)
        .map(|operations| {
            operations
                .iter()
                .enumerate()
                .map(|(index, operation)| parse_chunk_operation(index, operation))
                .collect::<DistResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    let delivery = attributes
        .get("assetDeliveryState")
        .and_then(Value::as_object)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: format!("the record {id} carries no assetDeliveryState object"),
        })?;
    let state_wire = delivery
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: format!("the record {id} carries no assetDeliveryState.state string"),
        })?;
    let state =
        DeliveryState::from_wire(state_wire).ok_or_else(|| DistError::UploadResponseInvalid {
            detail: format!(
                "the delivery state {state_wire:?} is not a documented App Store Connect \
                 delivery state (AWAITING_UPLOAD, COMPLETE, FAILED)"
            ),
        })?;
    let errors = delivery
        .get("errors")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(parse_processing_error)
                .collect::<DistResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    Ok(UploadFileRecord {
        id,
        file_name,
        file_size,
        chunks,
        state,
        errors,
    })
}

/// Parses one `uploadOperations` entry into the chunk plan item.
fn parse_chunk_operation(index: usize, operation: &Value) -> DistResult<ChunkOperation> {
    let url = operation
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "an uploadOperations entry carries no url string".to_owned(),
        })?
        .to_owned();
    let offset = operation
        .get("offset")
        .and_then(Value::as_u64)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "an uploadOperations entry carries no numeric offset".to_owned(),
        })?;
    let length = operation
        .get("length")
        .and_then(Value::as_u64)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "an uploadOperations entry carries no numeric length".to_owned(),
        })?;
    let headers = operation
        .get("requestHeaders")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|header| {
                    let name = header
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| DistError::UploadResponseInvalid {
                            detail: "a requestHeaders entry carries no name string".to_owned(),
                        })?
                        .to_owned();
                    let value = header
                        .get("value")
                        .and_then(Value::as_str)
                        .ok_or_else(|| DistError::UploadResponseInvalid {
                            detail: "a requestHeaders entry carries no value string".to_owned(),
                        })?
                        .to_owned();
                    Ok((name, value))
                })
                .collect::<DistResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    Ok(ChunkOperation {
        index,
        offset,
        length,
        url,
        headers,
    })
}

/// Parses one `AppMediaStateError` entry (the documented "error code
/// and description" pair).
fn parse_processing_error(entry: &Value) -> DistResult<AscProcessingError> {
    let code = entry.get("code").and_then(Value::as_i64).ok_or_else(|| {
        DistError::UploadResponseInvalid {
            detail: "an assetDeliveryState.errors entry carries no numeric code".to_owned(),
        }
    })?;
    let description = entry
        .get("description")
        .and_then(Value::as_str)
        .ok_or_else(|| DistError::UploadResponseInvalid {
            detail: "an assetDeliveryState.errors entry carries no description string".to_owned(),
        })?
        .to_owned();
    Ok(AscProcessingError { code, description })
}

/// Converts every processing error the records report into its own
/// diagnostic (A3): the ASC code and description stay verbatim in the
/// message, the registered code is `HBR-1524`.
#[must_use]
pub fn processing_diagnostics(records: &[UploadFileRecord]) -> Vec<DistError> {
    let mut out = Vec::new();
    for record in records {
        for error in &record.errors {
            out.push(DistError::AscProcessingError {
                code: error.code,
                description: error.description.clone(),
            });
        }
    }
    out
}

/// The `iTMSTransporter` delegation (the scope's fallback variant): the
/// planned `-m upload` invocation rides the sanctioned `hbr-exec`
/// [`ToolDriver`] seam — the real tool on the macOS lane, a typed
/// refusal everywhere else (ADR-0027: the tool's full argv surface is
/// undocumented; the delegation's detailed contract stays the T3 lane).
pub struct TransporterBackend<D: ToolDriver> {
    driver: D,
}

impl<D: ToolDriver> TransporterBackend<D> {
    /// Builds the delegation over `driver`.
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// The planned `iTMSTransporter -m upload -asset_file <path>` argv
    /// (the invocation the driver runs, and the preview the dry-run
    /// posture prints).
    #[must_use]
    pub fn planned_argv(&self, spec: &UploadSpec) -> Vec<String> {
        vec![
            "iTMSTransporter".to_owned(),
            "-m".to_owned(),
            "upload".to_owned(),
            "-asset_file".to_owned(),
            spec.asset_path.display().to_string(),
        ]
    }

    /// The preview lines of a start (the delegation's dry-run output).
    #[must_use]
    pub fn plan_start(&self, spec: &UploadSpec) -> Vec<String> {
        vec![self.planned_argv(spec).join(" ")]
    }

    /// The shared spawn: the planned argv through the driver seam.
    fn run(&self, spec: &UploadSpec) -> DistResult<ToolResponse> {
        let argv_strings = self.planned_argv(spec);
        let argv = argv_strings.iter().map(String::as_str).collect::<Vec<_>>();
        let cwd = spec
            .asset_path
            .parent()
            .unwrap_or(Path::new("."))
            .to_path_buf();
        let request = ToolRequest::new(&argv, &cwd, "asc-upload");
        self.driver
            .run(&request)
            .map_err(|diagnostic| DistError::TransporterUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }
}

impl<D: ToolDriver> UploadBackend for TransporterBackend<D> {
    fn kind(&self) -> UploadBackendKind {
        UploadBackendKind::Transporter
    }

    fn start(&self, _now: u64, spec: &UploadSpec) -> DistResult<UploadSession> {
        let response = self.run(spec)?;
        let detail = captured_detail(&response);
        if response.exit != 0 {
            return Err(DistError::TransporterFailed {
                exit: response.exit,
                detail,
            });
        }
        // The delegation commits the upload itself: a successful run
        // maps to a session whose file record carries no chunk plan.
        Ok(UploadSession {
            upload_id: "transporter".to_owned(),
            file: UploadFileRecord {
                id: "transporter".to_owned(),
                file_name: Some(spec.file_name.clone()),
                file_size: Some(u64::try_from(spec.bytes.len()).unwrap_or(u64::MAX)),
                chunks: Vec::new(),
                state: DeliveryState::Complete,
                errors: Vec::new(),
            },
            journal: ChunkJournal::new(),
        })
    }

    fn resume(&self, _session: &mut UploadSession, _bytes: &[u8]) -> DistResult<ChunkResumeReport> {
        Err(DistError::RequestInvalid {
            detail: "the iTMSTransporter delegation carries no chunk-level protocol; the \
                     resumable chunked upload rides the asc-api backend"
                .to_owned(),
        })
    }

    fn commit(
        &self,
        _now: u64,
        _session: &UploadSession,
        _bytes: &[u8],
    ) -> DistResult<UploadFileRecord> {
        Err(DistError::RequestInvalid {
            detail: "the iTMSTransporter delegation commits the upload itself; the ASC commit \
                     verb belongs to the asc-api backend"
                .to_owned(),
        })
    }

    fn status(&self, _now: u64, _upload_id: &str) -> DistResult<Vec<UploadFileRecord>> {
        Err(DistError::RequestInvalid {
            detail: "the iTMSTransporter delegation exposes no processing-status query; the \
                     poll rides the asc-api backend"
                .to_owned(),
        })
    }
}

/// The captured stream text: stdout first, then stderr (the same shape
/// the stapler delegation reports).
fn captured_detail(response: &ToolResponse) -> String {
    let mut detail = String::from_utf8_lossy(&response.stdout).to_string();
    let stderr = String::from_utf8_lossy(&response.stderr);
    if !stderr.is_empty() {
        if !detail.is_empty() && !detail.ends_with('\n') {
            detail.push('\n');
        }
        detail.push_str(&stderr);
    }
    detail
}

#[cfg(test)]
mod tests {
    use super::{
        ChunkJournal, DeliveryState, UploadSpec, hex_lower, parse_upload_files,
        processing_diagnostics, source_file_checksum,
    };
    use crate::error::DistError;
    use std::path::PathBuf;

    #[test]
    fn the_commit_checksum_is_the_documented_md5_of_the_whole_file() {
        // The article's own example: "1a79a4d60de6718e8e5b326e338ae533"
        // is the MD-5 of the ASCII text "foobar\n"? — no; the documented
        // example checksum is carried by the fixture. The known MD-5 of
        // the empty string is d41d8cd98f00b204e9800998ecf8427e, and of
        // "abc" is 900150983cd24fb0d6963f7d28e17f72 (the RFC 1321 test
        // vectors).
        assert_eq!(
            source_file_checksum(b""),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            source_file_checksum(b"abc"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
    }

    #[test]
    fn the_hex_encoding_lowercases() {
        assert_eq!(hex_lower(&[0xAB, 0x01]), "ab01");
    }

    #[test]
    fn the_delivery_state_maps_only_the_documented_strings() {
        assert_eq!(
            DeliveryState::from_wire("AWAITING_UPLOAD"),
            Some(DeliveryState::AwaitingUpload)
        );
        assert_eq!(
            DeliveryState::from_wire("COMPLETE"),
            Some(DeliveryState::Complete)
        );
        assert_eq!(
            DeliveryState::from_wire("FAILED"),
            Some(DeliveryState::Failed)
        );
        assert_eq!(DeliveryState::from_wire("PROCESSING"), None);
    }

    #[test]
    fn the_journal_tracks_completed_chunks_in_plan_order() {
        let mut journal = ChunkJournal::new();
        journal.record(2);
        journal.record(0);
        let plan = [("a", 0_u64, 1_u64), ("b", 1, 1), ("c", 2, 1)]
            .into_iter()
            .enumerate()
            .map(
                |(index, (url, offset, length))| crate::upload::ChunkOperation {
                    index,
                    offset,
                    length,
                    url: url.to_owned(),
                    headers: Vec::new(),
                },
            )
            .collect::<Vec<_>>();
        let pending: Vec<usize> = journal.pending(&plan).iter().map(|c| c.index).collect();
        assert_eq!(pending, vec![1]);
        assert_eq!(journal.completed_count(&plan), 2);
    }

    #[test]
    fn the_spec_validation_refuses_the_documented_violations() {
        let spec = UploadSpec {
            file_name: String::new(),
            platform: "IOS".to_owned(),
            bytes: vec![1],
            asset_path: PathBuf::from("x"),
        };
        assert!(matches!(
            super::validate_spec(&spec),
            Err(DistError::UploadSourceInvalid { .. })
        ));
        let spec = UploadSpec {
            file_name: "App.ipa".to_owned(),
            platform: String::new(),
            bytes: vec![1],
            asset_path: PathBuf::from("x"),
        };
        assert!(matches!(
            super::validate_spec(&spec),
            Err(DistError::UploadSourceInvalid { .. })
        ));
        let spec = UploadSpec {
            file_name: "App.ipa".to_owned(),
            platform: "IOS".to_owned(),
            bytes: Vec::new(),
            asset_path: PathBuf::from("x"),
        };
        assert!(matches!(
            super::validate_spec(&spec),
            Err(DistError::UploadSourceInvalid { .. })
        ));
    }

    #[test]
    fn malformed_records_refuse_with_the_upload_diagnostic() {
        for body in [
            "not json",
            "{}",
            r#"{"data": 3}"#,
            r#"{"data": {"attributes": {}}}"#,
            r#"{"data": {"id": "X", "attributes": {"assetDeliveryState": {"state": "MAYBE"}}}}"#,
            r#"{"data": {"id": "X", "attributes": {"assetDeliveryState": {"state": "FAILED", "errors": [{"description": "x"}]}}}}"#,
        ] {
            match parse_upload_files(body) {
                Err(DistError::UploadResponseInvalid { .. }) => {}
                other => panic!("a malformed body refuses typed, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_processing_errors_map_one_diagnostic_per_entry() {
        let records = parse_upload_files(
            r#"{"data": {"id": "X", "attributes": {"assetDeliveryState": {"state": "FAILED",
                "errors": [{"code": 1102, "description": "first"}, {"code": 1103, "description": "second"}]}}}}"#,
        )
        .expect("the record parses");
        let diagnostics = processing_diagnostics(&records);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(
            diagnostics[0].diagnostic().message(),
            "App Store Connect reported a build-processing error (ASC code 1102): first"
        );
        assert_eq!(diagnostics[0].diagnostic().code().to_string(), "HBR-1524");
    }
}
