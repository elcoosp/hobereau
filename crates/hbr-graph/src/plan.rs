//! The deterministic plan dump (docs/ARCHITECTURE.md §5.3): the full DAG as
//! sorted JSON, the `plan --dry-run` wire format.

use serde_json::{Map, Value};

use crate::error::GraphResult;
use crate::graph::ActionGraph;

/// Renders the whole DAG as deterministic, sorted JSON: one `actions` array
/// with nodes sorted by id, each node carrying its sorted `deps` and its
/// `key`. Two runs over the same graph emit byte-identical output
/// (HM-04 A3), because ids, keys and dependency sets are all stable data.
///
/// # Errors
///
/// The graph's [`ActionGraph::validate`] errors (`HBR-0201`/`HBR-0202`) —
/// planning fails closed on an invalid DAG.
///
/// # Panics
///
/// Panics only if `serde_json` fails to serialize plain strings, which
/// cannot happen in practice.
pub fn plan_json(graph: &ActionGraph) -> GraphResult<String> {
    graph.validate()?;

    let mut actions: Vec<(String, Value)> = Vec::with_capacity(graph.len());
    for action in graph.actions() {
        let mut deps: Vec<String> = action.deps().iter().map(ToString::to_string).collect();
        deps.sort();
        let deps: Vec<Value> = deps.into_iter().map(Value::String).collect();

        let mut node = Map::new();
        node.insert("deps".to_owned(), Value::Array(deps));
        node.insert("id".to_owned(), Value::String(action.id().to_string()));
        node.insert("key".to_owned(), Value::String(action.key().to_string()));
        actions.push((action.id().to_string(), Value::Object(node)));
    }
    // Nodes sorted by id: `plan --dry-run` output is stable across runs.
    actions.sort_by(|a, b| a.0.cmp(&b.0));

    let mut root = Map::new();
    root.insert(
        "actions".to_owned(),
        Value::Array(actions.into_iter().map(|(_, node)| node).collect()),
    );
    Ok(serde_json::to_string_pretty(&Value::Object(root))
        .expect("a plain-string plan document cannot fail to serialize"))
}
