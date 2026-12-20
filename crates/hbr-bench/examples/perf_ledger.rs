//! HM-65 demo: the claims machinery end to end. The demo records real
//! ledger rows from synthetic samples, writes and validates a CLAIMS
//! file (pass), injects an unbacked claim (the typed `HBR-2702`
//! refusal), runs the instruction-count gate over synthetic counts
//! (pass and regress), and prints the scenario matrix. No measurement
//! tool is consulted — every seam is the real ledger/claims/gate engine
//! on Linux.
//!
//! Run: `cargo run -p hbr-bench --example perf_ledger`

use std::path::PathBuf;

use hbr_bench::BenchResult;
use hbr_bench::claims;
use hbr_bench::instruction::{self, Baseline, HotPath};
use hbr_bench::ledger::{self, LedgerRow, Metric};
use hbr_bench::scenario;
use hbr_bench::stamp::MachineStamp;
use hbr_bench::stats::median_mad;

/// A scratch dir for the demo (fresh per run).
fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-bench-perf-ledger-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("docs")).expect("docs dir");
    std::fs::create_dir_all(dir.join("bench")).expect("bench dir");
    dir
}

/// Records one stamped hardware row from five synthetic samples (the
/// median-of-N with MAD policy; the stamps are what A3 requires).
fn record_row(root: &std::path::Path, claim: &str, samples: &[f64]) {
    let (median, mad) = median_mad(samples).expect("samples");
    let stamps = MachineStamp {
        machine: "arm64".to_owned(),
        os: "Darwin".to_owned(),
        xcode: "Xcode 16.2".to_owned(),
        toolchain: "rustc 1.99.1".to_owned(),
    };
    let row = LedgerRow {
        schema: ledger::LEDGER_SCHEMA.to_owned(),
        claim: claim.to_owned(),
        app: "hello-macos".to_owned(),
        scenario: "clean".to_owned(),
        metric: Metric::WallMs,
        value: median,
        mad: Some(mad),
        samples: Some(samples.len()),
        hardware: true,
        stamps: Some(stamps),
        script: "tools/bench/scenarios/clean.sh".to_owned(),
        source: "example".to_owned(),
        commit: None,
    };
    ledger::append_row(&root.join(ledger::DEFAULT_LEDGER), &row).expect("row records");
}

fn main() -> BenchResult<()> {
    let root = scratch();
    println!("hbr-bench HM-65 demo — every number has a script and a ledger row\n");

    // 1. Record two real ledger rows (stamped hardware rows).
    record_row(&root, "clean-build", &[118.0, 121.0, 119.0, 122.0, 120.0]);
    record_row(&root, "no-op-build", &[2.1, 2.3, 2.2, 2.4, 2.2]);
    println!("recorded 2 stamped hardware rows in bench/ledger.jsonl");

    // 2. Write a CLAIMS file citing both (the script paths exist here).
    std::fs::write(root.join("tools-bench-stub"), b"placeholder\n").ok();
    let claims_text = format!(
        "# CLAIMS\n\n{header}\n|---|---|---|---|\n\
         | clean build | 120.0 ms | tools-bench-stub | clean-build |\n\
         | no-op build | 2.2 ms | tools-bench-stub | no-op-build |\n",
        header = claims::CLAIMS_HEADER,
    );
    std::fs::write(root.join(claims::DEFAULT_CLAIMS), &claims_text).expect("CLAIMS written");
    let report = claims::validate_claims(&root)?;
    println!(
        "claims validated: {} rows, {} ledger rows matched",
        report.claims, report.ledger_rows_matched
    );

    // 3. An unbacked claim fails the check (A1: the docs check fails).
    std::fs::write(
        root.join(claims::DEFAULT_CLAIMS),
        format!("{claims_text}| ghost claim | 1.0x | tools-bench-stub | ghost-row |\n"),
    )
    .expect("CLAIMS extended");
    let error = claims::validate_claims(&root).expect_err("ghost claim");
    println!(
        "unbacked claim -> {}",
        hbr_diag::render_human(&error.diagnostic())
    );

    // 4. The instruction gate over synthetic counts: within threshold
    //    passes, a 50% pack-put regression fails (A2).
    let mut baseline = Baseline::new("rustc 1.99.1");
    for path in HotPath::ALL {
        baseline.insert(path, 1_000_000);
    }
    let mut within = |_: &HotPath| BenchResult::Ok(1_050_000_u64);
    let report = instruction::run_gate(&baseline, 10.0, &mut within)?;
    println!("gate (all +5%): pass = {}", report.pass());
    let mut regress = |path: &HotPath| {
        BenchResult::Ok(if *path == HotPath::PackPut {
            1_500_000_u64
        } else {
            1_000_000_u64
        })
    };
    let report = instruction::run_gate(&baseline, 10.0, &mut regress)?;
    for row in &report.rows {
        if row.verdict == instruction::Verdict::Regressed {
            println!(
                "regressed -> {}",
                hbr_diag::render_human(&row.error().diagnostic())
            );
        }
    }
    println!("gate (pack-put +50%): pass = {}", report.pass());

    // 5. The scenario matrix over this checkout (the repo root is two
    //    levels up from this crate's manifest dir).
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let matrix = scenario::validate_matrix(&repo_root).map_or_else(
        |error| format!("matrix: {error}"),
        |report| {
            format!(
                "matrix: {} scenarios x {} apps = {} combos, {} scripted",
                report.scenarios, report.apps, report.combos, report.scripts_present
            )
        },
    );
    println!("{matrix}");

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
