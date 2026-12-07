//! The [`CancelToken`] (HM-13): cooperative cancellation that kills child
//! process groups. The scheduler hands one token to every action through
//! [`ExecCtx`](crate::ExecCtx); a long-running action registers the
//! process group of each child it spawns (via the hbr-exec
//! [`RealDriver`](hbr_exec::RealDriver) `spawn` handle) so a cancellation
//! sweep signals the whole group within the one-second A4 budget instead
//! of waiting for the child's natural completion.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use hbr_diag::Diagnostic;

/// What one [`CancelToken::cancel`] sweep did.
#[derive(Debug, Default)]
pub struct CancelOutcome {
    /// How many live process groups were signalled.
    pub groups: usize,
    /// Diagnostics for groups the kernel refused to signal (`HBR-1010`).
    /// A group that already exited is not an error: the signal is
    /// best-effort and the child's exit is the goal.
    pub errors: Vec<Diagnostic>,
}

/// The shared state behind a [`CancelToken`].
#[derive(Debug, Default)]
struct Inner {
    cancelled: Mutex<bool>,
    /// Live child process group ids, registered by actions right after
    /// spawning and removed when the child is reaped. Sorted for
    /// deterministic sweeps.
    groups: Mutex<BTreeSet<u32>>,
}

/// A clonable cancellation handle (HM-13 scope: "cancellation token").
/// `cancel` sets the flag and kills every registered process group in one
/// sweep; scheduled tasks observe the flag between phases and classify
/// themselves as cancelled instead of failed.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    inner: Arc<Inner>,
}

impl CancelToken {
    /// Creates an uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        CancelToken::default()
    }

    /// `true` once [`CancelToken::cancel`] ran (external cancellation or
    /// a fail-fast abort).
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned flag mutex, which cannot happen: the
    /// lock guards a plain bool and its critical sections never panic.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        *self
            .inner
            .cancelled
            .lock()
            .expect("cancel flag lock is not poisoned")
    }

    /// Requests cancellation: sets the flag and sends `SIGKILL` to every
    /// registered child process group, so long-running tools die within
    /// the one-second A4 budget. Idempotent; a second call finds no live
    /// registrations and only re-reports the flag.
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned flag or registry mutex, which cannot
    /// happen: both critical sections never panic.
    #[must_use]
    pub fn cancel(&self) -> CancelOutcome {
        let mut outcome = CancelOutcome::default();
        *self
            .inner
            .cancelled
            .lock()
            .expect("cancel flag lock is not poisoned") = true;
        let groups: Vec<u32> = self
            .inner
            .groups
            .lock()
            .expect("group registry lock is not poisoned")
            .iter()
            .copied()
            .collect();
        // Registration spans exactly the live window (before the first
        // wait until after the reap), so every target is still killable;
        // kernel refusals surface instead of being skipped (P2).
        for pid in groups {
            match hbr_exec::kill_process_group(pid) {
                Ok(()) => outcome.groups += 1,
                Err(error) => outcome.errors.push(error),
            }
        }
        outcome
    }

    /// Registers a live child process group (called by an action right
    /// after spawning, before it starts waiting).
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned registry mutex, which cannot happen:
    /// the critical section never panics.
    pub fn register_group(&self, pid: u32) {
        self.inner
            .groups
            .lock()
            .expect("group registry lock is not poisoned")
            .insert(pid);
    }

    /// Removes a child process group after its run settled, so a later
    /// cancellation sweep never signals a recycled pid.
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned registry mutex, which cannot happen:
    /// the critical section never panics.
    pub fn unregister_group(&self, pid: u32) {
        self.inner
            .groups
            .lock()
            .expect("group registry lock is not poisoned")
            .remove(&pid);
    }
}
