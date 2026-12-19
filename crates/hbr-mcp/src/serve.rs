//! The real stdio edge: the `hobereau-mcp` server loop. A reader thread
//! feeds inbound client messages into a command channel; the build tool
//! call runs on a worker thread that forwards its response into the same
//! channel, so the loop keeps reading (and answering) while a build is
//! in flight — which is what makes A4's cancellation reachable: the
//! `notifications/cancelled` handler cancels the worker's token as soon
//! as the notification arrives, not after the build settles.

use std::io::{BufRead, Write};
use std::sync::mpsc;

use crate::rpc::{self, Message, write_message};
use crate::session::{McpSession, McpSessionConfig};

/// One event on the serve loop's command channel: a client message from
/// the reader thread or a spawned build's finished response.
enum LoopEvent {
    /// A message read from the client (or a transport end/failure).
    Client(Option<Result<Message, String>>),
    /// The response of a spawned tool call.
    Done(Message),
}

/// Serves MCP over the given reader/writer until the peer hangs up or a
/// transport failure ends the loop. Returns the process exit code: `0`
/// for the clean paths, `1` for a transport failure.
///
/// # Errors
///
/// The loop never returns an error — transport failures resolve to the
/// exit code (a server process communicates through its exit, not a
/// panic); the `Err` arm exists for the typed-config path
/// ([`crate::error::McpError`] from [`McpSession::open`]).
pub fn serve_stdio<R: BufRead + Send + 'static, W: Write + 'static>(
    config: &McpSessionConfig,
    mut reader: R,
    mut writer: W,
) -> crate::error::McpResult<i32> {
    let mut session = McpSession::open(config)?;
    let (tx, rx) = mpsc::channel::<LoopEvent>();
    // The reader thread: every inbound line becomes a Client event; EOF
    // and read failures end the stream.
    let reader_tx = tx.clone();
    std::thread::spawn(move || {
        loop {
            let event = match rpc::read_message(&mut reader) {
                // EOF and read failures end the stream identically.
                Ok(Some(parsed)) => LoopEvent::Client(Some(parsed)),
                Ok(None) | Err(_) => LoopEvent::Client(None),
            };
            let ended = matches!(event, LoopEvent::Client(None));
            if reader_tx.send(event).is_err() {
                return;
            }
            if ended {
                return;
            }
        }
    });
    loop {
        let Ok(event) = rx.recv() else {
            // All senders dropped (the reader ended and no worker runs).
            return Ok(0);
        };
        match event {
            LoopEvent::Done(message) => {
                if write_message(&mut writer, &message).is_err() {
                    return Ok(1);
                }
            }
            LoopEvent::Client(parsed) => {
                let Some(parsed) = parsed else {
                    // The client hung up. Drop the loop's sender so the
                    // drain below ends when the last worker finishes,
                    // then exit clean.
                    drop(tx);
                    while let Ok(event) = rx.recv() {
                        if let LoopEvent::Done(message) = event
                            && write_message(&mut writer, &message).is_err()
                        {
                            return Ok(1);
                        }
                    }
                    return Ok(0);
                };
                match parsed {
                    Ok(message) => {
                        let outcome = session.handle(&message);
                        for reply in &outcome.replies {
                            if write_message(&mut writer, reply).is_err() {
                                return Ok(1);
                            }
                        }
                        if let Some(spawned) = outcome.spawned {
                            let worker_tx = tx.clone();
                            std::thread::spawn(move || {
                                if let Ok(done) = spawned.rx.recv() {
                                    let _ = worker_tx.send(LoopEvent::Done(done));
                                }
                            });
                        }
                    }
                    Err(detail) => {
                        // A line that is not JSON: the parse error the
                        // JSON-RPC contract answers with.
                        let parse_error = rpc::response_err_no_id(
                            rpc::RPC_PARSE_ERROR,
                            &format!("the line does not parse as JSON: {detail}"),
                        );
                        if write_message(&mut writer, &parse_error).is_err() {
                            return Ok(1);
                        }
                    }
                }
            }
        }
    }
}
