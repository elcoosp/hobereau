//! Property tests for the DAG invariants of `ActionGraph` (HM-12 A2):
//! the topological wave order is valid for every acyclic graph and every
//! cyclic graph is rejected with a genuine cycle path.
//!
//! Invariant (quoted verbatim from the slice brief):
//! "(a) hbr-graph: the topological order is always valid for any random
//! DAG and any cycle is detected."
//!
//! No new dependency: a deterministic `SplitMix64` enumerator plus an
//! independent DFS cycle oracle in this file. Every generated graph is
//! rebuilt from its seed, so a failure is replayed by the printed seed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_graph::{Action, ActionGraph, ActionId, ActionKind, ActionOutput, ExecCtx, GraphError};

/// Deterministic `SplitMix64` generator (fixed seed per test case).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0);
        let bound = u64::try_from(n).expect("small bound");
        usize::try_from(self.next() % bound).expect("remainder fits usize")
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("property-toolchain")
        .sdk_fingerprint("property-sdk")
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// An inert fake action: only planned, never run.
struct PlannedAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl PlannedAction {
    fn new(id: String, deps: Vec<String>) -> Self {
        PlannedAction {
            id: ActionId::new(id).expect("valid id"),
            key: key_for("fake"),
            deps: deps
                .into_iter()
                .map(|dep| ActionId::new(dep).expect("valid dep id"))
                .collect(),
        }
    }
}

impl Action for PlannedAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, hbr_diag::Diagnostic> {
        unreachable!("planned actions are never run in these tests");
    }
}

fn graph_from(nodes: &[String], edges: &BTreeMap<String, Vec<String>>) -> ActionGraph {
    let mut graph = ActionGraph::new();
    for id in nodes {
        let deps = edges.get(id).cloned().unwrap_or_default();
        graph
            .add(Arc::new(PlannedAction::new(id.clone(), deps)))
            .expect("unique ids are added");
    }
    graph
}

/// Rebuilds the same graph in a shuffled insertion order.
fn graph_from_shuffled(
    nodes: &[String],
    edges: &BTreeMap<String, Vec<String>>,
    rng: &mut Rng,
) -> ActionGraph {
    let mut order = nodes.to_vec();
    for i in (1..order.len()).rev() {
        let j = rng.below(i + 1);
        order.swap(i, j);
    }
    graph_from(&order, edges)
}

/// Independent oracle: does the edge set contain a directed cycle?
/// `edges[u]` contains the dependencies of `u` (`u -> dep`).
fn has_cycle(nodes: &[String], edges: &BTreeMap<String, Vec<String>>) -> bool {
    fn visit(
        node: &str,
        edges: &BTreeMap<String, Vec<String>>,
        state: &mut BTreeMap<String, u8>,
    ) -> bool {
        match state.get(node).copied().unwrap_or(0) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        state.insert(node.to_owned(), 1);
        if let Some(deps) = edges.get(node) {
            for dep in deps {
                if visit(dep, edges, state) {
                    return true;
                }
            }
        }
        state.insert(node.to_owned(), 2);
        false
    }
    let mut state = BTreeMap::new();
    nodes.iter().any(|node| visit(node, edges, &mut state))
}

/// Asserts the wave order contract: every id appears exactly once, every
/// dependency is in a strictly earlier wave, and each wave is sorted.
fn assert_waves_contract(
    graph: &ActionGraph,
    nodes: &[String],
    edges: &BTreeMap<String, Vec<String>>,
) {
    let waves = graph.waves().expect("an acyclic graph waves");
    let mut position: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, wave) in waves.iter().enumerate() {
        let ids: Vec<&str> = wave.iter().map(ActionId::as_str).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted, "wave {index} is sorted");
        for id in ids {
            assert!(
                position.insert(id, index).is_none(),
                "id {id} appears exactly once"
            );
        }
    }
    assert_eq!(position.len(), nodes.len(), "every action is scheduled");
    for node in nodes {
        for dep in edges.get(node).map_or(&[][..], Vec::as_slice) {
            assert!(
                position[dep.as_str()] < position[node.as_str()],
                "dependency {dep} of {node} must settle in an earlier wave"
            );
        }
    }
}

/// The cycle text names a genuine cycle in edge order: consecutive ids are
/// dependency edges (`u` depends on `v`), the path closes, and no id
/// repeats inside the path.
fn assert_cycle_text(nodes: &[String], edges: &BTreeMap<String, Vec<String>>, text: &str) {
    let path: Vec<&str> = text.split(" -> ").collect();
    assert!(path.len() >= 2, "cycle path has at least two nodes: {text}");
    assert_eq!(path.first(), path.last(), "cycle closes: {text}");
    let inner = &path[..path.len() - 1];
    let unique: BTreeSet<&str> = inner.iter().copied().collect();
    assert_eq!(unique.len(), inner.len(), "cycle has no repeat: {text}");
    for pair in path.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        assert!(nodes.iter().any(|node| node == from), "known node {from}");
        assert!(
            edges
                .get(from)
                .is_some_and(|deps| deps.iter().any(|dep| dep == to)),
            "{from} must depend on {to} in cycle {text}"
        );
    }
}

#[test]
fn every_random_graph_validates_exactly_when_acyclic() {
    let mut cases = 0usize;
    let mut acyclic_cases = 0usize;
    for seed in 1..=2000u64 {
        let mut rng = Rng::new(seed);
        let node_count = 1 + rng.below(8);
        let nodes: Vec<String> = (0..node_count).map(|i| format!("n{i}")).collect();
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for node in &nodes {
            let mut deps = Vec::new();
            for candidate in &nodes {
                if rng.chance(30) {
                    deps.push(candidate.clone());
                }
            }
            edges.insert(node.clone(), deps);
        }
        let graph = graph_from(&nodes, &edges);
        let cyclic = has_cycle(&nodes, &edges);
        let validated = graph.validate();
        if cyclic {
            match validated {
                Err(GraphError::Cycle { cycle }) => {
                    assert_cycle_text(&nodes, &edges, &cycle);
                }
                other => {
                    panic!("seed {seed}: cyclic graph must be rejected with a cycle, got {other:?}")
                }
            }
            assert!(
                matches!(graph.waves(), Err(GraphError::Cycle { .. })),
                "seed {seed}: waves() must reject the same cyclic graph"
            );
        } else {
            assert!(
                validated.is_ok(),
                "seed {seed}: acyclic graph must validate: {validated:?}"
            );
            assert_waves_contract(&graph, &nodes, &edges);
            acyclic_cases += 1;
        }
        cases += 1;
    }
    assert_eq!(cases, 2000);
    assert!(acyclic_cases > 100, "the enumerator covers acyclic graphs");
}

#[test]
fn random_dags_always_wave_in_a_valid_deterministic_order() {
    let mut cases = 0usize;
    for seed in 1..=1000u64 {
        let mut rng = Rng::new(0xD00D_0000 ^ seed);
        let node_count = 1 + rng.below(30);
        let nodes: Vec<String> = (0..node_count).map(|i| format!("action-{i:02}")).collect();
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (i, node) in nodes.iter().enumerate() {
            let mut deps = Vec::new();
            for candidate in &nodes[..i] {
                if rng.chance(20) {
                    deps.push(candidate.clone());
                }
            }
            if !deps.is_empty() && rng.chance(20) {
                // Duplicate dependency entries are tolerated by Kahn's pass.
                let duplicate = deps[rng.below(deps.len())].clone();
                deps.push(duplicate);
            }
            edges.insert(node.clone(), deps);
        }
        let graph = graph_from(&nodes, &edges);
        assert!(
            graph.validate().is_ok(),
            "seed {seed}: construction-only DAG validates"
        );
        assert_waves_contract(&graph, &nodes, &edges);
        let expected = graph.waves().expect("waves");
        assert_eq!(
            graph.waves().expect("waves"),
            expected,
            "seed {seed}: waves are deterministic"
        );
        let mut order_rng = Rng::new(0x5EED_0000 ^ seed);
        let shuffled = graph_from_shuffled(&nodes, &edges, &mut order_rng);
        assert_eq!(
            shuffled.waves().expect("waves"),
            expected,
            "seed {seed}: wave order is independent of insertion order"
        );
        cases += 1;
    }
    assert_eq!(cases, 1000);
}

#[test]
fn self_loops_are_detected_and_named() {
    let nodes = vec!["solo".to_owned()];
    let edges = BTreeMap::from([("solo".to_owned(), vec!["solo".to_owned()])]);
    let graph = graph_from(&nodes, &edges);
    match graph.validate() {
        Err(GraphError::Cycle { cycle }) => {
            assert_eq!(cycle, "solo -> solo");
            assert_cycle_text(&nodes, &edges, &cycle);
        }
        other => panic!("a self-loop must be a cycle, got {other:?}"),
    }
}

#[test]
fn all_four_node_digraphs_obey_the_cycle_oracle_and_wave_contract() {
    let nodes: Vec<String> = (0..4).map(|i| format!("v{i}")).collect();
    let mut pairs = Vec::new();
    for from in &nodes {
        for to in &nodes {
            pairs.push((from.clone(), to.clone()));
        }
    }
    assert_eq!(pairs.len(), 16);
    let mut tested = 0usize;
    let mut cyclic = 0usize;
    // Every subset of the 16 possible self- and non-self edges (65536 graphs).
    for mask in 0..(1u32 << 16) {
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for node in &nodes {
            edges.insert(node.clone(), Vec::new());
        }
        for (bit, (from, to)) in pairs.iter().enumerate() {
            if mask & (1 << bit) != 0 {
                edges.get_mut(from).expect("inserted").push(to.clone());
            }
        }
        let graph = graph_from(&nodes, &edges);
        if has_cycle(&nodes, &edges) {
            assert!(
                matches!(graph.validate(), Err(GraphError::Cycle { .. })),
                "mask {mask}: cycle must be rejected"
            );
            cyclic += 1;
        } else {
            assert!(
                graph.validate().is_ok(),
                "mask {mask}: acyclic graph must validate"
            );
            assert_waves_contract(&graph, &nodes, &edges);
        }
        tested += 1;
    }
    assert_eq!(tested, 65536);
    assert!(cyclic > 1500, "both outcomes are covered ({cyclic} cyclic)");
}
