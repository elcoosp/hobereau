//! The dashboard state (HM-104): one fold of the event model into the
//! panels the scope names — graph status, parallel lanes, running
//! commands, grouped navigable diagnostics and cache stats. Pure T1
//! logic: every field derives from journal entries, never from the wall
//! clock, so two folds of the same journal agree byte for byte.

use std::collections::BTreeMap;

use hbr_events::{BuildId, CacheTier, Entry, Event};

/// An action's dashboard status; the bracketed marker the plain and
/// ninja modes render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionStatus {
    /// The action is mid-run (`[run]`).
    Running,
    /// The action ran to completion (`[ok <dur>ms]`).
    Finished,
    /// The action's output came from a cache; `run` was never called
    /// (`[cached]`).
    Cached,
}

/// One known action as the dashboard sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionView {
    /// The action id the events carry.
    pub id: String,
    /// The producer domain (e.g. `swiftc`) — the "running commands"
    /// column.
    pub domain: String,
    /// The action key.
    pub key: String,
    /// The current status.
    pub status: ActionStatus,
    /// The observed duration of a finished action.
    pub dur_ms: Option<u64>,
    /// The recorded cost a cache hit saved.
    pub cost_ms: Option<u64>,
    /// The tool exit the `tool_exec` event observed (when any).
    pub exit: Option<i32>,
    /// The rebuild reason tag (`action_reason`), when the producer
    /// emitted one.
    pub reason: Option<String>,
}

/// One grouped diagnostic: every event sharing an HBR code collapses
/// into a single navigable row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticGroup {
    /// The registered HBR code, e.g. `HBR-0204`.
    pub code: String,
    /// How many events carried this code.
    pub count: usize,
    /// The first message recorded for the code (deterministic).
    pub sample_message: String,
}

/// One backend fallback note (A.6: journaled fallback reasons).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FallbackNote {
    /// The action that fell back.
    pub action_id: String,
    /// The backend that was chosen.
    pub backend: String,
    /// The reason the preferred backend was refused.
    pub reason: String,
}

/// Per-tier cache activity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TierStats {
    /// Cache hits served by this tier.
    pub hits: usize,
    /// Cache misses consulted at this tier.
    pub misses: usize,
    /// The sum of recorded costs the hits saved (`HM-64 A2`).
    pub saved_ms: u64,
}

/// The dashboard state: fold [`Entry`]s with [`DashboardModel::apply`]
/// (or [`DashboardModel::apply_all`]) and read the panels.
#[derive(Clone, Debug)]
pub struct DashboardModel {
    build_id: BuildId,
    phase: Option<String>,
    state: ModelState,
    /// Known actions, keyed by id (`BTreeMap`: every iteration is sorted).
    actions: BTreeMap<String, ActionView>,
    /// Dependency edges recorded by `action_start` events.
    dep_edges: BTreeMap<String, Vec<String>>,
    /// Diagnostics grouped by code (`BTreeMap`: sorted by code).
    diagnostics: BTreeMap<String, DiagnosticGroup>,
    fallbacks: Vec<FallbackNote>,
    cache: BTreeMap<&'static str, TierStats>,
    resource: Option<(f64, u64)>,
}

/// The build-level state the dashboard header shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelState {
    /// No `build_start` yet.
    Waiting,
    /// The build is live.
    Running,
    /// The build ended; the flag is the `build_end.ok` verdict.
    Done(bool),
}

impl DashboardModel {
    /// An empty dashboard for one build.
    #[must_use]
    pub fn new(build_id: BuildId) -> Self {
        DashboardModel {
            build_id,
            phase: None,
            state: ModelState::Waiting,
            actions: BTreeMap::new(),
            dep_edges: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            fallbacks: Vec::new(),
            cache: BTreeMap::new(),
            resource: None,
        }
    }

    /// Folds one entry (unknown kinds are ignored by the tolerant
    /// reader before they get here; the fold itself is total).
    pub fn apply(&mut self, entry: &Entry) {
        match &entry.event {
            Event::BuildStart => self.state = ModelState::Running,
            Event::BuildEnd { ok } => self.state = ModelState::Done(*ok),
            Event::Phase { phase } => self.phase = Some(phase.clone()),
            Event::ActionStart {
                action_id,
                domain,
                key,
                deps,
            } => {
                self.dep_edges.insert(action_id.clone(), deps.clone());
                let view = self
                    .actions
                    .entry(action_id.clone())
                    .or_insert_with(|| ActionView {
                        id: action_id.clone(),
                        domain: domain.clone(),
                        key: key.clone(),
                        status: ActionStatus::Running,
                        dur_ms: None,
                        cost_ms: None,
                        exit: None,
                        reason: None,
                    });
                view.status = ActionStatus::Running;
            }
            Event::ActionEnd {
                action_id, dur_ms, ..
            } => {
                if let Some(view) = self.actions.get_mut(action_id) {
                    view.status = ActionStatus::Finished;
                    view.dur_ms = Some(*dur_ms);
                }
            }
            Event::CacheHit {
                action_id,
                tier,
                cost_ms,
                ..
            } => {
                if let Some(view) = self.actions.get_mut(action_id) {
                    view.status = ActionStatus::Cached;
                    view.cost_ms = *cost_ms;
                }
                let stats = self.tier_mut(*tier);
                stats.hits += 1;
                stats.saved_ms += cost_ms.unwrap_or(0);
            }
            Event::CacheMiss { tier, .. } => {
                self.tier_mut(*tier).misses += 1;
            }
            Event::Fallback {
                action_id,
                backend,
                reason,
            } => self.fallbacks.push(FallbackNote {
                action_id: action_id.clone(),
                backend: backend.clone(),
                reason: reason.clone(),
            }),
            Event::Diagnostic { code, message, .. } => {
                let group =
                    self.diagnostics
                        .entry(code.clone())
                        .or_insert_with(|| DiagnosticGroup {
                            code: code.clone(),
                            count: 0,
                            sample_message: message.clone(),
                        });
                group.count += 1;
            }
            Event::ActionReason {
                action_id, reason, ..
            } => {
                if let Some(view) = self.actions.get_mut(action_id) {
                    view.reason = Some(reason.clone());
                }
            }
            Event::ToolExec {
                action_id, exit, ..
            } => {
                if let Some(view) = self.actions.get_mut(action_id) {
                    view.exit = Some(*exit);
                }
            }
            Event::ResourceSample { cpu_pct, mem_kb } => {
                self.resource = Some((*cpu_pct, *mem_kb));
            }
            // Extension, ActionExpanded: the dashboard shows the typed
            // kinds above; expansion growth lands with the HM-41 view.
            _ => {}
        }
    }

    /// Folds a whole recorded journal in order.
    pub fn apply_all(&mut self, entries: &[Entry]) {
        for entry in entries {
            self.apply(entry);
        }
    }

    fn tier_mut(&mut self, tier: CacheTier) -> &mut TierStats {
        let name = match tier {
            CacheTier::Local => "local",
            CacheTier::Remote => "remote",
        };
        self.cache.entry(name).or_default()
    }

    /// The parallel lanes: lane 1 holds actions with no known deps, a
    /// dependent action sits one lane below its deepest dependency.
    /// Computed from the recorded dep edges at read time, so fold order
    /// never matters (journals may start children before parents).
    #[must_use]
    pub fn lanes(&self) -> Vec<(usize, Vec<&ActionView>)> {
        let lane_map = self.compute_lanes();
        let mut by_lane: BTreeMap<usize, Vec<&ActionView>> = BTreeMap::new();
        for (id, view) in &self.actions {
            let lane = lane_map.get(id).copied().unwrap_or(1);
            by_lane.entry(lane).or_default().push(view);
        }
        by_lane.into_iter().collect()
    }

    /// The lane of one action (`None` when unknown).
    #[must_use]
    pub fn lane_of(&self, id: &str) -> Option<usize> {
        self.compute_lanes().get(id).copied()
    }

    /// Kahn-style longest-path lane assignment over the recorded edges,
    /// cycle-guarded: unknown deps contribute nothing, and a (journals
    /// never contain one) cycle bottoms out at lane 1 instead of
    /// hanging.
    fn compute_lanes(&self) -> BTreeMap<String, usize> {
        let mut lanes: BTreeMap<String, usize> =
            self.actions.keys().map(|id| (id.clone(), 1)).collect();
        for _ in 0..self.actions.len().max(1) {
            let mut changed = false;
            let next: BTreeMap<String, usize> = self
                .dep_edges
                .iter()
                .map(|(id, deps)| {
                    let deepest = deps
                        .iter()
                        .filter_map(|dep| lanes.get(dep).copied())
                        .max()
                        .unwrap_or(0);
                    let want = deepest + 1;
                    (id.clone(), want)
                })
                .collect();
            for (id, want) in &next {
                if let Some(current) = lanes.get_mut(id)
                    && *current < *want
                {
                    *current = *want;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        lanes
    }

    /// The cache panel rows in tier order (name, stats).
    #[must_use]
    pub fn tier_rows(&self) -> Vec<(&'static str, TierStats)> {
        self.cache
            .iter()
            .map(|(tier, stats)| (*tier, *stats))
            .collect()
    }

    /// The cache panel summary, tiers sorted: e.g.
    /// `local 1 hit / 0 miss (saved 300ms); remote 0 hit / 1 miss`.
    #[must_use]
    pub fn cache_summary(&self) -> String {
        if self.cache.is_empty() {
            return "no cache activity".to_owned();
        }
        self.cache
            .iter()
            .map(|(tier, stats)| {
                if stats.saved_ms == 0 {
                    format!("{tier} {} hit / {} miss", stats.hits, stats.misses)
                } else {
                    format!(
                        "{tier} {} hit / {} miss (saved {}ms)",
                        stats.hits, stats.misses, stats.saved_ms
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// `(total known, cached, failed)` — failed counts actions whose
    /// observed tool exit was non-zero.
    #[must_use]
    pub fn totals(&self) -> (usize, usize, usize) {
        let cached = self
            .actions
            .values()
            .filter(|view| view.status == ActionStatus::Cached)
            .count();
        let failed = self
            .actions
            .values()
            .filter(|view| view.exit.is_some_and(|exit| exit > 0))
            .count();
        (self.actions.len(), cached, failed)
    }

    /// The done count (finished + cached) the ninja mode reports.
    #[must_use]
    pub fn done(&self) -> usize {
        self.actions
            .values()
            .filter(|view| matches!(view.status, ActionStatus::Finished | ActionStatus::Cached))
            .count()
    }

    /// The grouped diagnostics in code order.
    #[must_use]
    pub fn diagnostics(&self) -> Vec<&DiagnosticGroup> {
        self.diagnostics.values().collect()
    }

    /// The fallback notes in arrival order.
    #[must_use]
    pub fn fallbacks(&self) -> &[FallbackNote] {
        &self.fallbacks
    }

    /// The latest resource sample (observational).
    #[must_use]
    pub fn resource(&self) -> Option<(f64, u64)> {
        self.resource
    }

    /// The build id.
    #[must_use]
    pub fn build_id(&self) -> &str {
        self.build_id.as_str()
    }

    /// The current phase name, when the journal declared one.
    #[must_use]
    pub fn phase(&self) -> Option<&str> {
        self.phase.as_deref()
    }

    /// The build-level state.
    #[must_use]
    pub fn state(&self) -> ModelState {
        self.state
    }

    /// A stable one-line summary of the whole state: the determinism
    /// witness the pins compare (same journal, same key).
    #[must_use]
    pub fn state_key(&self) -> String {
        let lanes = self.compute_lanes();
        let mut parts = vec![
            format!("build {}", self.build_id.as_str()),
            format!("phase {:?}", self.phase),
            format!("state {:?}", self.state),
            self.cache_summary(),
        ];
        for (id, view) in &self.actions {
            parts.push(format!(
                "{id} {:?} lane{} dur{:?} cost{:?} exit{:?} reason{:?}",
                view.status,
                lanes.get(id).copied().unwrap_or(1),
                view.dur_ms,
                view.cost_ms,
                view.exit,
                view.reason,
            ));
        }
        for group in self.diagnostics.values() {
            parts.push(format!("{} x{}", group.code, group.count));
        }
        for note in &self.fallbacks {
            parts.push(format!(
                "{} -> {} ({})",
                note.action_id, note.backend, note.reason
            ));
        }
        parts.join("|")
    }
}
