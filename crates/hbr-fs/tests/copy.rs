//! HM-02 reflink/copy contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-02 A3): "Reflink uses `cp -c` when
//! the probe succeeds and `std::fs::copy` otherwise; both paths are tested with
//! a faked probe."

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use hbr_fs::{CopyMechanism, FileCopy};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-copy-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

#[test]
fn a3_probe_success_uses_cp_c() {
    // Faked probe: `cp -c` is available. The runner records the argv it was
    // handed instead of executing it, proving the reflink path was chosen.
    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let file_copy = FileCopy::custom(
        Box::new(|| true),
        Box::new(move |src: &Path, dst: &Path| {
            recorder.lock().expect("recorder lock").push(format!(
                "/bin/cp -c {} {}",
                src.display(),
                dst.display()
            ));
            Ok(())
        }),
    );

    let mechanism = file_copy
        .copy_file(
            Path::new("/inputs/object.o"),
            Path::new("/outputs/object.o"),
        )
        .expect("copy succeeds");
    assert_eq!(mechanism, CopyMechanism::Reflink);
    assert_eq!(
        *calls.lock().expect("calls lock"),
        vec!["/bin/cp -c /inputs/object.o /outputs/object.o"]
    );
}

#[test]
fn a3_probe_failure_uses_std_fs_copy() {
    // Faked probe: `cp -c` unavailable. The real `std::fs::copy` fallback
    // runs, and the (faked) cp runner is never invoked.
    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let file_copy = FileCopy::custom(
        Box::new(|| false),
        Box::new(move |_src: &Path, _dst: &Path| {
            recorder
                .lock()
                .expect("recorder lock")
                .push("cp ran".to_owned());
            Ok(())
        }),
    );

    let root = scratch("fallback");
    let src = root.join("src.bin");
    let dst = root.join("dst.bin");
    std::fs::write(&src, b"payload bytes").expect("src written");

    let mechanism = file_copy.copy_file(&src, &dst).expect("copy succeeds");
    assert_eq!(mechanism, CopyMechanism::Fallback);
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"payload bytes");
    assert!(
        calls.lock().expect("calls lock").is_empty(),
        "cp was never invoked"
    );
}

#[test]
fn a3_reflink_failure_falls_back_to_plain_copy() {
    // Probe says reflink works, but the actual `cp -c` run fails; the helper
    // must fall back to `std::fs::copy` rather than error out.
    let file_copy = FileCopy::custom(
        Box::new(|| true),
        Box::new(|_src: &Path, _dst: &Path| Err(std::io::Error::other("clonefile unsupported"))),
    );

    let root = scratch("reflink-failure");
    let src = root.join("src.bin");
    let dst = root.join("dst.bin");
    std::fs::write(&src, b"fallback me").expect("src written");

    let mechanism = file_copy
        .copy_file(&src, &dst)
        .expect("copy succeeds via fallback");
    assert_eq!(mechanism, CopyMechanism::Fallback);
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"fallback me");
}

#[test]
fn a3_real_backend_copies_bytes_on_this_platform() {
    // The real backend copies content regardless of which mechanism the
    // platform picks (Linux GNU cp has no `-c`; macOS `cp -c` clones).
    let file_copy = FileCopy::new();
    let root = scratch("real");
    let src = root.join("real.bin");
    let dst = root.join("real-out.bin");
    std::fs::write(&src, b"real payload").expect("src written");

    let mechanism = file_copy.copy_file(&src, &dst).expect("copy succeeds");
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"real payload");
    assert!(
        mechanism == CopyMechanism::Reflink || mechanism == CopyMechanism::Fallback,
        "mechanism is one of the two defined paths"
    );
}
