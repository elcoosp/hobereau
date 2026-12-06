//! The jobserver token hook ([`TokenSource`]): the seam the scheduler
//! (HM-13) implements to bracket every spawn with a GNU jobserver token.

/// The jobserver token hook for the scheduler (HM-07 scope, HM-13
/// consumer): the driver consults the source around every spawn —
/// `acquire` before the child starts, `release` after the wait settles.
/// The default source hands out no tokens, so the hook is pure plumbing
/// until the scheduler wires a real GNU jobserver client.
pub trait TokenSource: Send + Sync {
    /// Called before the child is spawned. `Some(token)` identifies the
    /// acquired jobslot and is passed back to [`TokenSource::release`];
    /// `None` means "no token needed/available" and the spawn proceeds —
    /// admission control is the scheduler's policy, not the driver's.
    fn acquire(&self) -> Option<u64>;

    /// Called exactly once for every token `acquire` returned, after the
    /// child wait settled (success, failure or timeout kill).
    fn release(&self, token: u64);
}

/// The no-op default: no tokens are handed out (HM-07 ships the hook, not
/// the jobserver client).
#[derive(Debug, Default)]
pub struct NoTokens;

impl TokenSource for NoTokens {
    fn acquire(&self) -> Option<u64> {
        None
    }

    fn release(&self, _token: u64) {}
}
