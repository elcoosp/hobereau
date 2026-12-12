//! The profile analysis (HM-64): journals into answers — where did the
//! time go and what did the cache save.
//!
//! [`ProfileReport::from_entries`] consumes real journal entries the way
//! [`crate::JournalReader::read_all`] produces them and derives, per the
//! milestone pins:
//!
//! - **A1** the reported critical path equals the longest
//!   dependency-weighted path of the recorded graph: weights are the
//!   recorded `ActionEnd.dur_ms` (a cache hit never ran, so it weighs
//!   zero — its recorded cost is the A2 savings number, not a path
//!   weight); the chain is reported alongside the total.
//! - **A2** the cache savings equal the sum of the hits' recorded
//!   `cost_ms` (the additive `CacheHit::cost_ms` field; producers stamp
//!   the last real run's cost where they know it).
//! - **A4** the what-if replay: jobs=1 reproduces the serial sum of the
//!   analyzed build's action durations; jobs>1 is a deterministic
//!   list-scheduling simulation (sorted ready queue, no randomness, no
//!   wall clock).
//!
//! Graph-derived fields (critical path, what-if) analyze the LAST build
//! in the journal — the one a follow-up build would compare against;
//! aggregates (savings, hit rates, slowest actions, counts) span the
//! whole journal. The envelope's wall-clock `ts_ms` is never read: all
//! weights come from the events' own recorded durations (C.3).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::build_id::BuildId;
use crate::error::{EventsError, EventsResult};
use crate::event::Event;
use crate::journal::Entry;

/// The profile report schema (the A.11 CLI-doc naming convention, the
/// same tag the `hobereau profile` document and the HTML report carry).
pub const PROFILE_REPORT_SCHEMA: &str = "profile-report-v1";

/// One action of the recorded graph: its identity, dependencies, and the
/// cost the build actually paid (the run duration; a hit weighs zero).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileAction {
    /// The action id (`a1`, `link:App`, ...).
    pub action_id: String,
    /// The producer domain (`swiftc`, `link`, ...).
    pub domain: String,
    /// The action key, `hbr:v1:<domain>:<blake3-hex>` (may be empty for a
    /// synthesized placeholder).
    pub key: String,
    /// The sorted ids of this action's dependencies.
    pub deps: Vec<String>,
    /// The recorded run duration in milliseconds (`0` for a cache hit).
    pub dur_ms: u64,
    /// `true` when the action was served from a cache.
    pub hit: bool,
}

/// The reported critical path (HM-64 A1): the longest
/// dependency-weighted path of the recorded graph, both the total and
/// the chain that realizes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriticalPath {
    /// The path's total weight in milliseconds.
    pub total_ms: u64,
    /// The chain of action ids, root first.
    pub actions: Vec<String>,
}

/// The cache hit rate for one producer domain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomainHitRate {
    /// The producer domain (`swiftc`, `link`, ...).
    pub domain: String,
    /// How many of the domain's actions were cache hits.
    pub hits: usize,
    /// How many of the domain's actions ran (or missed).
    pub misses: usize,
    /// `hits / (hits + misses)`; `0.0` when the domain never appeared.
    pub hit_rate: f64,
}

/// One entry of the slowest-actions list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlowAction {
    /// The action id.
    pub action_id: String,
    /// The producer domain.
    pub domain: String,
    /// The recorded run duration in milliseconds.
    pub dur_ms: u64,
}

/// The what-if projection for one job count (HM-64 A4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatIfReport {
    /// The simulated job count.
    pub jobs: usize,
    /// The projected wall time in milliseconds.
    pub projected_ms: u64,
}

/// The aggregate journal answer: counts and per-domain hit rates span
/// the whole journal; the critical path and the what-if replay analyze
/// the last build's recorded graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileReport {
    /// The report schema (`hbr-profile-v1`).
    pub schema: String,
    /// How many builds the journal recorded.
    pub builds: usize,
    /// How many distinct actions the journal recorded (across builds).
    pub actions: usize,
    /// How many action executions ran (an `ActionEnd`).
    pub ran: usize,
    /// How many action executions were cache hits.
    pub hits: usize,
    /// The total recorded run time across the journal, in milliseconds.
    pub run_ms: u64,
    /// The time saved by the cache: the sum of the hits' recorded
    /// `cost_ms` (HM-64 A2).
    pub cache_savings_ms: u64,
    /// The analyzed build's critical path (HM-64 A1).
    pub critical_path: CriticalPath,
    /// The analyzed build id (`hbr-build-...`).
    pub build_id: String,
    /// The analyzed build's recorded actions (the graph nodes).
    pub graph: Vec<ProfileAction>,
    /// The cache hit rate per producer domain, sorted by domain.
    pub hit_rate_by_domain: Vec<DomainHitRate>,
    /// The slowest recorded executions, descending by duration, top 5.
    pub slowest: Vec<SlowAction>,
}

/// The diff of two reports (the scope's "profile diff A B").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileDiff {
    /// The diff schema (`hbr-profile-diff-v1`).
    pub schema: String,
    /// Critical-path total: before, after, delta (after − before).
    pub critical_path_total_ms: NumDelta,
    /// Cache savings: before, after, delta.
    pub cache_savings_ms: NumDelta,
    /// Recorded run time: before, after, delta.
    pub run_ms: NumDelta,
    /// Hits: before, after, delta.
    pub hits: NumDelta,
}

/// One compared number: before, after, delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumDelta {
    /// The A report's value.
    pub before: u64,
    /// The B report's value.
    pub after: u64,
    /// `after − before` (saturating).
    pub delta: u64,
}

impl NumDelta {
    /// Compares two numbers (saturating subtraction keeps the delta a
    /// u64; the direction is recoverable from before/after).
    fn of(before: u64, after: u64) -> Self {
        NumDelta {
            before,
            after,
            delta: after.saturating_sub(before),
        }
    }
}

impl ProfileReport {
    /// Builds the profile from journal entries (HM-64 A1/A2/A4).
    ///
    /// # Errors
    ///
    /// [`EventsError::ProfileInvalid`] when the last build's recorded
    /// graph has a dependency cycle (a corrupt journal — actions cannot
    /// depend on themselves, directly or transitively).
    pub fn from_entries(entries: &[Entry]) -> EventsResult<Self> {
        let aggregates = aggregate(entries);
        let last =
            aggregates
                .builds
                .last()
                .cloned()
                .ok_or_else(|| EventsError::ProfileInvalid {
                    detail: "the journal holds no build events".to_owned(),
                })?;
        let graph = last_build_graph(entries, &last);
        let critical_path = critical_path_of(&graph)?;
        Ok(ProfileReport {
            schema: PROFILE_REPORT_SCHEMA.to_owned(),
            builds: aggregates.builds.len(),
            actions: graph.len(),
            ran: aggregates.ran,
            hits: aggregates.hits,
            run_ms: aggregates.run_ms,
            cache_savings_ms: aggregates.cache_savings_ms,
            critical_path,
            build_id: last.as_str().to_owned(),
            graph,
            hit_rate_by_domain: aggregates.hit_rate_by_domain,
            slowest: aggregates.slowest,
        })
    }

    /// The what-if replay (HM-64 A4): how long would this build's wall
    /// time be with `jobs` workers? A deterministic event-driven
    /// list-scheduling simulation over the recorded graph: the ready
    /// queue is a sorted set (ties run in id order, no randomness, no
    /// wall clock), the clock advances to the earliest completion, and a
    /// hit finishes instantly. `jobs = 1` reproduces the serial sum of
    /// the action durations — the pin.
    /// # Panics
    ///
    /// Only on an internal invariant break (a ready-set pop on a set
    /// checked non-empty) — unreachable from caller input.
    #[must_use]
    pub fn what_if(&self, jobs: usize) -> WhatIfReport {
        let jobs = jobs.max(1);
        let mut indegree: BTreeMap<&str, usize> = self
            .graph
            .iter()
            .map(|n| (n.action_id.as_str(), 0))
            .collect();
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for node in &self.graph {
            for dep in &node.deps {
                indegree
                    .entry(node.action_id.as_str())
                    .and_modify(|count| *count += 1)
                    .or_insert(1);
                dependents
                    .entry(dep.as_str())
                    .or_default()
                    .push(node.action_id.as_str());
            }
        }
        let mut ready: BTreeSet<&str> = indegree
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| *id)
            .collect();
        // The running actions keyed by their finish time (the
        // simulation clock jumps to the earliest completion).
        let mut running: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        let mut busy = 0usize;
        let mut now = 0u64;
        let mut done = 0usize;
        let total = self.graph.len();
        while done < total {
            // Start ready actions while a worker is free (sorted order —
            // deterministic).
            while !ready.is_empty() && busy < jobs {
                let id = ready.pop_first().expect("checked non-empty");
                let duration = self
                    .graph
                    .iter()
                    .find(|n| n.action_id == id)
                    .map_or(0, |n| n.dur_ms);
                running.entry(now + duration).or_default().push(id);
                busy += 1;
            }
            // Nothing startable: either wait for a completion (the
            // clock advances) or the graph is exhausted.
            let Some((finish, ids)) = running.pop_first() else {
                break; // a cycle would deadlock here; from_entries rejects cycles
            };
            now = now.max(finish);
            busy -= ids.len();
            done += ids.len();
            for id in ids {
                for dependent in dependents.get(id).into_iter().flatten() {
                    let count = indegree.get_mut(dependent).expect("the edge exists");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent);
                    }
                }
            }
        }
        WhatIfReport {
            jobs,
            projected_ms: now,
        }
    }

    /// The self-contained HTML report (the scope's "self-contained HTML
    /// reports"): one document, inline styles only, no external assets,
    /// readable on a phone or a desktop.
    #[must_use]
    pub fn export_html(&self) -> String {
        let rows = self
            .slowest
            .iter()
            .map(|action| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td class=\"num\">{} ms</td></tr>",
                    escape_html(&action.action_id),
                    escape_html(&action.domain),
                    action.dur_ms
                )
            })
            .collect::<Vec<String>>()
            .join("\n");
        let rates = self
            .hit_rate_by_domain
            .iter()
            .map(|rate| {
                format!(
                    "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
                     <td class=\"num\">{:.1}%</td></tr>",
                    escape_html(&rate.domain),
                    rate.hits,
                    rate.misses,
                    rate.hit_rate * 100.0
                )
            })
            .collect::<Vec<String>>()
            .join("\n");
        let path_chain: Vec<String> = self
            .critical_path
            .actions
            .iter()
            .map(|id| escape_html(id))
            .collect();
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <title>hobereau profile — {build}</title>\n\
             <style>\n\
             body {{ font-family: system-ui, sans-serif; margin: 0; }}\n\
             main {{ max-width: 42rem; margin: 0 auto; padding: 1.25rem; }}\n\
             h1 {{ font-size: 1.35rem; }}\n\
             .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(9rem, 1fr)); \
             gap: 0.75rem; }}\n\
             .card {{ border: 1px solid #d0d0d8; border-radius: 8px; padding: 0.75rem; }}\n\
             .num {{ text-align: right; font-variant-numeric: tabular-nums; }}\n\
             table {{ width: 100%; border-collapse: collapse; }}\n\
             th, td {{ border-bottom: 1px solid #e4e4ea; padding: 0.35rem 0.5rem; text-align: left; }}\n\
             </style>\n</head>\n<body>\n<main>\n\
             <h1>hobereau profile — build {build}</h1>\n\
             <p><code>{schema}</code></p>\n\
             <div class=\"grid\">\n\
             <div class=\"card\"><strong>Critical path</strong><br>{path_ms} ms<br>\
             <small>{chain}</small></div>\n\
             <div class=\"card\"><strong>Cache savings</strong><br>{savings} ms<br>\
             <small>{hits} hit(s) of {execs} executions</small></div>\n\
             <div class=\"card\"><strong>Run time</strong><br>{run_ms} ms<br>\
             <small>{ran} ran across {builds} build(s)</small></div>\n\
             </div>\n\
             <h2>Slowest actions</h2>\n\
             <table><tr><th>Action</th><th>Domain</th><th>Duration</th></tr>{rows}</table>\n\
             <h2>Hit rate per domain</h2>\n\
             <table><tr><th>Domain</th><th>Hits</th><th>Misses</th><th>Rate</th></tr>{rates}</table>\n\
             </main>\n</body>\n</html>\n",
            build = escape_html(&self.build_id),
            schema = PROFILE_REPORT_SCHEMA,
            path_ms = self.critical_path.total_ms,
            chain = path_chain.join(" → "),
            savings = self.cache_savings_ms,
            hits = self.hits,
            execs = self.hits + self.ran,
            run_ms = self.run_ms,
            ran = self.ran,
            builds = self.builds,
            rows = rows,
            rates = rates,
        )
    }
}

/// The journal-wide aggregates (the pass-1 scan of
/// [`ProfileReport::from_entries`]).
struct Aggregates {
    /// The builds by first occurrence.
    builds: Vec<BuildId>,
    /// Executions that ran (an `ActionEnd`).
    ran: usize,
    /// Executions served from a cache.
    hits: usize,
    /// The total recorded run time.
    run_ms: u64,
    /// The hits' recorded `cost_ms` sum.
    cache_savings_ms: u64,
    /// The per-domain hit rates, sorted by domain.
    hit_rate_by_domain: Vec<DomainHitRate>,
    /// The slowest executions, descending.
    slowest: Vec<SlowAction>,
}

/// The pass-1 scan: journal-wide aggregates (never the envelope wall
/// clock — weights come from the events' recorded durations, C.3).
fn aggregate(entries: &[Entry]) -> Aggregates {
    let mut builds: Vec<BuildId> = Vec::new();
    let mut ran = 0usize;
    let mut hits = 0usize;
    let mut run_ms = 0u64;
    let mut cache_savings_ms = 0u64;
    let mut domain_counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut slowest: Vec<SlowAction> = Vec::new();
    for entry in entries {
        if !builds.contains(&entry.build_id) {
            builds.push(entry.build_id.clone());
        }
        match &entry.event {
            Event::ActionEnd {
                action_id,
                domain,
                dur_ms,
                ..
            } => {
                ran += 1;
                run_ms += *dur_ms;
                let counts = domain_counts.entry(domain.clone()).or_default();
                counts.1 += 1;
                slowest.push(SlowAction {
                    action_id: action_id.clone(),
                    domain: domain.clone(),
                    dur_ms: *dur_ms,
                });
            }
            Event::CacheHit {
                action_id: _,
                cost_ms,
                ..
            } => {
                hits += 1;
                if let Some(cost) = cost_ms {
                    cache_savings_ms += *cost;
                }
                // The hit counts under the domain its start declared
                // (same journal, same build, same action id); a
                // startless hit falls under `unknown` (tolerant).
                let counts = domain_counts.entry(hit_domain(entries, entry)).or_default();
                counts.0 += 1;
            }
            _ => {}
        }
    }
    slowest.sort_by(|a, b| {
        b.dur_ms
            .cmp(&a.dur_ms)
            .then_with(|| a.action_id.cmp(&b.action_id))
    });
    slowest.truncate(5);
    let hit_rate_by_domain = domain_counts
        .into_iter()
        .map(|(domain, (hit, miss))| {
            let total = hit + miss;
            DomainHitRate {
                hit_rate: if total == 0 {
                    0.0
                } else {
                    f64::from(u32::try_from(hit).unwrap_or(0))
                        / f64::from(u32::try_from(total).unwrap_or(u32::MAX))
                },
                hits: hit,
                misses: miss,
                domain,
            }
        })
        .collect();
    Aggregates {
        builds,
        ran,
        hits,
        run_ms,
        cache_savings_ms,
        hit_rate_by_domain,
        slowest,
    }
}

/// The last build's recorded graph (the pass-2 scan): nodes from
/// `ActionStart` (deps), `ActionEnd` (durations) and `CacheHit` (hits);
/// dependencies referencing unknown actions become zero-weight
/// placeholders (tolerant), and a startless synthesized node weighs
/// zero.
fn last_build_graph(entries: &[Entry], last: &BuildId) -> Vec<ProfileAction> {
    let mut nodes: BTreeMap<String, ProfileAction> = BTreeMap::new();
    for entry in entries.iter().filter(|e| e.build_id == *last) {
        match &entry.event {
            Event::ActionStart {
                action_id,
                domain,
                key,
                deps,
            } => {
                let node = nodes
                    .entry(action_id.clone())
                    .or_insert_with(|| ProfileAction {
                        action_id: action_id.clone(),
                        domain: domain.clone(),
                        key: key.clone(),
                        deps: Vec::new(),
                        dur_ms: 0,
                        hit: false,
                    });
                node.domain.clone_from(domain);
                node.key.clone_from(key);
                node.deps.clone_from(deps);
            }
            Event::ActionEnd {
                action_id,
                domain,
                dur_ms,
                ..
            } => {
                let node = nodes
                    .entry(action_id.clone())
                    .or_insert_with(|| ProfileAction {
                        action_id: action_id.clone(),
                        domain: domain.clone(),
                        key: String::new(),
                        deps: Vec::new(),
                        dur_ms: 0,
                        hit: false,
                    });
                node.domain.clone_from(domain);
                node.dur_ms = *dur_ms;
            }
            Event::CacheHit { action_id, .. } => {
                let node = nodes
                    .entry(action_id.clone())
                    .or_insert_with(|| ProfileAction {
                        action_id: action_id.clone(),
                        domain: "unknown".to_owned(),
                        key: String::new(),
                        deps: Vec::new(),
                        dur_ms: 0,
                        hit: false,
                    });
                node.hit = true;
                node.dur_ms = 0;
            }
            _ => {}
        }
    }
    let mut placeholders: Vec<String> = Vec::new();
    for node in nodes.values() {
        for dep in &node.deps {
            if !nodes.contains_key(dep) {
                placeholders.push(dep.clone());
            }
        }
    }
    for dep in placeholders {
        nodes.entry(dep.clone()).or_insert_with(|| ProfileAction {
            action_id: dep.clone(),
            domain: "unknown".to_owned(),
            key: String::new(),
            deps: Vec::new(),
            dur_ms: 0,
            hit: false,
        });
    }
    let mut graph: Vec<ProfileAction> = nodes
        .into_values()
        .map(|mut node| {
            // A synthesized node (no start, no recorded duration) never
            // ran: it weighs zero like a hit.
            if node.dur_ms == 0 && node.key.is_empty() {
                node.hit = true;
            }
            node
        })
        .collect();
    graph.sort_by(|a, b| a.action_id.cmp(&b.action_id));
    graph
}

/// The profile diff (the scope's "profile diff A B"): the compared
/// numbers between two reports.
#[must_use]
pub fn diff_profile(before: &ProfileReport, after: &ProfileReport) -> ProfileDiff {
    ProfileDiff {
        schema: "hbr-profile-diff-v1".to_owned(),
        critical_path_total_ms: NumDelta::of(
            before.critical_path.total_ms,
            after.critical_path.total_ms,
        ),
        cache_savings_ms: NumDelta::of(before.cache_savings_ms, after.cache_savings_ms),
        run_ms: NumDelta::of(before.run_ms, after.run_ms),
        hits: NumDelta::of(
            u64::try_from(before.hits).unwrap_or(0),
            u64::try_from(after.hits).unwrap_or(0),
        ),
    }
}

/// The longest dependency-weighted path (HM-64 A1): topological DP over
/// the recorded graph, returning the total and the realizing chain.
///
/// # Errors
///
/// [`EventsError::ProfileInvalid`] when the graph has a cycle (the
/// topological order cannot cover every node).
fn critical_path_of(graph: &[ProfileAction]) -> EventsResult<CriticalPath> {
    let mut indegree: BTreeMap<&str, usize> =
        graph.iter().map(|n| (n.action_id.as_str(), 0)).collect();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in graph {
        for dep in &node.deps {
            let count = indegree.get_mut(node.action_id.as_str()).ok_or_else(|| {
                EventsError::ProfileInvalid {
                    detail: format!("an edge names the unknown action {}", node.action_id),
                }
            })?;
            *count += 1;
            dependents
                .entry(dep.as_str())
                .or_default()
                .push(node.action_id.as_str());
        }
    }
    // Kahn's order (sorted ready set — deterministic).
    let mut ready: BTreeSet<&str> = indegree
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut order: Vec<&str> = Vec::with_capacity(graph.len());
    while let Some(id) = ready.pop_first() {
        order.push(id);
        for dependent in dependents.get(id).into_iter().flatten() {
            let count = indegree.get_mut(dependent).expect("the edge exists");
            *count -= 1;
            if *count == 0 {
                ready.insert(dependent);
            }
        }
    }
    if order.len() != graph.len() {
        return Err(EventsError::ProfileInvalid {
            detail: format!(
                "the recorded graph has a dependency cycle ({} of {} actions ordered)",
                order.len(),
                graph.len()
            ),
        });
    }
    // Bottom-up DP over the topological order: total(id) = weight(id) +
    // max(total(dependent)); the chain follows the argmax edges.
    let weights: BTreeMap<&str, u64> = graph
        .iter()
        .map(|n| (n.action_id.as_str(), if n.hit { 0 } else { n.dur_ms }))
        .collect();
    let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
    let mut next: BTreeMap<&str, Option<String>> = BTreeMap::new();
    for id in order.iter().rev() {
        let mut best = (0u64, None);
        for dependent in dependents.get(id).into_iter().flatten() {
            let dependent_total = totals[*dependent];
            if dependent_total > best.0 {
                best = (dependent_total, Some((*dependent).to_owned()));
            }
        }
        totals.insert(id, weights[id] + best.0);
        next.insert(id, best.1);
    }
    let mut best_root: Option<(&str, u64)> = None;
    for id in &order {
        let total = totals[id];
        if best_root.is_none_or(|(_, best)| total > best) {
            best_root = Some((id, total));
        }
    }
    let (root, total) = best_root.unwrap_or(("", 0));
    let mut actions = Vec::new();
    let mut cursor = root;
    loop {
        actions.push(cursor.to_owned());
        match next.get(cursor) {
            Some(Some(next_id)) => cursor = next_id.as_str(),
            _ => break,
        }
    }
    Ok(CriticalPath {
        total_ms: total,
        actions,
    })
}

/// The domain a cache hit counts under: the domain its `ActionStart`
/// declared (the same journal, same build, same action id); `unknown`
/// when no start precedes it (tolerant).
fn hit_domain(entries: &[Entry], hit: &Entry) -> String {
    for entry in entries {
        if entry.build_id == hit.build_id
            && let Event::ActionStart {
                action_id, domain, ..
            } = &entry.event
            && let Event::CacheHit {
                action_id: hit_id, ..
            } = &hit.event
            && action_id == hit_id
        {
            return domain.clone();
        }
    }
    "unknown".to_owned()
}

/// Escapes the HTML-sensitive characters of a journal-supplied string
/// (action ids and domains are producer data, never trusted markup).
fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
