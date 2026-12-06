//! hbr-exec benchmarks (criterion, `sample_size(10)` per §10): the pure hot
//! paths a scheduler touches on every spawn — the [`EnvPolicy`] whitelist
//! scrub and the [`RecordingDriver`] NDJSON emission. HM-07 names no
//! performance budget, so these rows exist for gate hygiene (G3) and as the
//! baseline for the HM-60 inner-loop profile; no claim is made from them
//! (P9 honest-claims rule).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_diag::Diagnostic;
use hbr_exec::{EnvPolicy, RecordingDriver, ToolDriver, ToolRequest, ToolResponse};

/// A `ToolDriver` stub that answers every request with a fixed response; the
/// recording bench measures the NDJSON emission, not a real child.
struct StubDriver;

impl ToolDriver for StubDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        Ok(ToolResponse::plain(0, b"bench-out".to_vec(), Vec::new()))
    }
}

/// A representative raw environment: the whitelist inputs plus the junk a
/// real orchestrator would drop.
fn bench_env() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("PATH".to_owned(), "/usr/bin:/bin:/usr/local/bin".to_owned()),
        (
            "DEVELOPER_DIR".to_owned(),
            "/Applications/Xcode.app".to_owned(),
        ),
        ("HOME".to_owned(), "/home/agent".to_owned()),
        ("HBR_CACHE_DIR".to_owned(), "/cache".to_owned()),
        ("TERM".to_owned(), "dumb".to_owned()),
    ])
}

/// A representative tool request.
fn bench_request() -> ToolRequest {
    ToolRequest {
        argv: vec![
            "swiftc".to_owned(),
            "-module-name".to_owned(),
            "app".to_owned(),
            "-c".to_owned(),
            "@repo/src/app.swift".to_owned(),
        ],
        env: BTreeMap::from([("LANG".to_owned(), "C".to_owned())]),
        cwd: PathBuf::from("@repo"),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "compile".to_owned(),
    }
}

fn bench_envpolicy_scrub(c: &mut Criterion) {
    let tmp = PathBuf::from("/cache/tmp/build-1");
    let env = bench_env();
    c.bench_function("envpolicy_scrub", |b| {
        b.iter(|| {
            let policy = EnvPolicy::from_env(black_box(&env), black_box(&tmp));
            let scrubbed = policy.scrub();
            black_box(scrubbed);
        });
    });
}

fn bench_recording_driver_ndjson(c: &mut Criterion) {
    let driver = RecordingDriver::new(Arc::new(StubDriver) as Arc<dyn ToolDriver>);
    let request = bench_request();
    c.bench_function("recording_driver_ndjson", |b| {
        b.iter(|| {
            driver
                .run(black_box(&request))
                .expect("the stub never fails");
            black_box(driver.log_bytes());
        });
    });
}

criterion_group!(
    name = exec;
    config = Criterion::default().sample_size(10);
    targets = bench_envpolicy_scrub, bench_recording_driver_ndjson
);
criterion_main!(exec);
