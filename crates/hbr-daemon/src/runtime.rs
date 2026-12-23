//! The daemon's runtime surface: the 0700 socket directory (A2), the
//! single-instance flock (A3) and the per-connection peer credential check
//! (A2). All filesystem effects are real — the directory is created with
//! mode 0700 and verified, the lock is a real `flock(LOCK_EX|LOCK_NB)` and
//! the peer check reads the kernel's `SO_PEERCRED` credentials.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use std::os::fd::AsFd;

use rustix::fs::{FlockOperation, flock};
#[cfg(not(target_vendor = "apple"))]
use rustix::net::sockopt::socket_peercred;
use rustix::process::getuid;

use crate::error::DaemonError;

/// The runtime directory layout: the socket and the lock live here.
#[derive(Clone, Debug)]
pub struct RuntimeDir {
    /// The 0700 directory itself.
    pub dir: PathBuf,
    /// The unix socket path inside it.
    pub socket_path: PathBuf,
    /// The single-instance lock file path inside it.
    pub lock_path: PathBuf,
}

/// Creates (or repairs) the runtime directory and returns its layout.
///
/// The directory is mode 0700 — created that way, and an existing
/// directory that lost its mode is tightened back (A2: "The socket
/// directory is mode 0700").
///
/// # Errors
///
/// [`DaemonError::RuntimeDir`] when the directory cannot be created or
/// tightened; [`DaemonError::Io`] on metadata failures.
pub fn prepare_runtime_dir(base: &Path) -> Result<RuntimeDir, DaemonError> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(base)
        .map_err(|error| DaemonError::RuntimeDir {
            path: base.to_path_buf(),
            detail: format!("create failed: {error}"),
        })?;
    let metadata = std::fs::metadata(base)?;
    if !metadata.is_dir() {
        return Err(DaemonError::RuntimeDir {
            path: base.to_path_buf(),
            detail: "not a directory".to_owned(),
        });
    }
    let mode = metadata.permissions().mode();
    if mode & 0o777 != 0o700 {
        std::fs::set_permissions(base, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(RuntimeDir {
        dir: base.to_path_buf(),
        socket_path: base.join("daemon.sock"),
        lock_path: base.join("lock"),
    })
}

/// The single-instance lock (A3): an exclusive non-blocking `flock` held
/// for the lifetime of the daemon. A second instance observes
/// [`DaemonError::LockHeld`] and exits.
#[derive(Debug)]
pub struct InstanceLock {
    file: File,
}

impl InstanceLock {
    /// The held lock file (the flock lives as long as this File does;
    /// dropping the [`InstanceLock`] releases the lock).
    #[must_use]
    pub fn lock_file(&self) -> &File {
        &self.file
    }

    /// Acquires the exclusive non-blocking flock on `path`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::LockHeld`] when another process holds the lock;
    /// [`DaemonError::Io`] when the file cannot be opened.
    pub fn acquire(path: &Path) -> Result<Self, DaemonError> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        flock(file.as_fd(), FlockOperation::NonBlockingLockExclusive).map_err(|error| {
            DaemonError::LockHeld {
                detail: format!("flock on the lock file is held elsewhere ({error})"),
            }
        })?;
        Ok(InstanceLock { file })
    }
}

/// Reads the connected peer's kernel credentials and refuses the
/// connection when the peer is not the daemon's owner (A2: "connections
/// from other users are refused" — the typed refusal is `HBR-1803`).
///
/// # Errors
///
/// [`DaemonError::PeerRefused`] when the peer uid differs;
/// [`DaemonError::Io`] when the kernel refuses the credential read.
pub fn check_peer(stream: &UnixStream, owner_uid: u32) -> Result<(), DaemonError> {
    let peer_uid = peer_uid(stream)?;
    if peer_uid != owner_uid {
        return Err(DaemonError::PeerRefused {
            peer_uid,
            owner_uid,
        });
    }
    Ok(())
}

/// The connected peer's kernel-reported uid: `SO_PEERCRED` through rustix
/// where the kernel offers it (Linux, the BSDs), `LOCAL_PEERCRED` through
/// nix on Apple targets — rustix gates `socket_peercred` to non-Apple, and
/// the check is the same A2 pin on both platforms.
fn peer_uid(stream: &UnixStream) -> Result<u32, DaemonError> {
    #[cfg(target_vendor = "apple")]
    {
        let credentials =
            nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::LocalPeerCred)
                .map_err(|errno| DaemonError::Io(errno.into()))?;
        Ok(credentials.uid())
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let credentials = socket_peercred(stream).map_err(|errno| DaemonError::Io(errno.into()))?;
        Ok(credentials.uid.as_raw())
    }
}

/// The daemon owner's uid (the serve process's own uid).
#[must_use]
pub fn owner_uid() -> u32 {
    getuid().as_raw()
}

/// Removes the socket and lock files after a clean exit (A3: "Idle exit
/// and daemon stop leave no stale socket or lock").
///
/// # Errors
///
/// Propagates the underlying removal IO failure (a missing file is fine —
/// the removal is idempotent).
pub fn clean_exit_files(runtime: &RuntimeDir) -> Result<(bool, bool), DaemonError> {
    let removed_socket = match std::fs::remove_file(&runtime.socket_path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    let removed_lock = match std::fs::remove_file(&runtime.lock_path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    Ok((removed_socket, removed_lock))
}

/// The stale runtime files under `base`: the socket and lock files
/// present while no daemon holds the instance lock (HM-116's
/// `doctor --fix` cleanup probe). The probe opens the EXISTING lock file
/// only — a missing lock file never gets created — and tries the same
/// non-blocking exclusive flock the daemon holds. A live daemon keeps
/// the flock, so the answer is an empty list; an absent or unheld lock
/// names the files a cleanup may remove.
#[must_use]
pub fn stale_files(base: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    let runtime = RuntimeDir {
        dir: base.to_path_buf(),
        socket_path: base.join("daemon.sock"),
        lock_path: base.join("lock"),
    };
    // A held lock means a live daemon: nothing under the dir is stale.
    let probe = OpenOptions::new().write(true).open(&runtime.lock_path);
    if let Ok(file) = probe
        && flock(file.as_fd(), FlockOperation::NonBlockingLockExclusive).is_err()
    {
        return Vec::new();
    }
    // The probe released with the fd's drop; a lock file that did not
    // exist answers "no daemon" the same way.
    entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path == &runtime.socket_path || path == &runtime.lock_path)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runtime dir is created 0700 and an existing looser dir is
    /// tightened back to 0700 (A2).
    #[test]
    fn runtime_dir_is_0700() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path().join("daemon");
        let runtime = prepare_runtime_dir(&base).expect("the dir prepares");
        let mode = std::fs::metadata(&base)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the dir is created 0700");
        assert_eq!(runtime.socket_path.parent(), Some(base.as_path()));
        // A looser existing dir is tightened.
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).expect("chmod 755");
        prepare_runtime_dir(&base).expect("the repair prepares");
        let mode = std::fs::metadata(&base)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the dir is tightened back to 0700");
    }

    /// The single-instance lock: the first acquire succeeds, a second
    /// concurrent acquire is the typed `HBR-1802` refusal, and after the
    /// holder drops, the lock is free again.
    #[test]
    fn lock_is_single_instance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lock_path = dir.path().join("lock");
        let first = InstanceLock::acquire(&lock_path).expect("the first acquire");
        let second = InstanceLock::acquire(&lock_path).unwrap_err();
        assert!(matches!(second, DaemonError::LockHeld { .. }));
        assert_eq!(
            second.diagnostic().code().raw(),
            1802,
            "the refusal is HBR-1802"
        );
        drop(first);
        let third = InstanceLock::acquire(&lock_path).expect("the lock is free after drop");
        drop(third);
    }

    /// A peer whose kernel uid differs from the owner is refused with the
    /// typed `HBR-1803` (the decision function over real kernel
    /// credentials; same-uid peers pass — every connection in this test
    /// suite rides the real syscall).
    #[test]
    fn peer_check_refuses_foreign_uid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = dir.path().join("a.sock");
        let b = dir.path().join("b.sock");
        let listener = std::os::unix::net::UnixListener::bind(&a).expect("bind a");
        let client = UnixStream::connect(&a).expect("connect a");
        let (accepted, _) = listener.accept().expect("accept");
        // A foreign-owner check against a real, same-uid connection: the
        // peer's kernel uid is our own uid, so a check against a DIFFERENT
        // owner uid refuses (the cross-user e2e case needs two uid accounts
        // — T4 territory; the decision path is pinned here at T2).
        let foreign = owner_uid() + 1;
        let error = check_peer(&client, foreign).unwrap_err();
        assert!(matches!(error, DaemonError::PeerRefused { .. }));
        assert_eq!(error.diagnostic().code().raw(), 1803);
        // The same-uid check passes.
        check_peer(&client, owner_uid()).expect("the owner connects");
        drop(accepted);
        let _ = std::fs::remove_file(&b);
    }

    /// The clean-exit removal is idempotent and reports what it removed.
    #[test]
    fn clean_exit_files_are_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let runtime = RuntimeDir {
            dir: dir.path().to_path_buf(),
            socket_path: dir.path().join("daemon.sock"),
            lock_path: dir.path().join("lock"),
        };
        std::fs::write(&runtime.socket_path, b"").expect("socket file");
        let (socket, lock) = clean_exit_files(&runtime).expect("the cleanup runs");
        assert!(socket);
        assert!(!lock, "the lock file was never created");
        // Second pass: nothing to remove, no error.
        let (socket, lock) = clean_exit_files(&runtime).expect("the cleanup is idempotent");
        assert!(!socket);
        assert!(!lock);
    }
}
