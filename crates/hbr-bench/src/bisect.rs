//! The ledger-series bisect (HM-121 A2): "xtask bench bisect
//! identifies the first commit crossing a budget on a recorded series
//! (replay test)."
//!
//! A recorded series is the ledger rows of one claim that carry commit
//! ids, in file order (the ledger is append-only, so file order is the
//! recorded order). The bisect assumes the crossing property is
//! monotone — once a commit's value exceeds the ceiling
//! (`budget * (1 + tolerance_pct / 100)`), later commits stay above it —
//! which is what makes the O(log n) binary search sound. The assumption
//! is never trusted: every bisect result is cross-checked against the
//! linear scan, and a disagreement (a non-monotone series) is a typed
//! refusal (`HBR-2713`), never a guessed commit.

use crate::error::{BenchError, BenchResult};

/// One recorded point of a ledger series: the commit the row was
/// recorded at and the measured value.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesPoint {
    /// The commit id (the ledger row's `commit` field).
    pub commit: String,
    /// The measured value (the ledger row's `value`).
    pub value: f64,
}

/// The ceiling a recorded value crosses: `budget * (1 + tolerance_pct /
/// 100)` (A1's tolerance contract, shared with the SLO gate).
#[must_use]
pub fn ceiling(budget: f64, tolerance_pct: f64) -> f64 {
    budget * (1.0 + tolerance_pct / 100.0)
}

/// The linear verifier: the first index whose value exceeds the
/// ceiling, scanning in recorded order. This is the ground truth the
/// bisect is checked against.
#[must_use]
pub fn linear_first_crossing(series: &[SeriesPoint], ceiling: f64) -> Option<usize> {
    series.iter().position(|point| point.value > ceiling)
}

/// The bisect: the first commit crossing the ceiling on the recorded
/// series, found by binary search and verified against the linear
/// scan (A2's replay contract). `claim` names the ledger claim the
/// series was recorded for (it rides the typed refusals).
///
/// # Errors
///
/// [`BenchError::BisectSeriesInvalid`] when the series carries fewer
/// than two points, duplicate commit ids, non-finite values — or when
/// the bisect disagrees with the linear verifier (a non-monotone
/// series has no well-defined bisect).
pub fn bisect_first_crossing(
    claim: &str,
    series: &[SeriesPoint],
    ceiling: f64,
) -> BenchResult<Option<usize>> {
    if series.len() < 2 {
        return Err(series_invalid(
            claim,
            "the series has fewer than two points",
        ));
    }
    let mut commits = Vec::with_capacity(series.len());
    for (index, point) in series.iter().enumerate() {
        if !point.value.is_finite() {
            return Err(series_invalid(
                claim,
                &format!("point {index} is non-finite"),
            ));
        }
        if commits.contains(&point.commit) {
            return Err(series_invalid(
                claim,
                &format!("commit {:?} is recorded twice", point.commit),
            ));
        }
        commits.push(point.commit.clone());
    }
    // Binary search over the recorded order: `lo` is verified in-ceiling,
    // `hi` is the first candidate that could cross.
    let crosses = |index: usize| series[index].value > ceiling;
    if !crosses(series.len() - 1) {
        // The last point is in-ceiling: on a monotone series nothing
        // crosses, and the linear verifier agrees.
        return Ok(None);
    }
    let mut lo = 0;
    let mut hi = series.len() - 1;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if crosses(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let found = lo;
    // The replay verification: the bisect must agree with the linear
    // scan exactly, the predecessor must be in-ceiling, and every point
    // after the crossing stays above it (the monotone assumption — a
    // series that dips back down has no well-defined bisect).
    let linear = linear_first_crossing(series, ceiling);
    if linear != Some(found) {
        return Err(series_invalid(
            claim,
            "the series is non-monotone: the bisect disagrees with the linear verifier",
        ));
    }
    if found > 0 && crosses(found - 1) {
        return Err(series_invalid(
            claim,
            "the bisect's predecessor already crosses: the series ordering is damaged",
        ));
    }
    if let Some(dip) = series[found..]
        .iter()
        .position(|point| point.value <= ceiling)
    {
        return Err(series_invalid(
            claim,
            &format!(
                "the series is non-monotone: commit {:?} is back inside the ceiling after the crossing at {:?}",
                series[found + dip].commit,
                series[found].commit
            ),
        ));
    }
    Ok(Some(found))
}

/// The typed [`BenchError::BisectSeriesInvalid`] with the claim the
/// series was recorded for (the refusal names the evidence, A.10).
fn series_invalid(claim: &str, detail: &str) -> BenchError {
    BenchError::BisectSeriesInvalid {
        claim: claim.to_owned(),
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{SeriesPoint, bisect_first_crossing, ceiling, linear_first_crossing};
    use crate::error::BenchError;

    fn series(values: &[(&str, f64)]) -> Vec<SeriesPoint> {
        values
            .iter()
            .map(|(commit, value)| SeriesPoint {
                commit: (*commit).to_owned(),
                value: *value,
            })
            .collect()
    }

    #[test]
    fn ceiling_applies_the_tolerance() {
        assert!((ceiling(100.0, 10.0) - 110.0).abs() < 1e-9);
        assert!((ceiling(200.0, 0.0) - 200.0).abs() < 1e-9);
    }

    #[test]
    fn the_linear_verifier_scans_in_order() {
        let recorded = series(&[("a", 1.0), ("b", 5.0), ("c", 2.0)]);
        assert_eq!(linear_first_crossing(&recorded, 3.0), Some(1));
        assert_eq!(linear_first_crossing(&recorded, 100.0), None);
    }

    #[test]
    fn the_bisect_agrees_with_the_verifier_on_a_monotone_series() {
        let recorded = series(&[("a", 1.0), ("b", 2.0), ("c", 3.0), ("d", 9.0), ("e", 12.0)]);
        let found = bisect_first_crossing("fixture-claim", &recorded, 4.0).expect("runs");
        assert_eq!(found, Some(3));
        assert_eq!(linear_first_crossing(&recorded, 4.0), found);
    }

    #[test]
    fn a_series_that_never_crosses_is_none() {
        let recorded = series(&[("a", 1.0), ("b", 2.0), ("c", 3.0)]);
        assert_eq!(
            bisect_first_crossing("fixture-claim", &recorded, 4.0).expect("runs"),
            None
        );
    }

    #[test]
    fn the_bisect_crossing_starts_at_the_first_point() {
        let recorded = series(&[("a", 50.0), ("b", 60.0), ("c", 70.0)]);
        assert_eq!(
            bisect_first_crossing("fixture-claim", &recorded, 40.0).expect("runs"),
            Some(0)
        );
    }

    #[test]
    fn a_non_monotone_series_refuses_typed() {
        let recorded = series(&[("a", 10.0), ("b", 50.0), ("c", 5.0), ("d", 60.0)]);
        let error =
            bisect_first_crossing("fixture-claim", &recorded, 40.0).expect_err("non-monotone");
        let BenchError::BisectSeriesInvalid { claim, detail } = error else {
            panic!("{error:?}");
        };
        assert_eq!(claim, "fixture-claim");
        assert!(detail.contains("non-monotone"), "{detail}");
    }

    #[test]
    fn duplicate_commits_and_short_series_refuse_typed() {
        let dup = series(&[("a", 1.0), ("a", 2.0), ("b", 50.0)]);
        let error = bisect_first_crossing("fixture-claim", &dup, 40.0).expect_err("duplicate");
        assert!(matches!(error, BenchError::BisectSeriesInvalid { .. }));
        let one = series(&[("a", 1.0)]);
        let error = bisect_first_crossing("fixture-claim", &one, 40.0).expect_err("short");
        assert!(matches!(error, BenchError::BisectSeriesInvalid { .. }));
    }
}
