//! The replay engine (HM-104 A4): "Replay mode reproduces recorded
//! timing proportionally." The budgets derive from the journal's
//! `ts_ms` stamps divided by the speed multiplier; the sleeper is
//! injected, so the T1 pins assert the exact budgets and the T2 pins
//! run real sleeps.

use std::time::Duration;

use hbr_events::{Entry, Event};

use crate::error::TuiError;

/// The per-entry sleep budgets: the recorded gap between consecutive
/// stamps divided by the speed. The first entry carries no budget (the
/// replay starts at its stamp).
///
/// # Errors
///
/// [`TuiError::SpeedInvalid`] when `speed` is zero, negative or not
/// finite (`HBR-2304`).
pub fn replay_delays(entries: &[Entry], speed: f64) -> Result<Vec<Duration>, TuiError> {
    if !speed.is_finite() || speed <= 0.0 {
        return Err(TuiError::SpeedInvalid {
            speed: format!("{speed}"),
        });
    }
    let mut delays = Vec::with_capacity(entries.len());
    let mut previous: Option<u64> = None;
    for entry in entries {
        match previous {
            None => delays.push(Duration::ZERO),
            Some(prev) => {
                // The gap enters the f64 domain through u32: a recorded
                // gap above u32::MAX ms (~50 days) saturates — such a
                // gap cannot occur inside one build, and saturating
                // keeps the budget finite instead of lossy.
                let gap_ms = entry.ts_ms.saturating_sub(prev);
                let gap = f64::from(u32::try_from(gap_ms).unwrap_or(u32::MAX));
                let seconds = (gap / speed) / 1000.0;
                delays.push(Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX));
            }
        }
        previous = Some(entry.ts_ms);
    }
    Ok(delays)
}

/// Replays a recorded journal: for every entry, sleeps its proportional
/// budget (through the injected `sleep`) and hands the event to
/// `on_entry` in recorded order. The injection keeps the pin testable
/// without real time while the CLI wires the real sleeper.
///
/// # Errors
///
/// [`TuiError::SpeedInvalid`] when the speed is invalid (`HBR-2304`).
pub fn replay_entries<S, F>(
    entries: &[Entry],
    speed: f64,
    sleep: &mut S,
    mut on_entry: F,
) -> Result<(), TuiError>
where
    S: FnMut(Duration),
    F: FnMut(&Event),
{
    let delays = replay_delays(entries, speed)?;
    for (entry, delay) in entries.iter().zip(delays) {
        sleep(delay);
        on_entry(&entry.event);
    }
    Ok(())
}
