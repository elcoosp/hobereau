//! HM-01 renderer benchmarks (criterion, `sample_size(10)` per §10).

use std::hint::black_box;
use std::str::FromStr;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_diag::{Code, Diagnostic};

fn fixture() -> Diagnostic {
    Diagnostic::new(
        Code::from_str("HBR-0002").unwrap(),
        "diagnostic code is invalid: HBR-0023",
        "use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml",
    )
    .with_context("detail", "HBR-0023 is outside the registered range")
    .with_context("origin", "hbr-diag")
    .with_context("phase", "load")
}

fn bench_render(c: &mut Criterion) {
    let mut group = c.benchmark_group("diag_render");
    group.sample_size(10);
    let diag = fixture();

    group.bench_function("human", |b| {
        b.iter(|| hbr_diag::render_human(black_box(&diag)));
    });
    group.bench_function("json", |b| {
        b.iter(|| hbr_diag::render_json(black_box(&diag)));
    });

    group.finish();
}

criterion_group!(benches, bench_render);
criterion_main!(benches);
