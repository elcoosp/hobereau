//! The CLI-startup measurement (HM-121 A4): "CLI startup to first
//! output meets the recorded budget."
//!
//! The measurement is a real process spawn through an injected probe —
//! the production [`RealProbe`] forks/execs the command and measures
//! the wall time from the spawn to the first byte of its standard
//! output (no process spawns outside the seam, HM-07 A1: the probe is
//! the seam); the test lane scripts [`ScriptedProbe`] (the `FakeDriver`
//! convention). `measure_startup` folds N samples into the median/MAD
//! aggregation ([`crate::stats`]), [`startup_row`] shapes the hardware
//! ledger row (claim [`STARTUP_CLAIM`], metric `wall_ns`, the full
//! machine-stamp set required by HM-65 A3) and the delivered
//! `bench/slo.toml` budgets it — so "meets the recorded budget" is the
//! ordinary SLO evaluation, never a special case.

use crate::error::{BenchError, BenchResult};
use crate::ledger::{LedgerRow, Metric};
use crate::stamp::MachineStamp;
use crate::stats;

/// The ledger claim the CLI-startup row is recorded under (the
/// `bench/slo.toml` budget cites it).
pub const STARTUP_CLAIM: &str = "cli-startup-first-output-wall-ns";

/// The ledger claim the CLI binary-size row is recorded under (the
/// other A4-adjacent scope noun: binary size).
pub const BINARY_SIZE_CLAIM: &str = "cli-binary-size-bytes";

/// The recording script the rows cite (repo-relative; the example
/// carries both real measurement modes).
pub const RECORDING_SCRIPT: &str = "crates/hbr-bench/examples/perf_hw_gates.rs";

/// The spawn probe: runs one command and measures to its first output
/// byte. The seam every startup sample goes through — real syscalls in
/// production, scripted durations at the test lane.
pub trait StartupProbe {
    /// Spawns `argv` and returns the wall nanoseconds from the spawn to
    /// the first byte of the child's stdout (`None` when the child
    /// produced no output). Never blocks longer than one child run.
    ///
    /// # Errors
    ///
    /// [`BenchError::RunnerUnavailable`] when the child cannot spawn.
    fn first_output_ns(&mut self, argv: &[String]) -> BenchResult<Option<u64>>;
}

/// The production probe: the real spawn rides the sanctioned
/// `hbr-exec` seam (`RealDriver::run_first_output` — the one sanctioned
/// spawn site, HM-07 A1), measuring to the first stdout byte.
#[derive(Default)]
pub struct RealProbe {
    driver: hbr_exec::RealDriver,
    runs: usize,
}

impl RealProbe {
    /// A fresh probe.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many children the probe has spawned so far.
    #[must_use]
    pub fn runs(&self) -> usize {
        self.runs
    }
}

impl StartupProbe for RealProbe {
    fn first_output_ns(&mut self, argv: &[String]) -> BenchResult<Option<u64>> {
        let program = argv
            .first()
            .cloned()
            .unwrap_or_else(|| "(empty argv)".to_owned());
        let request = hbr_exec::ToolRequest {
            argv: argv.to_vec(),
            env: std::collections::BTreeMap::new(),
            cwd: std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
            stdin: None,
            timeout: None,
            limits: hbr_exec::Limits::default(),
            tag: "bench-startup-probe".to_owned(),
        };
        self.runs += 1;
        let observed = self
            .driver
            .run_first_output(&request)
            .map_err(|diagnostic| BenchError::RunnerUnavailable {
                tool: program,
                detail: diagnostic.message().to_owned(),
            })?;
        if observed.produced_output {
            Ok(Some(observed.first_output_ns))
        } else {
            // EOF without a byte: the child exited silently — an honest
            // `None`, never a fabricated duration.
            Ok(None)
        }
    }
}

/// The scripted probe (the test lane's FakeDriver): returns the
/// scripted durations in order, one per invocation.
#[derive(Debug)]
pub struct ScriptedProbe {
    samples: Vec<Option<u64>>,
    cursor: usize,
}

impl ScriptedProbe {
    /// A probe scripted with the given per-run durations (`None` = the
    /// child produced no output).
    #[must_use]
    pub fn new(samples: Vec<Option<u64>>) -> Self {
        Self { samples, cursor: 0 }
    }
}

impl StartupProbe for ScriptedProbe {
    fn first_output_ns(&mut self, _argv: &[String]) -> BenchResult<Option<u64>> {
        let sample = self.samples.get(self.cursor).copied().flatten();
        self.cursor += 1;
        Ok(sample)
    }
}

/// One recorded startup measurement: the median and MAD over the
/// samples (the hardware-run aggregation) and the sample count.
#[derive(Debug, Clone, PartialEq)]
pub struct StartupSample {
    /// The median wall nanoseconds to first output.
    pub median_ns: f64,
    /// The median absolute deviation of the samples.
    pub mad_ns: f64,
    /// The sample count (the noise policy's raw material).
    pub samples: usize,
}

/// Measures `runs` startup samples through the probe and aggregates
/// them median/MAD.
///
/// # Errors
///
/// [`BenchError::RunnerUnavailable`] when a child cannot spawn,
/// [`BenchError::LedgerInvalid`] when fewer than one sample produced
/// output (a startup measurement with no output is no measurement).
pub fn measure_startup(
    probe: &mut impl StartupProbe,
    argv: &[String],
    runs: usize,
) -> BenchResult<StartupSample> {
    if runs == 0 {
        return Err(BenchError::RunnerUnavailable {
            tool: argv
                .first()
                .cloned()
                .unwrap_or_else(|| "(empty argv)".to_owned()),
            detail: "the startup measurement needs at least one run".to_owned(),
        });
    }
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let Some(ns) = probe.first_output_ns(argv)? else {
            // A silent child contributes no sample; the recording is
            // honest about how many usable runs it got.
            continue;
        };
        samples.push(f64::from(u32::try_from(ns).unwrap_or(u32::MAX)));
    }
    let Some((median_ns, mad_ns)) = stats::median_mad(&samples) else {
        return Err(BenchError::RunnerUnavailable {
            tool: argv
                .first()
                .cloned()
                .unwrap_or_else(|| "(empty argv)".to_owned()),
            detail: "no run produced output; nothing was measured".to_owned(),
        });
    };
    Ok(StartupSample {
        median_ns,
        mad_ns,
        samples: samples.len(),
    })
}

/// Shapes the startup measurement into a hardware ledger row (HM-65
/// A3's stamp contract: hardware rows carry the full stamp set).
#[must_use]
pub fn startup_row(sample: &StartupSample, stamps: MachineStamp, source: &str) -> LedgerRow {
    LedgerRow {
        schema: crate::ledger::LEDGER_SCHEMA.to_owned(),
        claim: STARTUP_CLAIM.to_owned(),
        app: "hobereau".to_owned(),
        scenario: "startup-first-output".to_owned(),
        metric: Metric::WallNs,
        value: sample.median_ns,
        mad: Some(sample.mad_ns),
        samples: Some(sample.samples),
        hardware: true,
        stamps: Some(stamps),
        script: RECORDING_SCRIPT.to_owned(),
        source: source.to_owned(),
        commit: None,
    }
}

/// Shapes the CLI binary size into a hardware ledger row (the scope's
/// "binary size" budget noun; one deterministic byte count, so the row
/// carries a single sample). The u32 conversion is the house precedent
/// (HM-65's delta-permille): a binary past 4 GiB records the ceiling,
/// which a byte budget then flags.
#[must_use]
pub fn binary_size_row(bytes: u64, stamps: MachineStamp, source: &str) -> LedgerRow {
    LedgerRow {
        schema: crate::ledger::LEDGER_SCHEMA.to_owned(),
        claim: BINARY_SIZE_CLAIM.to_owned(),
        app: "hobereau".to_owned(),
        scenario: "binary-size".to_owned(),
        metric: Metric::Bytes,
        value: f64::from(u32::try_from(bytes).unwrap_or(u32::MAX)),
        mad: None,
        samples: Some(1),
        hardware: true,
        stamps: Some(stamps),
        script: RECORDING_SCRIPT.to_owned(),
        source: source.to_owned(),
        commit: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BINARY_SIZE_CLAIM, RealProbe, STARTUP_CLAIM, ScriptedProbe, StartupProbe, binary_size_row,
        measure_startup, startup_row,
    };
    use crate::error::BenchError;
    use crate::ledger::{self, Metric};
    use crate::stamp::MachineStamp;

    fn stamps() -> MachineStamp {
        MachineStamp {
            machine: "x86_64 (agent sandbox)".to_owned(),
            os: "Linux".to_owned(),
            xcode: "none".to_owned(),
            toolchain: "rustc 1.99.1".to_owned(),
        }
    }

    #[test]
    fn the_scripted_probe_replays_its_samples_in_order() {
        let mut probe = ScriptedProbe::new(vec![Some(10), None, Some(30)]);
        assert_eq!(
            probe.first_output_ns(&["x".to_owned()]).expect("runs"),
            Some(10)
        );
        assert_eq!(
            probe.first_output_ns(&["x".to_owned()]).expect("runs"),
            None
        );
        assert_eq!(
            probe.first_output_ns(&["x".to_owned()]).expect("runs"),
            Some(30)
        );
    }

    #[test]
    fn measure_startup_folds_the_median_and_mad() {
        let mut probe = ScriptedProbe::new(vec![
            Some(8_400),
            Some(9_100),
            Some(8_600),
            Some(8_900),
            Some(8_500),
        ]);
        let sample = measure_startup(&mut probe, &["hobereau".to_owned()], 5).expect("measures");
        assert_eq!(sample.samples, 5);
        assert!((sample.median_ns - 8_600.0).abs() < 1e-9);
        assert!(sample.mad_ns > 0.0);
    }

    #[test]
    fn measure_startup_is_honest_about_silent_runs() {
        let mut probe = ScriptedProbe::new(vec![None, None, Some(7_000)]);
        let sample = measure_startup(&mut probe, &["hobereau".to_owned()], 3).expect("measures");
        assert_eq!(sample.samples, 1);
        let mut silent = ScriptedProbe::new(vec![None, None]);
        let error = measure_startup(&mut silent, &["hobereau".to_owned()], 2).expect_err("silent");
        assert!(
            matches!(error, BenchError::RunnerUnavailable { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn the_startup_row_validates_and_carries_the_claim() {
        let sample = super::StartupSample {
            median_ns: 8_600.0,
            mad_ns: 250.0,
            samples: 5,
        };
        let row = startup_row(&sample, stamps(), "test");
        ledger::validate_row(&row).expect("validates");
        assert_eq!(row.claim, STARTUP_CLAIM);
        assert_eq!(row.metric, Metric::WallNs);
        assert!(row.hardware);
        assert_eq!(row.samples, Some(5));
    }

    #[test]
    fn the_binary_size_row_is_a_single_bytes_sample() {
        let row = binary_size_row(24_119_808, stamps(), "test");
        ledger::validate_row(&row).expect("validates");
        assert_eq!(row.claim, BINARY_SIZE_CLAIM);
        assert_eq!(row.metric, Metric::Bytes);
        assert_eq!(row.value, 24_119_808.0);
        assert_eq!(row.samples, Some(1));
    }

    #[test]
    fn the_real_probe_spawns_and_measures() {
        let mut probe = RealProbe::new();
        let ns = probe
            .first_output_ns(&[
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "printf ok".to_owned(),
            ])
            .expect("spawns")
            .expect("outputs");
        assert!(ns > 0);
        assert_eq!(probe.runs(), 1);
        let missing = probe
            .first_output_ns(&["/nonexistent-binary-hm121".to_owned()])
            .expect_err("missing binary");
        assert!(
            matches!(missing, BenchError::RunnerUnavailable { .. }),
            "{missing:?}"
        );
    }
}
