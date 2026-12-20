//! HM-30 CLI benchmarks (criterion, `sample_size(10)` per the repo
//! convention): the tool-free plan-dump wiring and the no-change rebuild
//! fast path (A2) over a materialized fixture.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cli::pipeline::Pipeline;
use hbr_compile::SwiftIncremental;
use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;
use hbr_link::BackendConfig;

/// A pipeline over a scratch root with the no-op driver: `plan` invokes no
/// tools, so the bench measures the manifest/package loading, source
/// materialization and the graph construction.
fn bench_pipeline(label: &str) -> (PathBuf, Pipeline) {
    let root = std::env::temp_dir().join(format!("hbr-cli-bench-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("bench root");
    let package = r#"// swift-tools-version:5.9
import PackageDescription
let package = Package(
    name: "BenchApp",
    platforms: [.macOS(.v13)],
    targets: [.executableTarget(name: "BenchApp")]
)
"#;
    std::fs::write(root.join("Package.swift"), package).expect("Package.swift");
    for index in 0..32 {
        let source = root.join(format!("Sources/BenchApp/File{index}.swift"));
        std::fs::create_dir_all(source.parent().expect("source dir")).expect("dir");
        std::fs::write(&source, format!("// file {index}\n")).expect("source");
    }
    let developer_dir = root.join("fake-dev/Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&developer_dir).expect("dev dir");
    std::fs::write(developer_dir.join("swiftc"), b"fake").expect("tool");
    std::fs::write(developer_dir.join("clang"), b"fake").expect("tool");
    std::fs::write(developer_dir.join("ld"), b"fake").expect("tool");
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            root.join("fake-dev").display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ]);
    let pipeline = Pipeline {
        root: root.clone(),
        driver: Arc::new(NoopDriver) as Arc<dyn ToolDriver>,
        env,
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    };
    (root, pipeline)
}

/// A driver that rejects everything: `plan` must never invoke a tool, so
/// any invocation fails the bench loudly.
struct NoopDriver;

impl ToolDriver for NoopDriver {
    fn run(
        &self,
        req: &hbr_toolchain::ToolRequest,
    ) -> Result<hbr_toolchain::ToolResponse, hbr_diag::Diagnostic> {
        Err(hbr_diag::Diagnostic::new(
            hbr_diag::Code::new(902),
            format!("plan invoked a tool: {}", req.argv.join(" ")),
            "plan --dry-run must not invoke tools",
        ))
    }
}

fn bench_plan_wiring(c: &mut Criterion) {
    let (root, pipeline) = bench_pipeline("plan");
    c.bench_function("plan_wiring_32_sources", |b| {
        b.iter(|| {
            let value = hbr_cli::pipeline::plan(black_box(&pipeline)).expect("plan");
            assert_ne!(
                value["plan"].as_str().expect("plan JSON"),
                "",
                "the plan dump is non-empty"
            );
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

/// The rebuild bench: one warm build through the fake tools, then the
/// timed no-change rebuild — cache lookups, digest checks, state write
/// and the bundle replay, with zero tool invocations (A2's fast path).
fn bench_no_change_rebuild(c: &mut Criterion) {
    let (root, pipeline, fake, warm_count) = rebuild_bench_setup();
    c.bench_function("no_change_rebuild_one_module", |b| {
        b.iter(|| {
            let value = hbr_cli::pipeline::build(black_box(&pipeline)).expect("rebuild");
            assert_eq!(
                value["targets"][0]["bundle_cache"].as_str().expect("cache"),
                "hit",
                "the rebuild replays the bundle"
            );
            assert_eq!(
                fake.invocations().len(),
                warm_count,
                "the rebuild invokes zero tools (A2)"
            );
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

/// The rebuild bench fixture: one one-file module, a fake developer dir
/// and the scripted fake tools (the same shape the T2 tests use). Returns
/// the warm build's invocation count — the rebuild must not add one.
fn rebuild_bench_setup() -> (PathBuf, Pipeline, Arc<FakeDriver>, usize) {
    let root = std::env::temp_dir().join(format!("hbr-cli-bench-rebuild-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("bench root");
    let package = r#"// swift-tools-version:5.9
import PackageDescription
let package = Package(
    name: "BenchApp",
    platforms: [.macOS(.v13)],
    targets: [.executableTarget(name: "BenchApp")]
)
"#;
    std::fs::write(root.join("Package.swift"), package).expect("Package.swift");
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"BenchApp\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.bench\"\n\n[build]\njobs = 2\n",
    )
    .expect("hobereau.toml");
    let source = root.join("Sources/BenchApp/main.swift");
    std::fs::create_dir_all(source.parent().expect("source dir")).expect("dir");
    std::fs::write(&source, "// one module\n").expect("source");

    let developer_dir = root.join("fake-dev");
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("dev dir");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(usr_bin.join(tool), b"fake").expect("tool");
    }
    let ld = usr_bin.join("ld");
    let object = hbr_fixtures::macho_object(b"BenchApp compile product").expect("fixture fits");
    let binary = hbr_fixtures::macho_object(b"BenchApp linked binary").expect("fixture fits");
    let ld_pattern = ld.display().to_string();
    let fake = Arc::new(FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &["swiftc", "-module-name"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/BenchApp/Sources/BenchApp/main.o", object)
        .creates("build/BenchApp/BenchApp.swiftmodule", b"interface".to_vec()),
        hbr_fixtures::ScriptStep::new(
            &[ld_pattern.as_str(), "-o"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/BenchApp", binary),
    ]));

    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ]);
    let pipeline = Pipeline {
        root: root.clone(),
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
        env,
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    };
    let first = hbr_cli::pipeline::build(&pipeline).expect("the warm build");
    assert_eq!(first["targets"][0]["bundle_cache"], "miss");
    let warm_count = fake.invocations().len();
    (root, pipeline, fake, warm_count)
}

criterion_group!(
    benches,
    bench_plan_wiring,
    bench_no_change_rebuild,
    bench_verify_cross_root,
);
criterion_main!(benches);

/// The R0 verify bench (HM-31): one full `verify` over a one-module
/// fixture — the root build (warm) plus the mirror checkout's cold build
/// (every compile and link re-runs) and the digest comparison. No budget
/// is named by HM-31; the bench records the cross-root cost the A1 pin
/// pays per verify.
fn bench_verify_cross_root(c: &mut Criterion) {
    let (root, pipeline, _fake, _warm_count) = rebuild_bench_setup();
    c.bench_function("verify_cross_root_one_module", |b| {
        b.iter(|| {
            let value = hbr_cli::verify::verify(black_box(&pipeline)).expect("verify");
            assert_eq!(
                value["reproducible"], true,
                "the fake tools are deterministic: {value}"
            );
            assert_eq!(
                value["differing"].as_array().map(Vec::len),
                Some(0),
                "no target differs"
            );
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}
