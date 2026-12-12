//! The `hobereau graph` command (HM-31; ROADMAP A.11): the compile-action
//! DAG rendered in three formats — `json` (the HM-12 `plan_json` dump),
//! `dot` (the HM-12 `plan_dot` Graphviz dump) and `mermaid` (a new
//! deterministic `flowchart TD` render this module owns). The graph is
//! the plan-side action graph, so the command invokes zero tools (the
//! §5.4 seam stays idle; the same graph `build` schedules).

use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;
use std::sync::Arc;

use clap::ValueEnum;
use hbr_graph::{ActionGraph, plan_dot, plan_json};

use crate::error::{CliError, CliResult};
use crate::pipeline::{self, Pipeline};

/// The graph render formats (HM-31 scope `graph --format dot|json|
/// mermaid`).
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphFormat {
    /// The Graphviz DOT dump (`plan_dot`).
    Dot,
    /// The JSON dump (`plan_json`), embedded as a JSON object.
    Json,
    /// The deterministic Mermaid `flowchart TD` render.
    Mermaid,
}

impl GraphFormat {
    /// The stable format tag the JSON summary carries.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            GraphFormat::Dot => "dot",
            GraphFormat::Json => "json",
            GraphFormat::Mermaid => "mermaid",
        }
    }
}

/// Renders the DAG as a deterministic Mermaid `flowchart TD`: nodes are
/// numbered in sorted id order (a mermaid node id carries no colons —
/// only the label does) and labeled `<id><br/><kind>`; edges are the
/// sorted `(dependency, dependent)` pairs, the `plan_dot` edge order.
/// Quotation marks and backslashes in labels are escaped.
///
/// # Errors
///
/// [`CliError::Failure`] rides the graph validation errors (planning
/// fails closed on an invalid DAG).
pub fn plan_mermaid(graph: &ActionGraph) -> CliResult<String> {
    graph
        .validate()
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let mut actions: Vec<&Arc<dyn hbr_graph::Action>> = graph.actions().iter().collect();
    actions.sort_by_key(|action| action.id().to_string());
    let numbers: BTreeMap<String, usize> = actions
        .iter()
        .enumerate()
        .map(|(index, action)| (action.id().to_string(), index))
        .collect();
    let mut out = String::from("flowchart TD\n");
    for (index, action) in actions.iter().enumerate() {
        let label = format!(
            "{}<br/>{}",
            escape_mermaid(action.id().as_str()),
            escape_mermaid(action.kind().as_str())
        );
        let _ = writeln!(out, "  n{index}[\"{label}\"]");
    }
    let mut edges: Vec<(String, String)> = Vec::new();
    for action in graph.actions() {
        for dep in action.deps() {
            edges.push((dep.to_string(), action.id().to_string()));
        }
    }
    edges.sort();
    for (dep, dependent) in &edges {
        let dep_index = numbers[dep];
        let dependent_index = numbers[dependent];
        let _ = writeln!(out, "  n{dep_index} --> n{dependent_index}");
    }
    Ok(out)
}

/// Escapes the two characters a Mermaid quoted label cannot carry raw.
fn escape_mermaid(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `hobereau graph [--format dot|json|mermaid]` (HM-31 scope): renders
/// the plan-side compile-action DAG in the requested format. The JSON
/// summary is `{command, format, graph}` — the JSON format embeds the
/// HM-12 plan dump as an object, the text formats carry the render as a
/// string. Zero tool invocations (plan-side, like `plan --dry-run`).
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the project, probe or
/// graph cannot be built; [`CliError::Failure`] rides the render errors.
pub fn graph(pipeline: &Pipeline, format: GraphFormat) -> CliResult<serde_json::Value> {
    let context = pipeline::prepare(pipeline)?;
    let (graph, _, _) = pipeline::compile_graph(
        pipeline,
        &context,
        Arc::clone(&pipeline.driver),
        &BTreeMap::new(),
    )?;
    let rendered = match format {
        GraphFormat::Json => {
            let dump = plan_json(&graph).map_err(|error| CliError::Failure(error.diagnostic()))?;
            serde_json::from_str(&dump).map_err(|error| CliError::Orchestration {
                detail: format!("the plan dump does not re-parse: {error}"),
            })?
        }
        GraphFormat::Dot => serde_json::Value::String(
            plan_dot(&graph).map_err(|error| CliError::Failure(error.diagnostic()))?,
        ),
        GraphFormat::Mermaid => serde_json::Value::String(plan_mermaid(&graph)?),
    };
    Ok(serde_json::json!({
        "command": "graph",
        "format": format.as_str(),
        "graph": rendered,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder, KeyPreimage};
    use hbr_diag::Diagnostic;
    use hbr_graph::{ActionId, ActionInput, ActionOutput, ExecCtx, OutputSlot};

    /// A minimal test action: static key, no inputs, one output, fixed
    /// payload.
    struct StubAction {
        id: ActionId,
        preimage: KeyPreimage,
        producer: Option<ActionId>,
        output: &'static str,
    }

    impl StubAction {
        fn new(id: &str, producer: Option<&str>, output: &'static str) -> Self {
            let preimage = KeyBuilder::new(Domain::Clang)
                .toolchain_fingerprint("t")
                .arg(ArgToken::lit("clang"))
                .build();
            StubAction {
                id: ActionId::new(id).expect("valid id"),
                preimage,
                producer: producer.map(|producer| ActionId::new(producer).expect("valid id")),
                output,
            }
        }
    }

    impl hbr_graph::Action for StubAction {
        fn id(&self) -> ActionId {
            self.id.clone()
        }

        fn kind(&self) -> hbr_graph::ActionKind {
            hbr_graph::ActionKind::Compile
        }

        fn key(&self) -> ActionKey {
            ActionKey::of(&self.preimage)
        }

        fn preimage(&self) -> Option<KeyPreimage> {
            Some(self.preimage.clone())
        }

        fn deps(&self) -> &[ActionId] {
            self.producer.as_slice()
        }

        fn inputs(&self) -> Vec<ActionInput> {
            self.producer
                .clone()
                .map(|producer| {
                    vec![ActionInput::Output {
                        action: producer,
                        slot: 0,
                    }]
                })
                .unwrap_or_default()
        }

        fn outputs(&self) -> Vec<OutputSlot> {
            vec![OutputSlot::new(0, self.output).expect("slot")]
        }

        fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
            Ok(ActionOutput {
                payload: b"stub".to_vec(),
            })
        }
    }

    /// The mermaid render numbers nodes in sorted id order and renders
    /// the dependency edges as `n<dep> --> n<dependent>` — the pure
    /// renderer's contract, pinned with a two-action producer/dependent
    /// graph (the fixture graph in the golden test has no edges).
    #[test]
    fn plan_mermaid_numbers_nodes_and_renders_edges_sorted() {
        let mut graph = ActionGraph::default();
        graph
            .add(
                Arc::new(StubAction::new("clang:zeta.c", None, "build/zeta.o"))
                    as Arc<dyn hbr_graph::Action>,
            )
            .expect("added");
        graph
            .add(Arc::new(StubAction::new(
                "clang:alpha.c",
                Some("clang:zeta.c"),
                "build/alpha.o",
            )) as Arc<dyn hbr_graph::Action>)
            .expect("added");
        let rendered = plan_mermaid(&graph).expect("renders");
        let expected = "flowchart TD\n  n0[\"clang:alpha.c<br/>compile\"]\n  n1[\"clang:zeta.c<br/>compile\"]\n  n1 --> n0\n";
        assert_eq!(
            rendered, expected,
            "nodes sorted by id, edge dep → dependent"
        );
    }
}
