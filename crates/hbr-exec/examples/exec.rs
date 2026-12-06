//! The HM-07 runnable demo of the process-spawn seam: an [`EnvPolicy`]
//! scrub, a capped timed [`RealDriver`] run of a real shell command, and a
//! [`RecordingDriver`] NDJSON log. Uses only POSIX tools (`sh`, `printf`)
//! present on every Linux host — no fakes needed to exercise the seam.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hbr_exec::{EnvPolicy, Limits, RealDriver, RecordingDriver, ToolDriver, ToolRequest};

fn main() {
    // §6: the child sees exactly the whitelist; `HBR_*` and unlisted
    // variables are stripped by construction.
    let mut raw = BTreeMap::new();
    raw.insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());
    raw.insert(
        "DEVELOPER_DIR".to_owned(),
        "/Applications/Xcode.app".to_owned(),
    );
    raw.insert("HBR_SECRET".to_owned(), "must never leak".to_owned());
    raw.insert("UNRELATED".to_owned(), "stripped".to_owned());
    let tmp = PathBuf::from("/tmp/hbr-exec-demo-tmp");
    let env = EnvPolicy::from_env(&raw, &tmp).scrub();
    println!("scrubbed env: {env:?}");

    // A capped, timed run through the only sanctioned spawn site: the
    // output cap keeps 8 bytes in memory and spills the full stream next
    // to the demo scratch dir.
    let spill = PathBuf::from("/tmp/hbr-exec-demo-spill");
    let request = ToolRequest {
        argv: vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf 0123456789abcdef".to_owned(),
        ],
        env: env.clone(),
        cwd: PathBuf::from("."),
        stdin: None,
        timeout: Some(Duration::from_secs(10)),
        limits: Limits {
            stdout_max_bytes: 8,
            stderr_max_bytes: 8,
            spill_dir: Some(spill),
        },
        tag: "demo-echo".to_owned(),
    };
    let driver = Arc::new(RealDriver::new());
    let response = driver
        .run(&request)
        .expect("sh and printf exist on every Linux host");
    println!(
        "exit={} stdout(in-memory)={:?} spill={:?} dur={:?}",
        response.exit,
        String::from_utf8_lossy(&response.stdout),
        response.stdout_spill,
        response.dur
    );

    // The recording decorator appends one deterministic NDJSON line per
    // run — the `--print-commands` and HM-40 evidence stream.
    let recorder = RecordingDriver::new(Arc::clone(&driver) as Arc<dyn ToolDriver>);
    recorder.run(&request).expect("the same request runs again");
    println!(
        "tool log:\n{}",
        String::from_utf8(recorder.log_bytes()).expect("log is utf-8")
    );
}
