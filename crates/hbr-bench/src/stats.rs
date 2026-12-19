//! Median-of-N with MAD (HM-65 scope): the hardware-run noise policy.
//! Hardware numbers are medians of N runs; the MAD (median absolute
//! deviation) rides the ledger row so a reader can see the spread, and
//! a re-run policy compares MADs before trusting a delta.

/// The median of the samples.
///
/// # Panics
///
/// Panics if a sample is NaN — bench samples are finite by contract
/// (the ledger rejects non-finite values).
///
/// # Errors
///
/// None: returns `None` only for an empty slice.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("no NaN in bench samples"));
    let mid = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    } else {
        sorted[mid]
    })
}

/// The median and the median absolute deviation of the samples — the
/// hardware-run aggregation (scope: "median-of-N with MAD for hardware
/// runs").
///
/// # Panics
///
/// Panics if a sample is NaN — bench samples are finite by contract.
///
/// # Errors
///
/// None: returns `None` only for an empty slice.
#[must_use]
pub fn median_mad(values: &[f64]) -> Option<(f64, f64)> {
    let med = median(values)?;
    let deviations: Vec<f64> = values.iter().map(|v| (v - med).abs()).collect();
    let mad = median(&deviations)?;
    Some((med, mad))
}

#[cfg(test)]
mod tests {
    use super::{median, median_mad};

    #[test]
    fn odd_count_takes_the_middle() {
        assert!((median(&[3.0, 1.0, 2.0]).expect("samples") - 2.0).abs() < 1e-12);
    }

    #[test]
    fn even_count_averages_the_middle_pair() {
        assert!((median(&[1.0, 2.0, 3.0, 4.0]).expect("samples") - 2.5).abs() < 1e-12);
    }

    #[test]
    fn empty_slice_is_none() {
        assert!(median(&[]).is_none());
        assert!(median_mad(&[]).is_none());
    }
}
