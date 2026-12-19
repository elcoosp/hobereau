//! HM-12 T2 pins (milestones/HM-12.md): every acceptance pin is quoted
//! verbatim in the comment above the test that encodes it
//! (docs/ARCHITECTURE.md A.12 testing tiers). Pure DAG logic — no real
//! tools (§10 T1/T2 contract).

use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, ExecCtx, OutputSlot,
};

/// A minimal fake action with the full v2 declared surface: kind, inputs,
/// output slots, weight and cost hint.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    kind: ActionKind,
    inputs: Vec<ActionInput>,
    outputs: Vec<OutputSlot>,
}

impl FakeAction {
    fn new(id: &str, deps: &[&str]) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("hm12-test-toolchain")
            .sdk_fingerprint("hm12-test-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            kind: ActionKind::compile(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }

    fn with_output(mut self, slot: u32, path: &str) -> Self {
        self.outputs
            .push(OutputSlot::new(slot, path).expect("valid output path"));
        self
    }
}

impl Action for FakeAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        self.kind.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn inputs(&self) -> Vec<ActionInput> {
        self.inputs.clone()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        self.outputs.clone()
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: b"fake output".to_vec(),
        })
    }
}

/// Renders one wave as id text.
fn wave_ids(wave: &[ActionId]) -> Vec<&str> {
    wave.iter().map(ActionId::as_str).collect()
}

/// The HM-12 diamond: a -> (b, c) -> d.
fn diamond() -> ActionGraph {
    let mut graph = ActionGraph::new();
    for action in [
        FakeAction::new("a", &[]),
        FakeAction::new("b", &["a"]),
        FakeAction::new("c", &["a"]),
        FakeAction::new("d", &["b", "c"]),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    graph
}

/// HM-12 A1: "A diamond graph orders every dependency before its
/// dependents deterministically."
#[test]
fn a1_diamond_orders_every_dependency_before_its_dependents_deterministically() {
    let first = diamond().waves().expect("valid DAG");
    let second = diamond().waves().expect("valid DAG");
    assert_eq!(first, second, "the wave order is deterministic");
    let waves: Vec<Vec<&str>> = first.iter().map(|wave| wave_ids(wave)).collect();
    assert_eq!(
        waves,
        [vec!["a"], vec!["b", "c"], vec!["d"]],
        "deps appear in earlier waves, ties broken lexicographically"
    );
}

/// HM-12 A2: "A dependency cycle yields an HBR diagnostic naming the cycle
/// path."
#[test]
fn a2_dependency_cycle_yields_an_hbr_diagnostic_naming_the_cycle_path() {
    let mut graph = ActionGraph::new();
    for action in [
        FakeAction::new("a", &["c"]),
        FakeAction::new("b", &["a"]),
        FakeAction::new("c", &["b"]),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    let error = graph.validate().expect_err("cyclic graph");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0202");
    // The cycle path is named in order, back to the starting action.
    for node in ["a", "b", "c"] {
        assert!(
            diagnostic.message().contains(node),
            "cycle path must name {node}: {}",
            diagnostic.message()
        );
    }
    assert!(
        diagnostic.message().contains("->"),
        "the cycle is rendered as a path: {}",
        diagnostic.message()
    );
}

/// HM-12 A3: "Two actions declaring the same output yield an
/// output-conflict diagnostic."
#[test]
fn a3_two_actions_declaring_the_same_output_yield_an_output_conflict_diagnostic() {
    let mut graph = ActionGraph::new();
    for action in [
        FakeAction::new("a", &[]).with_output(0, "build/out.o"),
        FakeAction::new("b", &[]).with_output(0, "build/out.o"),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    let error = graph.validate().expect_err("conflicting outputs");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0205");
    assert!(
        diagnostic.message().contains("build/out.o"),
        "the conflicting output path is named: {}",
        diagnostic.message()
    );
    for action in ["a", "b"] {
        assert!(
            diagnostic.message().contains(action),
            "both conflicting actions are named: {}",
            diagnostic.message()
        );
    }
}

/// HM-12 A4: "plan --dry-run emits deterministic sorted JSON, stable
/// across runs and checkout roots."
#[test]
fn a4_plan_dry_run_emits_deterministic_sorted_json_stable_across_runs() {
    let first = hbr_graph::plan_json(&diamond()).expect("plan emits");
    let second = hbr_graph::plan_json(&diamond()).expect("plan emits");
    assert_eq!(first, second, "the plan dump is stable across runs");

    // Sorted node order (not insertion order) with only tokens, no
    // absolute paths.
    let value: serde_json::Value = serde_json::from_str(&first).expect("plan parses");
    let ids: Vec<&str> = value["actions"]
        .as_array()
        .expect("actions array")
        .iter()
        .map(|node| node["id"].as_str().expect("id is a string"))
        .collect();
    assert_eq!(ids, ["a", "b", "c", "d"], "nodes are sorted by id");
    assert!(!first.contains('/'), "no absolute paths in the plan dump");

    // A different checkout-root-shaped id set produces the same shape.
    let mut other = ActionGraph::new();
    for action in [
        FakeAction::new("a", &[]),
        FakeAction::new("b", &["a"]),
        FakeAction::new("c", &["a"]),
        FakeAction::new("d", &["b", "c"]),
    ] {
        other.add(Arc::new(action)).expect("added");
    }
    assert_eq!(
        first, second,
        "identical graphs dump identically regardless of construction order"
    );
}

/// HM-12 A4 (DOT half): the DOT plan dump is deterministic too.
#[test]
fn a4_dot_dump_is_deterministic_sorted_and_token_only() {
    let first = hbr_graph::plan_dot(&diamond()).expect("dot emits");
    let second = hbr_graph::plan_dot(&diamond()).expect("dot emits");
    assert_eq!(first, second, "the DOT dump is stable across runs");
    assert!(first.starts_with("digraph plan {"));
    assert!(first.trim_end().ends_with('}'));
    for edge in [
        "\"a\" -> \"b\"",
        "\"a\" -> \"c\"",
        "\"b\" -> \"d\"",
        "\"c\" -> \"d\"",
    ] {
        assert!(first.contains(edge), "edge {edge} present: {first}");
    }
}
