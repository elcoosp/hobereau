//! HM-05 copy contract tests: in-process reflink, per-volume capabilities,
//! materialize policies.
//!
//! Plan pins (milestones/HM-05.md, quoted verbatim):
//! - A1: "The reflink path performs zero process spawns."
//! - A2: "Capability probes are memoized per device id, not per process; a
//!   cross-device copy falls back without error."

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::{CopyMechanism, FileCopy, MaterializePolicy, VolumeCaps};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-copy-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn yes_caps(_dev: u64, _scratch: &Path) -> VolumeCaps {
    VolumeCaps {
        reflink: true,
        case_sensitive: true,
    }
}

fn no_caps(_dev: u64, _scratch: &Path) -> VolumeCaps {
    VolumeCaps {
        reflink: false,
        case_sensitive: true,
    }
}

/// A1 (first half): the source tree of the reflink backend contains no
/// process-spawn machinery at all — the v1 `/bin/cp -c` helper is gone.
/// (`std::process::id()` pid lookups are not spawns and are allowed.)
#[test]
fn a1_reflink_backend_source_has_no_spawn_machinery() {
    // "The reflink path performs zero process spawns."
    for file in ["copy.rs", "volume.rs"] {
        let source =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file))
                .expect("backend source is readable");
        for machinery in ["Command", ".spawn(", ".output(", ".status("] {
            assert!(
                !source.contains(machinery),
                "{file} must not contain spawn machinery ({machinery}); the v1 cp -c helper \
                 is superseded"
            );
        }
    }
}

/// A1 (second half): with a faked clone backend the reflink path runs the
/// clone exactly once — no `cp` runner, no second materialization pass.
#[test]
fn a1_reflink_path_runs_the_clone_once_and_nothing_else() {
    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let file_copy = FileCopy::custom(
        Arc::new(yes_caps),
        Arc::new(move |src: &Path, dst: &Path| {
            recorder.lock().expect("recorder lock").push(format!(
                "clone {} {}",
                src.display(),
                dst.display()
            ));
            // The fake clone writes distinguishable bytes: if the in-process
            // fallback also ran, they would be overwritten by src's content.
            std::fs::write(dst, b"cloned-by-fake-backend").expect("fake clone write");
            Ok(())
        }),
    );

    let root = scratch("reflink-path");
    let src = root.join("src.bin");
    let dst = root.join("dst.bin");
    std::fs::write(&src, b"plain source bytes").expect("src written");

    let mechanism = file_copy
        .copy_file(&src, &dst)
        .expect("copy succeeds via reflink");
    assert_eq!(mechanism, CopyMechanism::Reflink);
    assert_eq!(
        *calls.lock().expect("calls lock"),
        vec![format!("clone {} {}", src.display(), dst.display())],
        "the in-process clone received exactly the src and dst paths"
    );
    assert_eq!(
        std::fs::read(&dst).expect("dst read"),
        b"cloned-by-fake-backend",
        "no fallback pass re-copied the bytes after the clone"
    );
}

/// A2 (first half): the probe result is memoized per device id — two copies
/// from the same volume probe once.
#[test]
fn a2_capability_probe_is_memoized_per_device() {
    // "Capability probes are memoized per device id, not per process; a
    // cross-device copy falls back without error."
    let probes: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&probes);
    let file_copy = FileCopy::custom(
        Arc::new(move |dev: u64, scratch: &Path| {
            recorder.lock().expect("recorder lock").push(dev);
            yes_caps(dev, scratch)
        }),
        Arc::new(|_src: &Path, _dst: &Path| Err(std::io::Error::other("no real clone in test"))),
    );

    let root = scratch("probe-memo");
    let first_src = root.join("first.bin");
    let first_dst = root.join("first-out.bin");
    let second_src = root.join("second.bin");
    let second_dst = root.join("second-out.bin");
    std::fs::write(&first_src, b"one").expect("first src");
    std::fs::write(&second_src, b"two").expect("second src");

    let first = file_copy
        .copy_file(&first_src, &first_dst)
        .expect("first copy");
    let second = file_copy
        .copy_file(&second_src, &second_dst)
        .expect("second copy");
    assert_eq!(first, CopyMechanism::Fallback, "clone fails in test");
    assert_eq!(second, CopyMechanism::Fallback, "clone fails in test");
    let probe_log = probes.lock().expect("probes lock");
    assert_eq!(probe_log.len(), 1, "one probe call for one device id");
    assert_eq!(probe_log[0], std::fs::metadata(&root).expect("dev").dev());
}

/// A2 (second half): a clone that fails with EXDEV (cross-device) falls back
/// to the plain copy and reports success, never an error.
#[test]
fn a2_cross_device_clone_falls_back_without_error() {
    let file_copy = FileCopy::custom(
        Arc::new(yes_caps),
        Arc::new(|_src: &Path, _dst: &Path| Err(std::io::Error::from_raw_os_error(libc_exdev()))),
    );

    let root = scratch("cross-device");
    let src = root.join("cross.bin");
    let dst = root.join("cross-out.bin");
    std::fs::write(&src, b"cross-device payload").expect("src written");

    let mechanism = file_copy
        .copy_file(&src, &dst)
        .expect("cross-device copy falls back");
    assert_eq!(mechanism, CopyMechanism::Fallback);
    assert_eq!(
        std::fs::read(&dst).expect("dst read"),
        b"cross-device payload"
    );
}

/// EXDEV = 18 on Linux (and every Unix this crate supports).
fn libc_exdev() -> i32 {
    18
}

/// Policy `Copy` never attempts the clone even when the volume supports it.
#[test]
fn copy_policy_skips_the_clone_attempt() {
    let calls: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let recorder = Arc::clone(&calls);
    let mut file_copy = FileCopy::custom(
        Arc::new(yes_caps),
        Arc::new(move |_src: &Path, _dst: &Path| {
            *recorder.lock().expect("recorder lock") += 1;
            Ok(())
        }),
    );
    file_copy.set_policy(MaterializePolicy::Copy);

    let root = scratch("policy-copy");
    let src = root.join("src.bin");
    let dst = root.join("dst.bin");
    std::fs::write(&src, b"plain copy policy").expect("src written");

    let mechanism = file_copy.copy_file(&src, &dst).expect("copy succeeds");
    assert_eq!(mechanism, CopyMechanism::Fallback);
    assert_eq!(
        *calls.lock().expect("calls lock"),
        0,
        "clone never attempted"
    );
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"plain copy policy");
}

/// Policy `HardlinkReadOnly` links the file and marks the destination
/// read-only; a hardlink failure is a typed error, never a silent policy
/// change.
#[test]
fn hardlink_read_only_policy_links_and_locks() {
    use std::os::unix::fs::PermissionsExt;
    let file_copy = FileCopy::with_policy(MaterializePolicy::HardlinkReadOnly);

    let root = scratch("hardlink");
    let src = root.join("linked.bin");
    let dst = root.join("linked-out.bin");
    std::fs::write(&src, b"hardlinked payload").expect("src written");

    let mechanism = file_copy.copy_file(&src, &dst).expect("hardlink succeeds");
    assert_eq!(mechanism, CopyMechanism::Hardlink);
    assert_eq!(
        std::fs::read(&dst).expect("dst read"),
        b"hardlinked payload"
    );
    let mode = std::fs::metadata(&dst)
        .expect("dst stat")
        .permissions()
        .mode();
    assert_eq!(mode & 0o222, 0, "destination is read-only");
}

/// The real backend materializes bytes on this platform regardless of which
/// mechanism the local filesystem picks (Linux ext4 has no reflink; btrfs
/// and macOS APFS clone).
#[test]
fn real_backend_copies_bytes_on_this_platform() {
    let file_copy = FileCopy::new();
    let root = scratch("real");
    let src = root.join("real.bin");
    let dst = root.join("real-out.bin");
    std::fs::write(&src, b"real payload").expect("src written");

    let mechanism = file_copy.copy_file(&src, &dst).expect("copy succeeds");
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"real payload");
    assert!(
        mechanism == CopyMechanism::Reflink
            || mechanism == CopyMechanism::Fallback
            || mechanism == CopyMechanism::Hardlink,
        "mechanism is one of the defined materializations"
    );
}

/// A copy whose every mechanism failed surfaces the typed `Copy` diagnostic
/// (`HBR-0008`), not an `io::Error` leak.
#[test]
fn total_failure_maps_to_the_copy_diagnostic() {
    let file_copy = FileCopy::custom(Arc::new(no_caps), Arc::new(|_s: &Path, _d: &Path| Ok(())));
    let ghost_src = scratch("total-failure").join("missing.bin");
    let dst = scratch("total-failure-dst").join("never.bin");
    let error = file_copy
        .copy_file(&ghost_src, &dst)
        .expect_err("no source");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0008");
}
