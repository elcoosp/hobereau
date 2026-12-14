//! The recorded-fixture mock server (HM-87 A2): a scripted pair of
//! transport implementations — the [`AscTransport`] half replays the
//! recorded ASC fixtures in script order and journals every request
//! summary and body it saw; the [`ChunkTransport`] half serves the
//! presigned PUTs (2xx, unless a failure was injected for a chunk
//! index, in which case the first PUT of that chunk reports 500 and the
//! retry succeeds). The pin suites drive the real
//! [`AscUploadBackend`](crate::upload::`AscUploadBackend`) through both
//! seams — the backend exercises the same seams the real HTTPS edges
//! implement, and the assertions on the journals live in the tests, not
//! here.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use crate::client::AscRequest;
use crate::error::{DistError, DistResult};
use crate::transport::{AscResponse, AscTransport};
use crate::upload::ChunkTransport;

/// The recorded-fixture mock server: each scripted entry is the
/// `(HTTP status, body)` pair the ASC transport responds with, in the
/// recorded order; the chunk transport serves every presigned PUT with
/// `200` unless a failure was injected for that chunk index (the first
/// PUT fails, the retry succeeds).
pub struct AscUploadReplayServer {
    script: RefCell<VecDeque<(u16, String)>>,
    journal: RefCell<Vec<String>>,
    bodies: RefCell<Vec<String>>,
    failed_chunks: RefCell<BTreeMap<usize, bool>>,
    chunk_journal: RefCell<Vec<String>>,
}

impl AscUploadReplayServer {
    /// Builds the mock server from the recorded script.
    #[must_use]
    pub fn new(script: Vec<(u16, String)>) -> Self {
        Self {
            script: RefCell::new(script.into()),
            journal: RefCell::new(Vec::new()),
            bodies: RefCell::new(Vec::new()),
            failed_chunks: RefCell::new(BTreeMap::new()),
            chunk_journal: RefCell::new(Vec::new()),
        }
    }

    /// Injects one failure into the chunk transport: the first PUT of
    /// the chunk `index` reports `500`, its retry succeeds (the A2
    /// injected failure).
    pub fn fail_chunk_once(&self, index: usize) {
        self.failed_chunks.borrow_mut().insert(index, true);
    }

    /// The request summaries the ASC transport saw, in order (never
    /// carrying the bearer token — the summaries are the client's own).
    #[must_use]
    pub fn summaries(&self) -> Vec<String> {
        self.journal.borrow().clone()
    }

    /// The write-request summaries (`POST`/`PATCH`/`DELETE`) the ASC
    /// transport saw, in order — the idempotency assertions count
    /// these.
    #[must_use]
    pub fn write_summaries(&self) -> Vec<String> {
        self.journal
            .borrow()
            .iter()
            .filter(|summary| {
                summary.starts_with("POST ")
                    || summary.starts_with("PATCH ")
                    || summary.starts_with("DELETE ")
            })
            .cloned()
            .collect()
    }

    /// The request bodies the ASC transport saw, in order (the
    /// byte-identity assertions compare these against the previews).
    #[must_use]
    pub fn request_bodies(&self) -> Vec<String> {
        self.bodies.borrow().clone()
    }

    /// The presigned PUT URLs the chunk transport saw, in order (the
    /// resumability assertions count the `partNumber` occurrences).
    #[must_use]
    pub fn chunk_statuses(&self) -> Vec<String> {
        self.chunk_journal.borrow().clone()
    }
}

impl AscTransport for AscUploadReplayServer {
    fn send(&self, request: &AscRequest) -> DistResult<AscResponse> {
        self.journal.borrow_mut().push(request.summary());
        if let Some(body) = &request.body {
            self.bodies.borrow_mut().push(body.clone());
        }
        let (status, body) =
            self.script
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| DistError::ResponseInvalid {
                    detail: "the recorded-fixture mock server has no scripted response left for \
                         this request"
                        .to_owned(),
                })?;
        Ok(AscResponse { status, body })
    }
}

impl ChunkTransport for AscUploadReplayServer {
    fn put(&self, url: &str, _headers: &[(String, String)], _body: &[u8]) -> DistResult<u16> {
        self.chunk_journal.borrow_mut().push(url.to_owned());
        // The injected failure keys on the chunk index: the fixture
        // URLs carry the documented 1-based `partNumber` query value.
        let index = part_number(url).map_or(usize::MAX, |part| part.saturating_sub(1));
        let fail_now = {
            let mut failed = self.failed_chunks.borrow_mut();
            failed.get_mut(&index).is_some_and(|pending| {
                if *pending {
                    *pending = false;
                    true
                } else {
                    false
                }
            })
        };
        if fail_now {
            return Ok(500);
        }
        Ok(200)
    }
}

/// Extracts the 1-based `partNumber` query value from a presigned URL
/// (the fixture URLs carry it; unknown URLs have none).
fn part_number(url: &str) -> Option<usize> {
    for pair in url.split(['?', '&']) {
        if let Some(value) = pair.strip_prefix("partNumber=") {
            return value.parse().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{AscUploadReplayServer, part_number};
    use crate::client::{AscMethod, AscRequest};
    use crate::error::DistError;
    use crate::transport::AscTransport;
    use crate::upload::ChunkTransport;

    #[test]
    fn the_replay_server_serves_the_script_in_order_and_journals() {
        let server =
            AscUploadReplayServer::new(vec![(201, "first".to_owned()), (200, "second".to_owned())]);
        for (path, expected) in [("/a", ("201", "first")), ("/b", ("200", "second"))] {
            let request = AscRequest {
                method: AscMethod::Get,
                path: path.to_owned(),
                query: Vec::new(),
                bearer_jwt: "t".to_owned(),
                body: None,
            };
            let response = server.send(&request).expect("the script serves");
            assert_eq!(response.status.to_string(), expected.0);
            assert_eq!(response.body, expected.1);
        }
        assert_eq!(server.summaries(), vec!["GET /a", "GET /b"]);
        let request = AscRequest {
            method: AscMethod::Get,
            path: "/c".to_owned(),
            query: Vec::new(),
            bearer_jwt: "t".to_owned(),
            body: None,
        };
        assert!(matches!(
            server.send(&request),
            Err(DistError::ResponseInvalid { .. })
        ));
    }

    #[test]
    fn the_chunk_transport_serves_200_and_injects_exactly_one_failure() {
        let server = AscUploadReplayServer::new(Vec::new());
        server.fail_chunk_once(1);
        let first = server
            .put(
                "https://store-030.blobstore.apple.com/x?partNumber=2",
                &[],
                &[0u8],
            )
            .expect("the chunk PUT rides");
        assert_eq!(first, 500, "the injected failure reports 500 once");
        let retry = server
            .put(
                "https://store-030.blobstore.apple.com/x?partNumber=2",
                &[],
                &[0u8],
            )
            .expect("the retry rides");
        assert_eq!(retry, 200, "the retry succeeds");
        let untouched = server
            .put(
                "https://store-030.blobstore.apple.com/x?partNumber=1",
                &[],
                &[0u8],
            )
            .expect("the other chunk rides");
        assert_eq!(untouched, 200);
        assert_eq!(server.chunk_statuses().len(), 3);
    }

    #[test]
    fn the_part_number_parses_the_documented_query_value() {
        assert_eq!(part_number("https://x/y?uploadId=1&partNumber=3"), Some(3));
        assert_eq!(part_number("https://x/y?uploadId=1"), None);
    }
}
