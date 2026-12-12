//! The per-phase timing reducer (HM-60 A3: "Per-phase timing is emitted in
//! the journal and `build --timing` renders the breakdown."). The reducer
//! reads the REAL journal (`hbr_events::JournalReader::read_all`), walks
//! the `Event::Phase` entries in `ts_ms` order, and computes each phase's
//! duration as the delta from its `ts_ms` to the next phase's `ts_ms`
//! (or the build-end stamp when the phase is last). The breakdown is the
//! five documented phases (`scan`, `compile`, `link`, `bundle`, `sign`)
//! in pipeline order, with zero-duration phases still listed (a phase that
//! ran but did no work still carries its name — the milestone scope names
//! it).
//!
//! The reducer is a pure function over the journal entry stream: it never
//! touches wall-clock and never invents a phase the journal did not carry.
//! `build --timing` renders the breakdown as a human table on stderr and
//! attaches a `timing` object to the build JSON on stdout.

use std::collections::BTreeMap;

use hbr_events::{Entry, Event, JournalReader};

/// The phase duration, milliseconds. A phase that ran carries its
/// `dur_ms`; the reducer never produces a negative duration (the journal
/// is append-only and `ts_ms` is monotonic, but a defensive `saturating`
/// keeps the reducer total).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhaseDuration {
    /// The phase name (`scan`, `compile`, `link`, `bundle`, `sign`).
    pub phase: &'static str,
    /// The observed duration, milliseconds.
    pub dur_ms: u64,
}

/// The canonical pipeline phase order (HM-60 A3: "scan, compile, link,
/// bundle, sign"). Phases absent from the journal are omitted from the
/// breakdown; phases present but unordered are appended in journal order.
pub const PHASE_ORDER: &[&str] = &["scan", "compile", "link", "bundle", "sign"];

/// Computes the per-phase timing breakdown from a journal entry stream
/// (HM-60 A3). The reducer walks every [`Entry`], stamps the `build_start`
/// ts as the scan-phase start when the journal carries it, finds every
/// `Event::Phase` boundary, and measures each phase's duration to the
/// next boundary or the final entry's `ts_ms`.
///
/// The reducer is total: an empty stream yields an empty breakdown, and a
/// stream with one phase yields that phase at zero duration (no later
/// boundary to measure against).
#[must_use]
pub fn phase_breakdown(entries: &[Entry]) -> Vec<PhaseDuration> {
    if entries.is_empty() {
        return Vec::new();
    }
    // The phase-boundary timestamps in journal order. The first entry's
    // ts seeds the implicit `scan` start (the journal opens before the
    // scan, so the scan phase begins at the journal's first stamp).
    let mut boundaries: Vec<(String, u64)> = Vec::new();
    let first_ts = entries[0].ts_ms;
    let mut last_ts = first_ts;
    for entry in entries {
        last_ts = last_ts.max(entry.ts_ms);
        if let Event::Phase { phase } = &entry.event {
            boundaries.push((phase.clone(), entry.ts_ms));
        }
    }
    // Build the phase list: if no `scan` boundary emitted, the implicit
    // scan phase runs from the first ts to the first emitted boundary
    // (or to the last ts when no boundary emitted at all). When the
    // journal emits `scan` explicitly, it appears in `boundaries` and the
    // implicit seeding is a no-op.
    let scan_present = boundaries.iter().any(|(p, _)| p == "scan");
    if !scan_present {
        boundaries.insert(0, ("scan".to_owned(), first_ts));
    }
    // Sort by ts (stable, journal order); the journal is append-only so
    // this is a tiebreak safety net only.
    boundaries.sort_by_key(|(_, ts)| *ts);
    let mut out = Vec::with_capacity(boundaries.len());
    for (index, (phase, start)) in boundaries.iter().enumerate() {
        let end = boundaries.get(index + 1).map_or(last_ts, |(_, ts)| *ts);
        let dur_ms = end.saturating_sub(*start);
        out.push(PhaseDuration {
            phase: leak_phase_name(phase),
            dur_ms,
        });
    }
    order_phases(out)
}

/// Renders the breakdown as the human `build --timing` table (one row per
/// phase, milliseconds right-aligned, total on the last row). The table
/// goes to stderr (the human channel); the JSON object rides the one-final
/// JSON contract.
#[must_use]
pub fn render_breakdown(breakdown: &[PhaseDuration]) -> String {
    if breakdown.is_empty() {
        return String::new();
    }
    let mut lines = Vec::with_capacity(breakdown.len() + 2);
    lines.push("phase timing (ms):".to_owned());
    let total: u64 = breakdown.iter().map(|p| p.dur_ms).sum();
    for phase in breakdown {
        lines.push(format!("  {:<8} {:>8}", phase.phase, phase.dur_ms));
    }
    lines.push(format!("  {:<8} {:>8}", "total", total));
    lines.join("\n")
}

/// The JSON value of the breakdown (attached to the build result under the
/// `timing` key when `--timing` is set). The object is a sorted map of
/// phase → `dur_ms`, plus a `total_ms` field.
#[must_use]
pub fn breakdown_json(breakdown: &[PhaseDuration]) -> serde_json::Value {
    let mut map = BTreeMap::new();
    for phase in breakdown {
        map.insert(
            phase.phase.to_owned(),
            serde_json::Value::from(phase.dur_ms),
        );
    }
    let total: u64 = breakdown.iter().map(|p| p.dur_ms).sum();
    map.insert("total_ms".to_owned(), serde_json::Value::from(total));
    serde_json::Value::Object(serde_json::Map::from_iter(map))
}

/// Reads the journal at `path` and computes the breakdown (the convenience
/// entry point `build --timing` calls after the build).
///
/// # Errors
///
/// The [`hbr_events::EventsError`] from the journal read rides through.
pub fn read_breakdown(path: &std::path::Path) -> hbr_events::EventsResult<Vec<PhaseDuration>> {
    let entries = JournalReader::read_all(path)?;
    Ok(phase_breakdown(&entries))
}

/// Orders the phases by [`PHASE_ORDER`], appending unknown phases in
/// alphabetical order (a defensive total order — the journal carries only
/// the five documented phases today).
fn order_phases(phases: Vec<PhaseDuration>) -> Vec<PhaseDuration> {
    let mut known: Vec<PhaseDuration> = Vec::new();
    let mut unknown: Vec<PhaseDuration> = Vec::new();
    for phase in phases {
        if PHASE_ORDER.contains(&phase.phase) {
            known.push(phase);
        } else {
            unknown.push(phase);
        }
    }
    known.sort_by_key(|p| {
        PHASE_ORDER
            .iter()
            .position(|name| *name == p.phase)
            .unwrap_or(usize::MAX)
    });
    unknown.sort_by_key(|p| p.phase);
    known.extend(unknown);
    known
}

/// Leaks a phase name into a `'static` (the phase set is the five
/// documented names; an unknown name is leaked once per breakdown, which
/// is bounded by the journal's phase count — acceptable for a render
/// path).
fn leak_phase_name(name: &str) -> &'static str {
    match name {
        "scan" => "scan",
        "compile" => "compile",
        "link" => "link",
        "bundle" => "bundle",
        "sign" => "sign",
        other => Box::leak(other.to_owned().into_boxed_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_events::{BuildId, Event};

    fn entry(ts: u64, event: Event) -> Entry {
        Entry::at(ts, BuildId::parse("b").expect("valid"), event)
    }

    #[test]
    fn empty_stream_yields_empty_breakdown() {
        assert_eq!(phase_breakdown(&[]), Vec::<PhaseDuration>::new());
    }

    #[test]
    fn five_phases_measure_to_their_boundaries() {
        // scan@100, compile@200, link@250, bundle@260, sign@270, build_end@272
        let entries = vec![
            entry(
                100,
                Event::Phase {
                    phase: "scan".to_owned(),
                },
            ),
            entry(100, Event::BuildStart),
            entry(
                200,
                Event::Phase {
                    phase: "compile".to_owned(),
                },
            ),
            entry(
                250,
                Event::Phase {
                    phase: "link".to_owned(),
                },
            ),
            entry(
                260,
                Event::Phase {
                    phase: "bundle".to_owned(),
                },
            ),
            entry(
                270,
                Event::Phase {
                    phase: "sign".to_owned(),
                },
            ),
            entry(272, Event::BuildEnd { ok: true }),
        ];
        let breakdown = phase_breakdown(&entries);
        let names: Vec<&str> = breakdown.iter().map(|p| p.phase).collect();
        assert_eq!(names, ["scan", "compile", "link", "bundle", "sign"]);
        let dur: Vec<u64> = breakdown.iter().map(|p| p.dur_ms).collect();
        assert_eq!(dur, [100, 50, 10, 10, 2]);
    }

    #[test]
    fn implicit_scan_phase_seeds_from_first_ts() {
        // No explicit scan boundary: the scan runs from the first ts to
        // the first emitted boundary (compile).
        let entries = vec![
            entry(1000, Event::BuildStart),
            entry(
                1100,
                Event::Phase {
                    phase: "compile".to_owned(),
                },
            ),
            entry(1200, Event::BuildEnd { ok: true }),
        ];
        let breakdown = phase_breakdown(&entries);
        let names: Vec<&str> = breakdown.iter().map(|p| p.phase).collect();
        assert_eq!(names, ["scan", "compile"]);
        assert_eq!(breakdown[0].dur_ms, 100);
        assert_eq!(breakdown[1].dur_ms, 100);
    }

    #[test]
    fn phases_order_canonically() {
        let entries = vec![
            entry(
                10,
                Event::Phase {
                    phase: "sign".to_owned(),
                },
            ),
            entry(
                5,
                Event::Phase {
                    phase: "scan".to_owned(),
                },
            ),
            entry(
                8,
                Event::Phase {
                    phase: "link".to_owned(),
                },
            ),
            entry(
                7,
                Event::Phase {
                    phase: "compile".to_owned(),
                },
            ),
            entry(
                9,
                Event::Phase {
                    phase: "bundle".to_owned(),
                },
            ),
            entry(20, Event::BuildEnd { ok: true }),
        ];
        let breakdown = phase_breakdown(&entries);
        let names: Vec<&str> = breakdown.iter().map(|p| p.phase).collect();
        assert_eq!(names, ["scan", "compile", "link", "bundle", "sign"]);
    }

    #[test]
    fn render_lists_every_phase_and_total() {
        let breakdown = vec![
            PhaseDuration {
                phase: "scan",
                dur_ms: 5,
            },
            PhaseDuration {
                phase: "compile",
                dur_ms: 40,
            },
            PhaseDuration {
                phase: "link",
                dur_ms: 10,
            },
        ];
        let rendered = render_breakdown(&breakdown);
        assert!(rendered.contains("phase timing (ms):"));
        // every phase and the total appear, each carrying its duration on
        // its own line (the wide `{:<8} {:>8}` table the `--timing` CLI
        // renders — the integration pin `a3_render_breakdown_lists_every_
        // phase_and_total` in `tests/hm60_pins.rs` checks the same output
        // leniently; this pins the per-line structure).
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 5, "header + 3 phases + total");
        assert!(lines[1].contains("scan") && lines[1].contains('5'));
        assert!(lines[2].contains("compile") && lines[2].contains("40"));
        assert!(lines[3].contains("link") && lines[3].contains("10"));
        assert!(lines[4].contains("total") && lines[4].contains("55"));
    }

    #[test]
    fn breakdown_json_is_sorted_with_total() {
        let breakdown = vec![
            PhaseDuration {
                phase: "scan",
                dur_ms: 5,
            },
            PhaseDuration {
                phase: "compile",
                dur_ms: 40,
            },
        ];
        let json = breakdown_json(&breakdown);
        let obj = json.as_object().expect("object");
        assert_eq!(obj["scan"], serde_json::Value::from(5));
        assert_eq!(obj["compile"], serde_json::Value::from(40));
        assert_eq!(obj["total_ms"], serde_json::Value::from(45));
    }
}
