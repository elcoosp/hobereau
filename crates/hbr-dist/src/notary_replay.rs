//! The recorded-fixture mock server (HM-85 A1): a scripted
//! [`NotaryTransport`] implementation that replays recorded fixtures in
//! script order and journals every request summary it saw. The pin
//! suites drive the real [`crate::notary::NotaryClient`] through it —
//! the client exercises the same seam the real HTTPS edge implements,
//! and the assertions on the journal live in the tests, not here.

use std::cell::RefCell;
use std::collections::VecDeque;

use crate::error::{DistError, DistResult};
use crate::notary::{NotaryRequest, NotaryTransport};
use crate::transport::AscResponse;

/// The recorded-fixture mock server: each scripted entry is the
/// `(HTTP status, body)` pair the service responds with, in the
/// recorded order. The journal keeps one summary line per request.
pub struct NotaryReplayServer {
    script: RefCell<VecDeque<(u16, String)>>,
    journal: RefCell<Vec<String>>,
}

impl NotaryReplayServer {
    /// Builds the mock server from the recorded script.
    #[must_use]
    pub fn new(script: Vec<(u16, String)>) -> Self {
        Self {
            script: RefCell::new(script.into()),
            journal: RefCell::new(Vec::new()),
        }
    }

    /// The request summaries the server saw, in order (never carrying
    /// the bearer token — the summaries are the client's own).
    #[must_use]
    pub fn summaries(&self) -> Vec<String> {
        self.journal.borrow().clone()
    }
}

impl NotaryTransport for NotaryReplayServer {
    fn send(&self, request: &NotaryRequest) -> DistResult<AscResponse> {
        self.journal.borrow_mut().push(request.summary());
        let (status, body) =
            self.script
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| DistError::ResponseInvalid {
                    detail: "the recorded-fixture mock server has no scripted response \
                             left for this request"
                        .to_owned(),
                })?;
        Ok(AscResponse { status, body })
    }
}

#[cfg(test)]
mod tests {
    use super::NotaryReplayServer;
    use crate::client::AscMethod;
    use crate::error::DistError;
    use crate::notary::{NotaryRequest, NotaryTransport};

    #[test]
    fn the_replay_server_serves_the_script_in_order_and_journals() {
        let server =
            NotaryReplayServer::new(vec![(201, "first".to_owned()), (200, "second".to_owned())]);
        for (path, expected) in [("/a", ("201", "first")), ("/b", ("200", "second"))] {
            let request = NotaryRequest {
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
        let request = NotaryRequest {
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
}
