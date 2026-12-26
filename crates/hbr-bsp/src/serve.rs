//! The real stdio edge: the `hobereau bsp` server loop. Reads framed
//! JSON-RPC messages from the reader, dispatches through the session
//! core, writes every produced frame to the writer; exits 0 after the
//! `exit` notification or the peer's hangup.

use std::io::{BufRead, Write};

use crate::rpc::{read_message, write_message};
use crate::session::{BspSession, BspSessionConfig};

/// Serves BSP over the given reader/writer until `exit`, `shutdown` +
/// hangup, or a transport error. Returns the process exit code: `0` for
/// the clean paths, `1` for a transport failure.
///
/// # Errors
///
/// The loop never returns an error — transport failures resolve to the
/// exit code (a server process communicates through its exit, not a
/// panic); the `Err` arm exists for the typed-config path
/// ([`crate::error::BspError`] from [`BspSession::open`]).
pub fn serve_stdio<R: BufRead, W: Write>(
    config: &BspSessionConfig,
    reader: &mut R,
    writer: &mut W,
) -> crate::error::BspResult<i32> {
    let mut session = BspSession::open(config)?;
    Ok(serve_session(&mut session, reader, writer))
}

/// Serves an already-opened session over the given reader/writer until
/// `exit`, hangup, or a transport error, returning the process exit code
/// (`0` clean, `1` transport failure).
///
/// The CLI opens the session (and lands the discovery files) first, so
/// this edge lets the server loop reuse that session without lowering the
/// workspace twice.
pub fn serve_session<R: BufRead, W: Write>(
    session: &mut BspSession,
    reader: &mut R,
    writer: &mut W,
) -> i32 {
    loop {
        let message = match read_message(reader) {
            Ok(Some(message)) => message,
            Ok(None) => return 0,
            Err(_) => return 1,
        };
        for produced in session.handle(&message) {
            if write_message(writer, &produced).is_err() {
                return 1;
            }
        }
        if session.should_exit() {
            return 0;
        }
    }
}
