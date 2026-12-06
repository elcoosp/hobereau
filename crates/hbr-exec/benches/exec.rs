//! hbr-exec benchmarks (criterion, `sample_size(10)` per the testing-tiers
//! convention): the deterministic `RecordingDriver` render and the
//! `EnvPolicy`/request construction cost of the spawn seam. No process
//! spawns — the scripted fake runs inline, so the bench is stable on CI.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_exec::{EnvPolicy, RecordingDriver, ToolDriver, ToolRequest, ToolResponse};

/// A fake inner driver with a fixed response (no spawns, no I/O).
struct Scripted;
impl ToolDriver for Scripted {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        Ok(ToolResponse {
            exit: 0,
            stdout: b"compiled\n".to_vec(),
            ..Default::default()
        })
    }
}

fn policy() -> EnvPolicy {
    EnvPolicy::builder()
        .path_entries(["/toolchain/usr/bin", "/usr/bin", "/bin"])
        .developer_dir("/Applications/Xcode.app")
        .tmp_dir(Path::new("/cache/hobereau/tmp/build-0"))
        .build()
}

/// The `RecordingDriver`'s per-invocation cost: the NDJSON record render is
/// the artifact behind `--print-commands` and the HM-40 oracles.
fn bench_recording_render(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("recording_render");
    group.sample_size(10);
    group.bench_function("record_10_invocations", |bencher| {
        bencher.iter(|| {
            let root = PathBuf::from("/repo");
            let driver = RecordingDriver::new(Arc::new(Scripted), root.clone());
            for tag in ["compile", "link", "probe", "bundle", "sign", "verify"] {
                let request = ToolRequest {
                    argv: vec!["clang".to_owned(), "-c".to_owned(), format!("{tag}.c")],
                    env: policy().env().clone(),
                    cwd: root.join("src"),
                    tag: tag.to_owned(),
                    ..Default::default()
                };
                let _ = driver
                    .run(black_box(&request))
                    .expect("Scripted never fails");
            }
            black_box(driver.render())
        });
    });
    group.finish();
}

/// The whitelist construction cost: every spawn pays one builder pass.
fn bench_env_policy_build(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("env_policy_build");
    group.sample_size(10);
    group.bench_function("builder_to_whitelist", |bencher| {
        bencher.iter(|| black_box(policy()));
    });
    group.finish();
}

/// The request construction cost: the seam's hot path per invocation.
fn bench_tool_request_build(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("tool_request_build");
    group.sample_size(10);
    group.bench_function("new_with_env", |bencher| {
        let env = policy().env().clone();
        bencher.iter(|| ToolRequest {
            argv: vec![
                "swiftc".to_owned(),
                "-module-name".to_owned(),
                "app".to_owned(),
            ],
            env: env.clone(),
            cwd: PathBuf::from("/repo/src"),
            tag: "compile".to_owned(),
            ..Default::default()
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_recording_render,
    bench_env_policy_build,
    bench_tool_request_build,
);
criterion_main!(benches);
