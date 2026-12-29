//! The fake agent (HM-96 slice b's T2 fake): the agent side of the
//! `hot-reload-v1` protocol over a REAL Unix-domain listener — the
//! pin's "fake agent" is the process identity, not a simulated
//! socket. [`FakeAgent::listen`] binds the path the plan names,
//! [`FakeAgent::serve`] accepts exactly one connection and speaks the
//! documented server half (the same framing helpers the host rides),
//! every received frame lands in the journal the pins assert on, and
//! [`AgentFault`] injects the four refusal shapes (a wrong version, a
//! typed `error` reply, a non-JSON frame, a `staged` echo that
//! disagrees with the announcement). Deterministic: no wall clock, no
//! pids, no addresses.
//!
//! Plan pin, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A2** "hobereau hot recompiles a changed file into a replacement
//! > dylib and delivers it to the agent over the socket protocol (fake
//! > agent test)."

use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Mutex;

use crate::reload::{
    load_body, loaded_json, read_frame, ready_json, staged_json, versioned_json, write_frame,
};

/// The `hello` announcement the agent received (the journal record
/// the pins assert on).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentHello {
    /// The announced product (the app module's name).
    pub app: String,
    /// The announced replacement dylib (`<name>.debug.dylib`).
    pub dylib: String,
    /// The announced byte size (the body frame must carry exactly it).
    pub size: usize,
}

/// The fault injection: the four refusal shapes the protocol's typed
/// refusals must map (plus the clean service).
#[derive(Clone, Copy, Debug)]
pub enum AgentFault {
    /// The clean service: ready → staged (echo) → loaded.
    None,
    /// The ready reply speaks a wrong protocol version (the version
    /// gate must refuse before any op or payload reads).
    WrongVersion(u32),
    /// The agent refuses the announcement with its own code and
    /// detail (the host's typed refusal carries both).
    Refuse {
        /// The agent's own code.
        code: &'static str,
        /// The agent's own detail.
        detail: &'static str,
    },
    /// The agent's reply frame is not JSON at all (the frame reads,
    /// the body does not).
    Garbage,
    /// The agent stages the body but echoes a size that disagrees
    /// with the announcement (the delivery is never assumed
    /// complete).
    OversizeStaged,
}

/// The journal one served connection records.
#[derive(Default)]
struct AgentJournal {
    hello: Option<AgentHello>,
    body: Option<Vec<u8>>,
    ops: Vec<String>,
}

/// The fake agent: a real Unix-domain listener with a one-shot server
/// half and a journal.
pub struct FakeAgent {
    listener: UnixListener,
    state: Mutex<AgentJournal>,
}

impl FakeAgent {
    /// Binds the listener on `path` (a stale socket file from a
    /// previous run unlinks first — the bind refuses otherwise).
    ///
    /// # Errors
    ///
    /// The underlying `bind(2)` failure text when the socket cannot
    /// bind.
    pub fn listen(path: &Path) -> io::Result<Self> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        Ok(Self {
            listener,
            state: Mutex::new(AgentJournal::default()),
        })
    }

    /// Accepts exactly one connection and speaks the server half
    /// under `fault`. The tests run it on their own thread so the
    /// blocking host side proceeds.
    ///
    /// # Errors
    ///
    /// The accept/framing failure text (the host's typed refusals are
    /// the contract; the fake surfaces plain I/O errors).
    pub fn serve(&self, fault: AgentFault) -> io::Result<()> {
        let (stream, _) = self.listener.accept()?;
        self.serve_stream(&stream, fault)
    }

    /// The server half over one accepted stream (split out so the
    /// journal stays the only assertable surface).
    fn serve_stream(&self, stream: &UnixStream, fault: AgentFault) -> io::Result<()> {
        // The hello announcement: the version gate passes (the fake
        // speaks the documented version), then the fields read.
        let announcement = read_frame(stream).map_err(io::Error::other)?;
        let hello = parse_hello(&announcement).map_err(io::Error::other)?;
        {
            let mut state = self.lock();
            state.ops.push("hello".to_owned());
            state.hello = Some(hello.clone());
        }
        // The reply: clean ready, or the injected fault shape.
        match fault {
            AgentFault::None => write_frame(stream, &ready_json()).map_err(io::Error::other)?,
            AgentFault::WrongVersion(v) => {
                write_frame(stream, &versioned_json(v, "ready")).map_err(io::Error::other)?;
                return Ok(());
            }
            AgentFault::Refuse { code, detail } => {
                write_frame(stream, &crate::reload::error_json(code, detail))
                    .map_err(io::Error::other)?;
                return Ok(());
            }
            AgentFault::Garbage => {
                write_frame(stream, b"not-json-at-all").map_err(io::Error::other)?;
                return Ok(());
            }
            // The staged fault corrupts only the ECHO: the ready
            // reply rides the normal shape, the host sends the body,
            // and the echo then disagrees with the announcement.
            AgentFault::OversizeStaged => {
                write_frame(stream, &ready_json()).map_err(io::Error::other)?;
            }
        }
        // The body frame: exactly the announced size (the fake
        // records what actually arrived — the pins assert
        // byte-identity, they do not assume it).
        let body = read_frame(stream).map_err(io::Error::other)?;
        {
            let mut state = self.lock();
            state.ops.push("body".to_owned());
            state.body = Some(body);
        }
        // The staged echo: the received length under the clean
        // service, one past the announcement under the fault (the
        // host's size check must refuse the mismatch). The fault
        // service stops here — the host refuses typed and hangs up,
        // so the load step never rides a faulted connection.
        let echo = match fault {
            AgentFault::OversizeStaged => {
                write_frame(stream, &staged_json(hello.size + 1)).map_err(io::Error::other)?;
                return Ok(());
            }
            _ => hello.size,
        };
        write_frame(stream, &staged_json(echo)).map_err(io::Error::other)?;
        // The load request and the loaded reply.
        let load = read_frame(stream).map_err(io::Error::other)?;
        if load != load_body() {
            return Err(io::Error::other(
                "the fake agent received a frame that is not the documented load request",
            ));
        }
        self.lock().ops.push("load".to_owned());
        write_frame(stream, &loaded_json()).map_err(io::Error::other)?;
        Ok(())
    }

    /// The recorded `hello` announcement.
    ///
    /// # Panics
    ///
    /// Panics when the journal mutex is poisoned (never in practice:
    /// no closure panics while holding the lock).
    #[must_use]
    pub fn hello(&self) -> Option<AgentHello> {
        self.lock().hello.clone()
    }

    /// The received body bytes (the whole dylib under a clean
    /// service).
    ///
    /// # Panics
    ///
    /// Panics when the journal mutex is poisoned (never in practice).
    #[must_use]
    pub fn body(&self) -> Option<Vec<u8>> {
        self.lock().body.clone()
    }

    /// The received ops, in order (`hello`, `body`, `load` under a
    /// clean service).
    ///
    /// # Panics
    ///
    /// Panics when the journal mutex is poisoned (never in practice).
    #[must_use]
    pub fn ops(&self) -> Vec<String> {
        self.lock().ops.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AgentJournal> {
        self.state
            .lock()
            .expect("the fake agent's journal lock holds")
    }
}

/// Parses the announcement into the journal record (the version gate
/// and the op check ride the same shapes the host enforces).
fn parse_hello(announcement: &[u8]) -> Result<AgentHello, String> {
    crate::check_json_size(announcement.len())?;
    let value: serde_json::Value = serde_json::from_slice(announcement)
        .map_err(|error| format!("the announcement is not JSON: {error}"))?;
    let version = value.get("v").and_then(serde_json::Value::as_u64);
    if version != Some(1) {
        return Err(format!(
            "the announcement speaks version {version:?}, the fake agent speaks 1"
        ));
    }
    if value.get("op").and_then(serde_json::Value::as_str) != Some("hello") {
        return Err("the announcement is not a hello".to_owned());
    }
    let app = value
        .get("app")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "the announcement carries no app".to_owned())?
        .to_owned();
    let dylib = value
        .get("dylib")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "the announcement carries no dylib".to_owned())?
        .to_owned();
    let size = value
        .get("size")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "the announcement carries no size".to_owned())?;
    Ok(AgentHello {
        app,
        dylib,
        size: usize::try_from(size).unwrap_or(usize::MAX),
    })
}
