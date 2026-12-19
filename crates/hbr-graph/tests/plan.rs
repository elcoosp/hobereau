//! HM-04 graph-construction and plan-dump contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pin (A3): "plan --dry-run emits deterministic sorted JSON, stable
//! across runs." Also pins the §5.3 DAG invariants (duplicate ids, unknown
//! deps, cycles) behind HBR-0201/0202.

use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_graph::{Action, ActionGraph, ActionId, ActionOutput, ExecCtx, plan_json};

fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("plan-test-toolchain")
        .sdk_fingerprint("plan-test-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// An inert fake action: it is only ever planned, never run.
struct PlannedAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl PlannedAction {
    fn new(id: &str, deps: &[&str]) -> Self {
        PlannedAction {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
        }
    }
}

impl Action for PlannedAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> hbr_graph::ActionKind {
        hbr_graph::ActionKind::compile()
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

fn diamond() -> ActionGraph {
    let mut graph = ActionGraph::new();
    for action in [
        PlannedAction::new("sink", &["left", "right"]),
        PlannedAction::new("root", &[]),
        PlannedAction::new("right", &["root"]),
        PlannedAction::new("left", &["root"]),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    graph
}

#[test]
fn duplicate_action_ids_are_hbr_0201() {
    let mut graph = ActionGraph::new();
    graph
        .add(Arc::new(PlannedAction::new("a", &[])))
        .expect("first a");
    let error = graph
        .add(Arc::new(PlannedAction::new("a", &[])))
        .expect_err("duplicate id");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0201");
    assert!(
        error.to_string().contains("duplicate action id a"),
        "the duplicate id is named: {error}"
    );
}

#[test]
fn empty_action_ids_are_rejected() {
    let error = ActionId::new("").expect_err("empty id");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0201");
}

#[test]
fn cycles_are_hbr_0202_and_name_the_cycle_path() {
    let mut graph = ActionGraph::new();
    for action in [
        PlannedAction::new("a", &["c"]),
        PlannedAction::new("b", &["a"]),
        PlannedAction::new("c", &["b"]),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    let error = graph.validate().expect_err("cycle");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0202");
    let text = error.to_string();
    // HM-12 A2 supersedes the v1 sorted-members rendering: the diagnostic
    // names the cycle path in edge order, back to its start.
    assert!(
        text.contains("a -> c -> b -> a"),
        "the cycle is named as a path: {text}"
    );
}

#[test]
fn waves_are_topological_and_sorted_within_a_wave() {
    let graph = diamond();
    let waves = graph.waves().expect("DAG");
    assert_eq!(
        waves,
        vec![
            vec![ActionId::new("root").expect("id")],
            vec![
                ActionId::new("left").expect("id"),
                ActionId::new("right").expect("id")
            ],
            vec![ActionId::new("sink").expect("id")],
        ],
        "one wave per topological level, sorted by id"
    );
}

#[test]
fn a3_plan_json_is_deterministic_sorted_and_stable_across_runs() {
    let first = plan_json(&diamond()).expect("plan emits");
    let second = plan_json(&diamond()).expect("plan emits again");
    assert_eq!(first, second, "A3: stable across runs");

    let value: serde_json::Value = serde_json::from_str(&first).expect("valid JSON");
    let actions = value["actions"].as_array().expect("actions array");
    assert_eq!(actions.len(), 4, "one node per action");

    let ids: Vec<&str> = actions
        .iter()
        .map(|node| node["id"].as_str().expect("id is a string"))
        .collect();
    assert_eq!(
        ids,
        vec!["left", "right", "root", "sink"],
        "nodes sorted by id"
    );

    let sink = actions
        .iter()
        .find(|node| node["id"] == "sink")
        .expect("sink node");
    let deps: Vec<&str> = sink["deps"]
        .as_array()
        .expect("deps array")
        .iter()
        .map(|d| d.as_str().expect("dep is a string"))
        .collect();
    assert_eq!(deps, vec!["left", "right"], "deps are sorted");
    assert!(
        sink["key"]
            .as_str()
            .expect("key is a string")
            .starts_with("hbr:v1:"),
        "the node carries its action key"
    );
}

#[test]
fn a3_plan_json_matches_its_golden_fixture() {
    let rendered = format!("{}\n", plan_json(&diamond()).expect("plan emits"));
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/plan_diamond.json");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().expect("golden dir parent")).expect("golden dir");
        std::fs::write(&path, &rendered).expect("golden file is writable");
        return;
    }
    let golden = std::fs::read_to_string(&path)
        .expect("golden file exists; refresh with HBR_UPDATE_GOLDENS=1");
    assert_eq!(rendered, golden, "plan JSON must be golden-stable");
}

#[test]
fn a3_plan_of_an_invalid_graph_fails_closed() {
    let mut cyclic = ActionGraph::new();
    for action in [
        PlannedAction::new("a", &["b"]),
        PlannedAction::new("b", &["a"]),
    ] {
        cyclic.add(Arc::new(action)).expect("added");
    }
    let error = plan_json(&cyclic).expect_err("cyclic graph cannot be planned");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0202");

    let mut with_ghost = ActionGraph::new();
    with_ghost
        .add(Arc::new(PlannedAction::new("a", &["ghost"])))
        .expect("added");
    let error = plan_json(&with_ghost).expect_err("unknown dep cannot be planned");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0201");
}
