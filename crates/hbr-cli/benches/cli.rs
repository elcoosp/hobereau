//! HM-12 CLI benchmarks (criterion, `sample_size(10)` per §10): the
//! §5.4-free plan-dump path over a materialized target (the wiring the
//! binary does per invocation).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cli::pipeline::Pipeline;
use hbr_link::BackendConfig;
use hbr_toolchain::ToolDriver;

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

criterion_group!(benches, bench_plan_wiring);
criterion_main!(benches);
