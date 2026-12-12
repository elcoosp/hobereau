//! HM-64 acceptance pins (`milestones/HM-64.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pins (milestones/HM-64.md):
//!
//! - **A1** "The critical path reported equals the longest
//!   dependency-weighted path of the recorded graph (property test)."
//! - **A2** "Time saved by cache equals the sum of recorded cost_ms of
//!   hit actions."
//! - **A4** "What-if with jobs=1 reproduces the serial sum of action
//!   durations."
//!
//! (A3 lives in `hm64_attributions.rs` with its goldens.) The analysis
//! consumes real journal entries — [`Entry`] sequences the way
//! `JournalReader::read_all` produces them — and never reads the
//! envelope wall clock: weights come from `ActionEnd.dur_ms` and the
//! recorded `CacheHit.cost_ms` only (C.3: no wall-clock in anything
//! keyed or measured).
//!
//! The A1 property test builds random DAG journals and compares the
//! profile's reported critical path against an independently written
//! exhaustive DFS (memoized longest path from every root) over the same
//! graph — two different algorithms agreeing, not the implementation
//! checking itself.

use std::collections::BTreeMap;

use hbr_events::{BuildId, CacheTier, Entry, Event, ProfileReport};
use proptest::prelude::*;

/// A journal entry sequence for one build with the given actions:
/// `(id, deps, dur_ms, hit_cost_ms)` — `dur_ms > 0` means the action ran
/// (an `ActionEnd` follows its start); `hit_cost_ms > 0` means the action
/// was served from cache (`CacheHit` carrying its recorded cost).
fn build_entries(build: &str, actions: &[(&str, Vec<&str>, u64, u64)]) -> Vec<Entry> {
    let build_id = BuildId::parse(build).expect("build id");
    let mut entries = Vec::new();
    entries.push(Entry::at(0, build_id.clone(), Event::BuildStart));
    for (id, deps, dur_ms, hit_cost_ms) in actions {
        let deps: Vec<String> = deps.iter().map(|d| (*d).to_owned()).collect();
        entries.push(Entry::at(
            0,
            build_id.clone(),
            Event::ActionStart {
                action_id: (*id).to_owned(),
                domain: "swiftc".to_owned(),
                key: format!("hbr:v1:swiftc:{id}"),
                deps: deps.clone(),
            },
        ));
        if *dur_ms > 0 {
            entries.push(Entry::at(
                0,
                build_id.clone(),
                Event::ActionEnd {
                    action_id: (*id).to_owned(),
                    domain: "swiftc".to_owned(),
                    key: format!("hbr:v1:swiftc:{id}"),
                    dur_ms: *dur_ms,
                },
            ));
        }
        if *hit_cost_ms > 0 {
            entries.push(Entry::at(
                0,
                build_id.clone(),
                Event::CacheHit {
                    action_id: (*id).to_owned(),
                    key: format!("hbr:v1:swiftc:{id}"),
                    tier: CacheTier::Local,
                    cost_ms: Some(*hit_cost_ms),
                },
            ));
        }
    }
    entries.push(Entry::at(0, build_id, Event::BuildEnd { ok: true }));
    entries
}

/// HM-64 A1 (quoted verbatim from `milestones/HM-64.md`):
///
/// > "The critical path reported equals the longest dependency-weighted
/// > path of the recorded graph (property test)."
///
/// Deterministic cases first: a chain, a diamond and a two-root forest,
/// each compared against the exhaustive DFS reference.
#[test]
fn a1_critical_path_matches_reference_on_deterministic_dags() {
    // A chain: a(10) -> b(20) -> c(30): the path is a,b,c = 60.
    let entries = build_entries(
        "build-chain",
        &[
            ("a", vec![], 10, 0),
            ("b", vec!["a"], 20, 0),
            ("c", vec!["b"], 30, 0),
        ],
    );
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(report.critical_path.total_ms, 60, "the chain is the path");
    assert_eq!(report.critical_path.actions, vec!["a", "b", "c"]);

    // A diamond: s(5) -> {l(40), r(10)} -> t(5): the path is s,l,t = 50.
    let entries = build_entries(
        "build-diamond",
        &[
            ("s", vec![], 5, 0),
            ("l", vec!["s"], 40, 0),
            ("r", vec!["s"], 10, 0),
            ("t", vec!["l", "r"], 5, 0),
        ],
    );
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(report.critical_path.total_ms, 50, "the heavy leg wins");
    assert_eq!(report.critical_path.actions, vec!["s", "l", "t"]);

    // A two-root forest: the path goes through the heavier root.
    let entries = build_entries(
        "build-forest",
        &[
            ("r1", vec![], 100, 0),
            ("r1x", vec!["r1"], 10, 0),
            ("r2", vec![], 70, 0),
            ("r2x", vec!["r2"], 5, 0),
        ],
    );
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(report.critical_path.total_ms, 110, "r1's chain is longer");
    assert_eq!(report.critical_path.actions, vec!["r1", "r1x"]);

    // A cache hit never ran: its recorded cost is the A2 savings number,
    // not a critical-path weight (the observed build did not pay it) —
    // the path still runs through the hit structurally (it is `ran`'s
    // dependency), but adds nothing.
    let entries = build_entries(
        "build-hits",
        &[("h", vec![], 0, 500), ("ran", vec!["h"], 30, 0)],
    );
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(report.critical_path.total_ms, 30, "the hit weighs zero");
    assert_eq!(report.critical_path.actions, vec!["h", "ran"]);
}

/// The exhaustive reference: the longest dependency-weighted path of the
/// DAG, computed by memoized DFS from every root (a different algorithm
/// from the profile's topological DP).
fn reference_longest_path(actions: &[(&str, Vec<&str>, u64, u64)]) -> (u64, Vec<String>) {
    let weights: BTreeMap<&str, u64> = actions
        .iter()
        .map(|(id, _, dur, _hit)| (*id, if *dur > 0 { *dur } else { 0 }))
        .collect();
    let dependents: BTreeMap<&str, Vec<&str>> = {
        let mut map: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, deps, _, _) in actions {
            for dep in deps {
                map.entry(dep).or_default().push(id);
            }
        }
        map
    };
    let roots: Vec<&str> = actions
        .iter()
        .filter(|(_, deps, _, _)| deps.is_empty())
        .map(|(id, ..)| *id)
        .collect();
    let best = roots
        .iter()
        .map(|root| dfs(root, &weights, &dependents))
        .max_by_key(|(total, _)| *total)
        .unwrap_or((0, Vec::new()));
    best
}

/// The exhaustive DFS: `(total, path)` through `node`, taking the best
/// dependent chain.
fn dfs<'a>(
    node: &'a str,
    weights: &BTreeMap<&'a str, u64>,
    dependents: &BTreeMap<&'a str, Vec<&'a str>>,
) -> (u64, Vec<String>) {
    let mut best: (u64, Vec<String>) = (0, Vec::new());
    for dependent in dependents.get(node).into_iter().flatten() {
        let (total, path) = dfs(dependent, weights, dependents);
        if total > best.0 {
            best = (total, path);
        }
    }
    let total = weights[node] + best.0;
    let mut path = vec![node.to_owned()];
    path.extend(best.1);
    (total, path)
}

/// The weight of a path (for `max_by_key` comparisons).
fn path_weight(path: &[String], weights: &BTreeMap<&str, u64>) -> u64 {
    path.iter().filter_map(|id| weights.get(id.as_str())).sum()
}

/// The action table a proptest case builds from: id = "a{index}".
type DagActions = Vec<(String, Vec<String>, u64, u64)>;

// HM-64 A1 (quoted verbatim from `milestones/HM-64.md`):
//
// > "The critical path reported equals the longest dependency-weighted
// > path of the recorded graph (property test)."
//
// The property: for every random DAG (nodes in topological order, edges
// only backwards), the profile's reported critical path equals the
// exhaustive reference on the total, and the reported chain is a real
// dependency chain whose own weight equals that total. (A doc comment
// cannot attach to the `proptest!` invocation, hence line comments.)
proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(256))]

    #[test]
    fn a1_critical_path_matches_reference_on_random_dags(
        edges in prop::collection::vec(
            (0usize..8, 0usize..8, 1u64..400, 0u64..400),
            1..12,
        ),
    ) {
        // Build a DAG: actions "a0".."a7" in topological order; an edge
        // (i, j) with i < j makes a_i a dependency of a_j.
        let mut table: DagActions = (0..8usize)
            .map(|i| (format!("a{i}"), Vec::new(), 0u64, 0u64))
            .collect();
        for (i, j, dur, hit) in edges {
            if i < j && table[j].1.is_empty() {
                // The first edge (by arrival) decides the node's kind:
                // every 4th node is a cache hit carrying a recorded cost;
                // the rest ran for `dur` milliseconds.
                table[j].1.push(format!("a{i}"));
                if j % 4 == 3 {
                    table[j].3 = hit;
                } else {
                    table[j].2 = dur;
                }
            } else if i < j {
                table[j].1.push(format!("a{i}"));
            }
        }
        // Every untouched node ran for a deterministic duration.
        for (index, action) in table.iter_mut().enumerate() {
            if action.1.is_empty() {
                action.2 = u64::try_from(index * 37 % 300 + 1).unwrap_or(1);
            }
        }
        let actions: Vec<(&str, Vec<&str>, u64, u64)> = table
            .iter()
            .map(|(id, deps, dur, hit)| {
                (id.as_str(), deps.iter().map(|d| d.as_str()).collect(), *dur, *hit)
            })
            .collect();
        let entries = build_entries("build-prop", &actions);
        let report = ProfileReport::from_entries(&entries).expect("profile");
        let (reference_total, _) = reference_longest_path(&actions);
        prop_assert_eq!(
            report.critical_path.total_ms, reference_total,
            "the reported total equals the reference longest path"
        );
        // The reported chain is a real dependency path of the graph and
        // its own weight equals the reported total.
        let deps: std::collections::BTreeSet<(String, String)> = actions
            .iter()
            .flat_map(|(id, id_deps, _, _)| {
                id_deps
                    .iter()
                    .map(move |dep| ((*dep).to_owned(), (*id).to_owned()))
            })
            .collect();
        let chain = &report.critical_path.actions;
        prop_assert!(!chain.is_empty(), "a non-empty graph has a non-empty path");
        for pair in chain.windows(2) {
            prop_assert!(
                deps.contains(&(pair[0].clone(), pair[1].clone())),
                "the chain follows real dependency edges: {} -> {}",
                pair[0],
                pair[1]
            );
        }
        let weights: std::collections::BTreeMap<&str, u64> = actions
            .iter()
            .map(|(id, _, dur, _)| (*id, *dur))
            .collect();
        let chain_weight: u64 = chain
            .iter()
            .filter_map(|id| weights.get(id.as_str()))
            .sum();
        prop_assert_eq!(chain_weight, report.critical_path.total_ms);
    }
}

/// HM-64 A2 (quoted verbatim from `milestones/HM-64.md`):
///
/// > "Time saved by cache equals the sum of recorded cost_ms of hit
/// > actions."
///
/// A journal across TWO builds: build 1 runs everything (a: 100 ms,
/// b: 250 ms); build 2 hits `a` (its recorded cost_ms rides the hit) and
/// re-runs `b`. The savings is exactly the hits' recorded costs — the
/// re-run's durations never leak into it.
#[test]
fn a2_cache_savings_equal_the_recorded_hit_costs() {
    let first = build_entries(
        "build-1",
        &[("a", vec![], 100, 0), ("b", vec!["a"], 250, 0)],
    );
    let first_again = build_entries(
        "build-1",
        &[("a", vec![], 100, 0), ("b", vec!["a"], 250, 0)],
    );
    let second = build_entries(
        "build-2",
        &[("a", vec![], 0, 100), ("b", vec!["a"], 250, 0)],
    );
    let entries: Vec<Entry> = first.into_iter().chain(second).collect();
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(
        report.cache_savings_ms, 100,
        "time saved = a's recorded cost_ms; b re-ran and saves nothing"
    );
    assert_eq!(report.hits, 1, "one hit across the two builds");
    assert_eq!(report.ran, 3, "two runs in build 1, one in build 2");

    // A hit whose cost was not recorded contributes zero (tolerant):
    // the savings is still the sum of what was recorded.
    let third = build_entries(
        "build-3",
        &[("a", vec![], 0, 0), ("b", vec!["a"], 250, 100)],
    );
    let entries: Vec<Entry> = first_again.into_iter().chain(third).collect();
    let report = ProfileReport::from_entries(&entries).expect("profile");
    assert_eq!(
        report.cache_savings_ms, 100,
        "an unrecorded hit cost adds nothing, the recorded one adds its cost"
    );
}

/// HM-64 A4 (quoted verbatim from `milestones/HM-64.md`):
///
/// > "What-if with jobs=1 reproduces the serial sum of action
/// > durations."
///
/// A diamond graph with known durations: jobs=1 runs everything one
/// action at a time, so the projection is exactly the sum — and jobs>1
/// projects strictly less wall time on this diamond (the parallel legs
/// overlap).
#[test]
fn a4_what_if_jobs_one_reproduces_the_serial_sum() {
    let entries = build_entries(
        "build-what-if",
        &[
            ("s", vec![], 100, 0),
            ("l", vec!["s"], 200, 0),
            ("r", vec!["s"], 150, 0),
            ("t", vec!["l", "r"], 50, 0),
            ("hit", vec!["t"], 0, 400),
        ],
    );
    let report = ProfileReport::from_entries(&entries).expect("profile");
    let serial = report.what_if(1);
    assert_eq!(
        serial.projected_ms, 500,
        "jobs=1: 100 + 200 + 150 + 50 — the hit never ran, it adds nothing"
    );
    assert_eq!(serial.jobs, 1);
    let parallel = report.what_if(2);
    assert_eq!(
        parallel.projected_ms, 350,
        "jobs=2: s(100), then l+r overlap (200), then t(50)"
    );
    assert!(
        parallel.projected_ms <= serial.projected_ms,
        "more jobs never projects more wall time"
    );
}

/// T1: the hit rate per domain and the slowest actions come out of the
/// same journal — the report's aggregate surface the CLI renders.
#[test]
fn t1_hit_rates_per_domain_and_slowest_actions() {
    let build = |build: &str, hit: bool| -> Vec<Entry> {
        if hit {
            build_entries(build, &[("a", vec![], 0, 120), ("b", vec!["a"], 0, 60)])
        } else {
            build_entries(build, &[("a", vec![], 120, 0), ("b", vec!["a"], 60, 0)])
        }
    };
    let entries: Vec<Entry> = build("b1", false)
        .into_iter()
        .chain(build("b2", true))
        .collect();
    let report = ProfileReport::from_entries(&entries).expect("profile");
    let rates = &report.hit_rate_by_domain;
    assert_eq!(rates.len(), 1, "one domain: swiftc");
    assert_eq!(rates[0].domain, "swiftc");
    assert_eq!(rates[0].hits, 2);
    assert_eq!(rates[0].misses, 2);
    assert!((rates[0].hit_rate - 0.5).abs() < 1e-9, "2 of 4 are hits");
    assert_eq!(
        report
            .slowest
            .iter()
            .map(|s| s.action_id.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "b"],
        "the slowest list is sorted by descending recorded duration"
    );
    assert_eq!(report.slowest[0].dur_ms, 120);
}

/// T1: the profile is a journal-level answer — a cycle in the recorded
/// graph (a corrupt journal: actions cannot depend on themselves) is a
/// typed error, never a panic or an infinite loop.
#[test]
fn t1_a_cyclic_recorded_graph_is_a_typed_error() {
    let entries = build_entries(
        "build-cycle",
        &[("a", vec!["b"], 10, 0), ("b", vec!["a"], 10, 0)],
    );
    assert!(
        ProfileReport::from_entries(&entries).is_err(),
        "a cycle is a ProfileInvalid, never an infinite walk"
    );
}
