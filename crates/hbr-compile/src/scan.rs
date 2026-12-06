//! The explicit-module scan graph (docs/ARCHITECTURE.md §12 HM-09): the
//! `swift-frontend -frontend -scan-dependencies` JSON parsed into a
//! [`ModuleScanGraph`], topologically scheduled into waves, with cycles
//! failing closed as `HBR-0605` (A2).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::error::{CompileError, CompileResult};

/// One module of the scan output: its name, source files and the modules
/// it depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleScanNode {
    /// The module name (`"HelloCore"`).
    pub name: String,
    /// The module's source files (as the scanner reported them).
    pub source_files: Vec<String>,
    /// The modules this one depends on, normalized to sorted unique names.
    pub depends_on: Vec<String>,
}

/// The parsed scan-dependency graph, keyed by module name. Names are
/// sorted, so iteration is deterministic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleScanGraph {
    modules: BTreeMap<String, ModuleScanNode>,
}

/// The deserialization shape of the accepted scanner-output subset: a
/// top-level `modules` array whose entries carry `name`, `sourceFiles` and
/// `dependsOn`.
#[derive(Deserialize)]
struct ScanDocument {
    modules: Vec<ScanModule>,
}

#[derive(Deserialize)]
struct ScanModule {
    name: String,
    #[serde(default, rename = "sourceFiles")]
    source_files: Vec<String>,
    #[serde(default, rename = "dependsOn")]
    depends_on: Vec<String>,
}

impl ModuleScanGraph {
    /// Rebuilds the graph from a [`ScanAction`](crate::ScanAction) payload
    /// (the canonical re-serialization `run` stores in the CAS).
    ///
    /// # Errors
    ///
    /// [`CompileError::ScanOutputInvalid`] (`HBR-0604`) when the payload is
    /// not a valid scan document.
    pub fn from_payload(payload: &[u8]) -> CompileResult<Self> {
        let text = std::str::from_utf8(payload).map_err(|e| CompileError::ScanOutputInvalid {
            detail: format!("payload is not UTF-8: {e}"),
        })?;
        parse_scan_dependencies(text)
    }

    /// The module with `name`, if the scanner reported it. Names the graph
    /// does not carry (e.g. external SDK modules) return `None`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ModuleScanNode> {
        self.modules.get(name)
    }

    /// The canonical payload form of the graph: the scanner-schema JSON
    /// with modules in name order and sorted, deduplicated
    /// `sourceFiles`/`dependsOn`. [`ScanAction`](crate::ScanAction) stores
    /// this in the CAS; [`ModuleScanGraph::from_payload`] restores it.
    #[must_use]
    pub fn to_payload(&self) -> String {
        let modules: Vec<serde_json::Value> = self
            .modules
            .values()
            .map(|node| {
                serde_json::json!({
                    "name": node.name,
                    "sourceFiles": node.source_files.iter().collect::<BTreeSet<_>>(),
                    "dependsOn": node.depends_on,
                })
            })
            .collect();
        serde_json::to_string(&serde_json::json!({ "modules": modules }))
            .unwrap_or_else(|e| format!("{{\"__invalid__\": \"{e}\"}}"))
    }

    /// The module names, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.modules.keys().map(String::as_str).collect()
    }

    /// The number of modules the scanner reported.
    #[must_use]
    pub fn len(&self) -> usize {
        self.modules.len()
    }

    /// `true` when the scanner reported no modules.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// Schedules the graph into topological waves (A2: "The module scan
    /// graph is topologically scheduled"): a wave lists every module whose
    /// internal dependencies all live in earlier waves; modules are
    /// name-sorted within a wave, so the schedule is deterministic.
    /// References to names outside the graph (external SDK modules) do not
    /// participate in the schedule.
    ///
    /// # Errors
    ///
    /// [`CompileError::ScanCycle`] (`HBR-0605`) when the internal graph has
    /// a dependency cycle; the diagnostic renders the cycle path.
    pub fn waves(&self) -> CompileResult<Vec<Vec<String>>> {
        let mut remaining: BTreeSet<&str> = self.modules.keys().map(String::as_str).collect();
        let mut waves = Vec::new();
        while !remaining.is_empty() {
            let ready: Vec<String> = remaining
                .iter()
                .filter(|name| {
                    self.modules[**name]
                        .depends_on
                        .iter()
                        .all(|dep| !remaining.contains(dep.as_str()))
                })
                .map(|name| (*name).to_owned())
                .collect();
            if ready.is_empty() {
                return Err(CompileError::ScanCycle {
                    cycle: find_cycle(&self.modules, &remaining),
                });
            }
            for name in &ready {
                remaining.remove(name.as_str());
            }
            waves.push(ready);
        }
        Ok(waves)
    }
}

/// Finds one concrete cycle among `remaining` (the Kahn leftovers) by
/// depth-first search in sorted order, rendering it `a -> b -> a`.
fn find_cycle<'a>(
    modules: &'a BTreeMap<String, ModuleScanNode>,
    remaining: &BTreeSet<&'a str>,
) -> String {
    // 0 = unvisited, 1 = on the DFS stack, 2 = fully explored.
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack: Vec<&str> = Vec::new();
    for start in remaining {
        if let Some(cycle) = dfs(modules, remaining, start, &mut state, &mut stack) {
            return cycle.join(" -> ");
        }
    }
    // Unreachable when waves() found no ready wave: `remaining` is then
    // non-empty and every walk either cycles or reaches a cycle.
    remaining.iter().copied().collect::<Vec<_>>().join(", ")
}

/// Depth-first search for a back edge; returns the cycle path on hit.
fn dfs<'a>(
    modules: &'a BTreeMap<String, ModuleScanNode>,
    remaining: &BTreeSet<&'a str>,
    node: &'a str,
    state: &mut BTreeMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
) -> Option<Vec<&'a str>> {
    match state.get(node) {
        Some(2) => return None,
        // Back edge to a node on the current stack: the cycle is the stack
        // slice from that node onwards, closed by returning to it.
        Some(1) => {
            let position = stack
                .iter()
                .position(|n| *n == node)
                .expect("node is in-stack");
            let mut cycle: Vec<&'a str> = stack[position..].to_vec();
            cycle.push(node);
            return Some(cycle);
        }
        _ => {}
    }
    state.insert(node, 1);
    stack.push(node);
    for dep in &modules[node].depends_on {
        if remaining.contains(dep.as_str())
            && let Some(cycle) = dfs(modules, remaining, dep.as_str(), state, stack)
        {
            return Some(cycle);
        }
    }
    stack.pop();
    state.insert(node, 2);
    None
}

/// Parses the `swift-frontend -frontend -scan-dependencies` output subset:
/// a top-level `modules` array whose entries carry `name`, `sourceFiles`
/// and `dependsOn`. `dependsOn` names are normalized to sorted, unique
/// lists; names missing from the graph are external (SDK) modules.
///
/// # Errors
///
/// [`CompileError::ScanOutputInvalid`] (`HBR-0604`) when the JSON is
/// unparseable, a module has no `name`, or a module name is duplicated.
pub fn parse_scan_dependencies(json: &str) -> CompileResult<ModuleScanGraph> {
    let document: ScanDocument =
        serde_json::from_str(json).map_err(|e| CompileError::ScanOutputInvalid {
            detail: format!("scanner JSON is unparseable: {e}"),
        })?;
    let mut modules = BTreeMap::new();
    for module in document.modules {
        if module.name.is_empty() {
            return Err(CompileError::ScanOutputInvalid {
                detail: "a module entry has an empty name".to_owned(),
            });
        }
        let depends_on: BTreeSet<String> = module.depends_on.into_iter().collect();
        let node = ModuleScanNode {
            name: module.name.clone(),
            source_files: module.source_files,
            depends_on: depends_on.into_iter().collect(),
        };
        if modules.insert(module.name.clone(), node).is_some() {
            return Err(CompileError::ScanOutputInvalid {
                detail: format!("duplicate module name: {}", module.name),
            });
        }
    }
    Ok(ModuleScanGraph { modules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_are_deterministic_and_dependencies_precede_dependents() {
        let json = r#"{"modules": [
            {"name": "b", "sourceFiles": [], "dependsOn": ["a"]},
            {"name": "a", "sourceFiles": [], "dependsOn": []},
            {"name": "c", "sourceFiles": [], "dependsOn": ["a"]}
        ]}"#;
        let graph = parse_scan_dependencies(json).expect("parses");
        let waves = graph.waves().expect("waves");
        assert_eq!(
            waves,
            vec![vec!["a".to_owned()], vec!["b".to_owned(), "c".to_owned()]]
        );
    }

    #[test]
    fn depends_on_normalizes_sorted_and_unique() {
        let json = r#"{"modules": [
            {"name": "a", "sourceFiles": [], "dependsOn": ["z", "m", "z"]}
        ]}"#;
        let graph = parse_scan_dependencies(json).expect("parses");
        assert_eq!(
            graph.get("a").expect("node").depends_on,
            vec!["m".to_owned(), "z".to_owned()]
        );
    }

    #[test]
    fn self_cycle_is_detected() {
        let json = r#"{"modules": [
            {"name": "a", "sourceFiles": [], "dependsOn": ["a"]}
        ]}"#;
        let graph = parse_scan_dependencies(json).expect("parses");
        let error = graph.waves().expect_err("self cycle");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0605");
        assert!(
            error.diagnostic().message().contains("a -> a"),
            "{}",
            error.diagnostic().message()
        );
    }
}
