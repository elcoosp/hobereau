//! The GNU make jobserver, fifo style (HM-13 scope: "GNU make jobserver
//! client and server (fifo style) so child make/swift-driver do not
//! oversubscribe").
//!
//! The server creates a named FIFO under the build scratch, pre-fills it
//! with `jobs - 1` newline tokens, and keeps one read/write handle. The
//! owner's implicit top-level jobslot is the GNU make protocol: the first
//! token an owner-client acquires needs no FIFO byte, every further
//! concurrent job reads one byte and releases it back after the job
//! settles. The client implements the hbr-exec
//! [`TokenSource`](hbr_exec::TokenSource) hook, so a
//! `RealDriver::with_token_source` brackets every child spawn with a
//! jobslot; jobserver-aware children (make, swift-driver) can then share
//! the same budget through `--jobserver-auth=fifo:<path>`
//! ([`Jobserver::auth_flag`]).
//!
//! The FIFO lives under the build scratch directory, is never keyed or
//! cached, and is unlinked when the [`Jobserver`] drops.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hbr_exec::TokenSource;

use crate::error::GraphError;

/// The byte that encodes one jobslot on the wire (GNU make protocol).
const TOKEN: u8 = b'\n';

/// The id of the owner's implicit jobslot, which never touches the FIFO.
const OWNER_SLOT: u64 = 0;

/// The FIFO file name inside the build scratch directory.
const FIFO_NAME: &str = "jobserver.fifo";

/// The jobserver server/owner side: one FIFO, `jobs - 1` tokens in the
/// pipe, one implicit owner slot shared by every client of this owner
/// process (GNU make: the top-level process holds the implicit jobslot,
/// its clients never do).
pub struct Jobserver {
    fifo: PathBuf,
    state: Arc<ClientState>,
}

impl Jobserver {
    /// Creates the FIFO in `dir`, opens it read/write and fills it with
    /// `jobs - 1` tokens (the owner holds the last slot implicitly).
    ///
    /// # Errors
    ///
    /// [`GraphError::Jobserver`] (`HBR-0206`) when the FIFO cannot be
    /// created, opened or filled.
    pub fn serve(jobs: usize, dir: &Path) -> Result<Self, GraphError> {
        let jobs = jobs.max(1);
        let fifo = dir.join(FIFO_NAME);
        if !fifo.exists() {
            make_fifo(&fifo).map_err(|error| GraphError::Jobserver {
                detail: format!("cannot create {}: {error}", fifo.display()),
            })?;
        }
        // A read/write open never blocks on a FIFO (Linux and macOS), so
        // the server can open before any client appears.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .map_err(|error| GraphError::Jobserver {
                detail: format!("cannot open {}: {error}", fifo.display()),
            })?;
        let file = Arc::new(file);
        for _ in 0..jobs - 1 {
            write_token(&file, &fifo)?;
        }
        Ok(Jobserver {
            fifo: fifo.clone(),
            state: Arc::new(ClientState {
                file,
                fifo,
                owner_slot_free: AtomicBool::new(true),
                next_token_id: AtomicU64::new(OWNER_SLOT + 1),
            }),
        })
    }

    /// The GNU make fifo-style auth flag for child tools:
    /// `--jobserver-auth=fifo:<path>`.
    #[must_use]
    pub fn auth_flag(&self) -> String {
        format!("--jobserver-auth=fifo:{}", self.fifo.display())
    }

    /// The FIFO path.
    #[must_use]
    pub fn fifo_path(&self) -> &Path {
        &self.fifo
    }

    /// A new client handle. All clients of one [`Jobserver`] share the
    /// token FIFO and the owner's implicit slot (there is exactly one
    /// owner process), so an acquire in any client consumes the same
    /// budget.
    #[must_use]
    pub fn client(&self) -> JobserverClient {
        JobserverClient {
            state: Arc::clone(&self.state),
        }
    }

    /// Writes `count` extra tokens into the FIFO to release clients
    /// blocked in `acquire`. Abort-only: the budget stays inflated
    /// afterwards, so this is called exactly once when a build gives up
    /// (cancellation, fail-fast), never on the success path.
    ///
    /// # Errors
    ///
    /// [`GraphError::Jobserver`] (`HBR-0206`) when the write fails.
    pub fn wake_all(&self, count: usize) -> Result<(), GraphError> {
        for _ in 0..count {
            write_token(&self.state.file, &self.state.fifo)?;
        }
        Ok(())
    }
}

impl Drop for Jobserver {
    /// Unlinks the FIFO; the scratch directory is the build's own, so the
    /// name does not outlive the server.
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.fifo);
    }
}

/// Creates the FIFO node at `fifo` with mode 0600: rustix's `mkfifoat`
/// where it exists (Linux, the BSDs), nix's `mkfifo` on Apple targets —
/// rustix gates `mkfifoat` out on Apple, and the jobserver protocol is
/// the same named pipe on both platforms.
#[cfg(not(target_vendor = "apple"))]
fn make_fifo(fifo: &Path) -> std::io::Result<()> {
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        fifo,
        rustix::fs::Mode::from_bits_retain(0o600),
    )
    .map_err(std::io::Error::from)
}

/// Creates the FIFO node at `fifo` with mode 0600 on Apple targets
/// (nix's safe `mkfifo` wrapper; no first-party `unsafe`).
///
/// # Errors
///
/// The creation failure (an existing node, a bad parent, permissions).
#[cfg(target_vendor = "apple")]
fn make_fifo(fifo: &Path) -> std::io::Result<()> {
    nix::unistd::mkfifo(fifo, nix::sys::stat::Mode::from_bits_truncate(0o600))
        .map_err(std::io::Error::from)
}

/// Writes one token byte, mapping io failures to `HBR-0206`.
fn write_token(file: &Arc<File>, fifo: &Path) -> Result<(), GraphError> {
    let mut file: &File = file.as_ref();
    file.write_all(&[TOKEN])
        .map_err(|error| GraphError::Jobserver {
            detail: format!("cannot write a token to {}: {error}", fifo.display()),
        })
}

/// The shared client state.
struct ClientState {
    file: Arc<File>,
    fifo: PathBuf,
    /// Whether the owner's implicit slot is free (GNU make: the top-level
    /// process runs its own first job without a FIFO token).
    owner_slot_free: AtomicBool,
    /// Monotonic ids so every held token has a distinct
    /// [`TokenSource::acquire`] id while it is held.
    next_token_id: AtomicU64,
}

/// The client half of the jobserver: the [`TokenSource`] implementation
/// the scheduler wires into `RealDriver::with_token_source`, and the hook
/// jobserver-aware child tools coordinate through.
pub struct JobserverClient {
    state: Arc<ClientState>,
}

impl JobserverClient {
    /// Acquires one jobslot, blocking until a token is available. The
    /// owner's implicit slot answers the first acquire without a FIFO
    /// read.
    ///
    /// # Errors
    ///
    /// [`GraphError::Jobserver`] (`HBR-0206`) when the FIFO read fails
    /// (EOF means the last writer dropped the FIFO — the server is gone).
    pub fn acquire_slot(&self) -> Result<u64, GraphError> {
        if self.state.owner_slot_free.swap(false, Ordering::SeqCst) {
            return Ok(OWNER_SLOT);
        }
        let mut byte = [0_u8; 1];
        let mut file: &File = self.state.file.as_ref();
        file.read_exact(&mut byte)
            .map_err(|error| GraphError::Jobserver {
                detail: format!(
                    "cannot read a token from {}: {error}",
                    self.state.fifo.display()
                ),
            })?;
        Ok(self.state.next_token_id.fetch_add(1, Ordering::SeqCst))
    }

    /// Returns one jobslot: the implicit slot becomes free again, a FIFO
    /// token is written back for the next client.
    ///
    /// # Errors
    ///
    /// [`GraphError::Jobserver`] (`HBR-0206`) when the write fails.
    pub fn release_slot(&self, token: u64) -> Result<(), GraphError> {
        if token == OWNER_SLOT {
            self.state.owner_slot_free.store(true, Ordering::SeqCst);
            return Ok(());
        }
        write_token(&self.state.file, &self.state.fifo)
    }
}

impl TokenSource for JobserverClient {
    /// Blocks until a jobslot is free. `None` never happens for the
    /// jobserver client: admission control waits instead of skipping.
    fn acquire(&self) -> Option<u64> {
        self.acquire_slot().ok()
    }

    /// Returns the jobslot; a failed write is swallowed here (the driver
    /// hook cannot fail), and the next release over-fills the pipe in the
    /// worst case, never starving it.
    fn release(&self, token: u64) {
        let _ = self.release_slot(token);
    }
}
