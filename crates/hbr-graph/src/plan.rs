//! The deterministic plan dump (docs/ARCHITECTURE.md A.6): the full DAG as
//! sorted JSON plus a DOT rendering — the `plan --dry-run` wire formats.
//! Tokens only, never absolute paths (HM-12 A4).

use serde_json::{Map, Value};

use crate::error::GraphResult;
use crate::graph::ActionGraph;

/// Renders the whole DAG as deterministic, sorted JSON: one `actions` array
/// with nodes sorted by id, each node carrying its sorted `deps`, its
/// `key`, its declared `kind`, `outputs`, `weight` and `cost_hint`. Two
/// runs over the same graph emit byte-identical output (HM-12 A4),
/// because ids, keys, kinds and dependency sets are all stable data.
///
/// # Errors
///
/// The graph's [`ActionGraph::validate`] errors (`HBR-0201`/`HBR-0202`/
/// `HBR-0205`) — planning fails closed on an invalid DAG.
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

        let mut outputs: Vec<String> = action
            .outputs()
            .iter()
            .map(|slot| slot.path_str().to_owned())
            .collect();
        outputs.sort();
        let outputs: Vec<Value> = outputs.into_iter().map(Value::String).collect();

        let weight = action.weight();
        let mut node = Map::new();
        node.insert("cost_hint_ms".to_owned(), Value::from(action.cost_hint()));
        node.insert("deps".to_owned(), Value::Array(deps));
        node.insert("id".to_owned(), Value::String(action.id().to_string()));
        node.insert("key".to_owned(), Value::String(action.key().to_string()));
        node.insert("kind".to_owned(), Value::String(action.kind().to_string()));
        node.insert("outputs".to_owned(), Value::Array(outputs));
        node.insert(
            "weight".to_owned(),
            serde_json::json!({"cpu": weight.cpu, "mem_mb": weight.mem_mb}),
        );
        actions.push((action.id().to_string(), Value::Object(node)));
    }
    // Nodes sorted by id: `plan --dry-run` output is stable across runs.
    actions.sort_by(|a, b| a.0.cmp(&b.0));

    // HM-41 A2: the plan lists the dynamic expansion points (sorted, the
    // same stability contract as the nodes — the same graph renders the
    // same bytes on every run).
    let expansion_points: Vec<Value> = graph
        .expansion_points()
        .into_iter()
        .map(|id| Value::String(id.to_string()))
        .collect();

    let mut root = Map::new();
    root.insert(
        "actions".to_owned(),
        Value::Array(actions.into_iter().map(|(_, node)| node).collect()),
    );
    root.insert(
        "expansion_points".to_owned(),
        Value::Array(expansion_points),
    );
    Ok(serde_json::to_string_pretty(&Value::Object(root))
        .expect("a plain-string plan document cannot fail to serialize"))
}

/// Renders the whole DAG as Graphviz DOT: one `digraph plan` with nodes
/// sorted by id (labeled with the declared kind) and edges in
/// `(dependency, dependent)` sorted order. Deterministic like
/// [`plan_json`] (HM-12 A4); ids are DOT-quoted with backslash and quote
/// escaping.
///
/// # Errors
///
/// The graph's [`ActionGraph::validate`] errors — planning fails closed on
/// an invalid DAG.
pub fn plan_dot(graph: &ActionGraph) -> GraphResult<String> {
    graph.validate()?;

    let mut lines: Vec<String> = vec!["digraph plan {".to_owned()];
    for action in graph.actions() {
        lines.push(format!(
            "  {} [kind={}];",
            quote_dot(action.id().as_str()),
            quote_dot(action.kind().as_str())
        ));
    }
    let mut edges: Vec<(String, String)> = Vec::new();
    for action in graph.actions() {
        for dep in action.deps() {
            edges.push((dep.to_string(), action.id().to_string()));
        }
    }
    edges.sort();
    edges.dedup();
    for (dep, dependent) in edges {
        lines.push(format!(
            "  {} -> {};",
            quote_dot(&dep),
            quote_dot(&dependent)
        ));
    }
    lines.push("}".to_owned());
    Ok(lines.join("\n"))
}

/// Quotes and escapes a DOT identifier: identifiers may contain colons and
/// spaces, so they always render inside double quotes with the two DOT
/// escapable characters (`\` and `"`) escaped.
fn quote_dot(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for ch in text.chars() {
        if ch == '\\' || ch == '"' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_identifiers_escape_backslash_and_quote() {
        assert_eq!(quote_dot("a:b"), "\"a:b\"");
        assert_eq!(quote_dot("a\\b\"c"), "\"a\\\\b\\\"c\"");
    }
}
