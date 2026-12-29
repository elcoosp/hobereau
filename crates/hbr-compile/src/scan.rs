//! The explicit-module scan graph (HM-42; the v1-heritage seam of
//! docs/ARCHITECTURE.md §12 HM-09): the `swift-frontend -frontend
//! -scan-dependencies` JSON parsed into a [`ModuleScanGraph`], topologically
//! scheduled into waves, with cycles failing closed as `HBR-0605` (A2).
//!
//! Two scanner schemas are accepted (the plan's risk row: "Scan JSON
//! schema shifts across Swift versions | capability probe and fixtures per
//! toolchain"):
//!
//! 1. The real serializer shape (swiftlang/swift
//!    `lib/DependencyScan/DependencyScanJSON.cpp`, SWIFTSCAN 2.4): the
//!    `modules` array carries kind-id objects — `{"swift": name}`,
//!    `{"swiftPrebuiltExternal": name}`, `{"clang": name}` — alternating
//!    with description objects (`modulePath`, `sourceFiles`,
//!    `directDependencies`, `details`); `directDependencies` entries are
//!    kind-id objects again (plain names are tolerated as the legacy
//!    rendering). The kind labels map to the plan's five module kinds
//!    (HM-42 Scope in): `swift`, `swiftPrebuiltExternal`, `clang`,
//!    `swiftPlaceholder`, `swiftSource` — the scanner emits the first
//!    three (`SwiftInterface` and `SwiftSource` modules both ride the `swift`
//!    label; the placeholder and source labels are accepted for
//!    forward compatibility and never scheduled as actions today).
//! 2. The v1-heritage subset (`{"modules": [{"name", "sourceFiles",
//!    "dependsOn"}]}`), whose kind defaults to [`ScanModuleKind::Swift`] —
//!    the v1 pins keep parsing unchanged.
//!
//! Everything else fails closed: an unknown kind label is `HBR-0615`
//! (`ScanKindUnknown`), a malformed module entry is `HBR-0604`
//! (`ScanOutputInvalid`).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::error::{CompileError, CompileResult};

/// The byte cap for the scanner JSON (16 MiB).
const MAX_SCAN_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Refuses a scan document past [`MAX_SCAN_JSON_BYTES`], naming the
/// parse limit.
fn check_scan_json_size(json: &str) -> CompileResult<()> {
    if json.len() > MAX_SCAN_JSON_BYTES {
        return Err(CompileError::ScanOutputInvalid {
            detail: format!(
                "the scan document is {} bytes over the {MAX_SCAN_JSON_BYTES}-byte parse limit",
                json.len() - MAX_SCAN_JSON_BYTES
            ),
        });
    }
    Ok(())
}

/// The plan's five module kinds (HM-42 Scope in: "swift,
/// swiftPrebuiltExternal, clang, swiftPlaceholder, swiftSource").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanModuleKind {
    /// A swift module built from source (`swift` in the scanner JSON; the
    /// scanner's `SwiftInterface` and `SwiftSource` kinds both ride it).
    Swift,
    /// A prebuilt swift module consumed through its interface
    /// (`swiftPrebuiltExternal` in the scanner JSON).
    SwiftPrebuiltExternal,
    /// A clang module built into a `.pcm` (`clang` in the scanner JSON).
    Clang,
    /// A placeholder module standing in for a prebuilt external
    /// (`swiftPlaceholder`; accepted label, never scheduled today).
    SwiftPlaceholder,
    /// A module dependency provided as source code and compiled with the
    /// importing translation unit (`swiftSource`; accepted label, no
    /// separate action today).
    SwiftSource,
}

impl ScanModuleKind {
    /// The canonical JSON label the scanner emits for this kind (the
    /// `writeEncodedModuleIdJSONValue` mapping in swift's
    /// `DependencyScanJSON.cpp`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ScanModuleKind::Swift => "swift",
            ScanModuleKind::SwiftPrebuiltExternal => "swiftPrebuiltExternal",
            ScanModuleKind::Clang => "clang",
            ScanModuleKind::SwiftPlaceholder => "swiftPlaceholder",
            ScanModuleKind::SwiftSource => "swiftSource",
        }
    }

    /// Parses a kind label; `None` for labels outside the plan's five-kind
    /// set (the caller fails closed as `HBR-0615`).
    #[must_use]
    pub fn parse_label(label: &str) -> Option<Self> {
        match label {
            "swift" => Some(ScanModuleKind::Swift),
            "swiftPrebuiltExternal" => Some(ScanModuleKind::SwiftPrebuiltExternal),
            "clang" => Some(ScanModuleKind::Clang),
            "swiftPlaceholder" => Some(ScanModuleKind::SwiftPlaceholder),
            "swiftSource" => Some(ScanModuleKind::SwiftSource),
            _ => None,
        }
    }
}

impl std::fmt::Display for ScanModuleKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// One module of the scan output: its kind, name, source files, the
/// modules it depends on, and the per-kind scan details the action
/// builders consume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleScanNode {
    /// The module's kind (HM-42: the plan's five kinds).
    pub kind: ScanModuleKind,
    /// The module name (`"HelloCore"`).
    pub name: String,
    /// The module's source files (as the scanner reported them).
    pub source_files: Vec<String>,
    /// The modules this one depends on, normalized to sorted unique names.
    pub depends_on: Vec<String>,
    /// The module's compiled product path (`modulePath`), when the scanner
    /// recorded one; the interface-digest key input of prebuilt externals.
    pub module_path: Option<String>,
    /// The clang module map (`details.clang.moduleMapPath`), a PCM key
    /// input.
    pub module_map_path: Option<String>,
    /// The recorded clang invocation (`details.clang.commandLine`) the PCM
    /// build replays; empty for non-clang modules.
    pub command_line: Vec<String>,
}

/// The parsed scan-dependency graph, keyed by module name. Names are
/// sorted, so iteration is deterministic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleScanGraph {
    modules: BTreeMap<String, ModuleScanNode>,
}

/// The loose deserialization shape: the `modules` array items are inspected
/// one by one (heritage entries carry `name`; real-schema entries are
/// kind-id and description objects).
#[derive(Deserialize)]
struct ScanDocument {
    #[serde(default)]
    modules: Vec<serde_json::Value>,
}

impl ModuleScanGraph {
    /// Builds a graph from pre-normalized nodes (the module table's merge
    /// of several targets' scans, HM-42).
    #[must_use]
    pub(crate) fn from_nodes(modules: BTreeMap<String, ModuleScanNode>) -> Self {
        ModuleScanGraph { modules }
    }

    /// The parsed node map, in name order (the module table merges it
    /// across targets).
    #[must_use]
    pub(crate) fn nodes(&self) -> &BTreeMap<String, ModuleScanNode> {
        &self.modules
    }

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
    /// `sourceFiles`/`dependsOn`, the kind and the per-kind scan details
    /// preserved. [`ScanAction`](crate::ScanAction) stores this in the
    /// CAS; [`ModuleScanGraph::from_payload`] restores it.
    #[must_use]
    pub fn to_payload(&self) -> String {
        let modules: Vec<serde_json::Value> = self
            .modules
            .values()
            .map(|node| {
                let mut entry = serde_json::json!({
                    "name": node.name,
                    "kind": node.kind.label(),
                    "sourceFiles": node.source_files.iter().collect::<BTreeSet<_>>(),
                    "dependsOn": node.depends_on,
                });
                if let Some(path) = &node.module_path {
                    entry["modulePath"] = serde_json::json!(path);
                }
                if let Some(map) = &node.module_map_path {
                    entry["moduleMapPath"] = serde_json::json!(map);
                }
                if !node.command_line.is_empty() {
                    entry["commandLine"] = serde_json::json!(node.command_line);
                }
                entry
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

/// Parses the `swift-frontend -frontend -scan-dependencies` output in both
/// accepted schemas (see the module docs). `dependsOn`/`directDependencies`
/// names are normalized to sorted, unique lists; names missing from the
/// graph are external (SDK) modules.
///
/// # Errors
///
/// [`CompileError::ScanOutputInvalid`] (`HBR-0604`) when the JSON is
/// unparseable, a module has no usable identity, a kind-id object has no
/// description, or a module name is duplicated;
/// [`CompileError::ScanKindUnknown`] (`HBR-0615`) when a kind label is
/// outside the plan's five-kind set.
///
/// # Panics
///
/// Only on a `serde_json` object iteration invariant that cannot break: a
/// single-key map yields its only entry on `next()` (checked by
/// `object.len() == 1`).
pub fn parse_scan_dependencies(json: &str) -> CompileResult<ModuleScanGraph> {
    check_scan_json_size(json)?;
    let document: ScanDocument =
        serde_json::from_str(json).map_err(|e| CompileError::ScanOutputInvalid {
            detail: format!("scanner JSON is unparseable: {e}"),
        })?;
    let mut modules = BTreeMap::new();
    // The pending kind-id pair: the real serializer emits an id object
    // immediately before each description object.
    let mut pending: Option<(ScanModuleKind, String)> = None;
    for item in document.modules {
        let Some(object) = item.as_object() else {
            return Err(CompileError::ScanOutputInvalid {
                detail: "a modules entry is not an object".to_owned(),
            });
        };
        if let Some(name) = heritage_name(object)? {
            // v1-heritage entry: kind defaults to swift, optionally carried
            // by the canonical payload's `kind` field.
            let kind = match object.get("kind") {
                None => ScanModuleKind::Swift,
                Some(value) => {
                    let label = value
                        .as_str()
                        .ok_or_else(|| CompileError::ScanOutputInvalid {
                            detail: "a module kind is not a string".to_owned(),
                        })?;
                    parse_kind_label(label)?
                }
            };
            let node = heritage_node(kind, name, object)?;
            insert_node(&mut modules, node)?;
            pending = None;
            continue;
        }
        // A single-key object whose key is a kind label is the id object.
        if object.len() == 1 {
            let (label, value) = object.iter().next().expect("exactly one key");
            let name = value
                .as_str()
                .ok_or_else(|| CompileError::ScanOutputInvalid {
                    detail: format!("a kind-id object for {label} carries no name string"),
                })?;
            let kind = parse_kind_label(label)?;
            pending = Some((kind, name.to_owned()));
            continue;
        }
        // Anything else is the description of the pending id object.
        let (kind, name) = pending
            .take()
            .ok_or_else(|| CompileError::ScanOutputInvalid {
                detail: "a description object has no preceding kind-id object".to_owned(),
            })?;
        let node = description_node(kind, name, object)?;
        insert_node(&mut modules, node)?;
    }
    Ok(ModuleScanGraph { modules })
}

/// Reads the identity of a v1-heritage entry (the `name` field); `Ok(None)`
/// when the entry is not heritage-shaped.
fn heritage_name(
    object: &serde_json::Map<String, serde_json::Value>,
) -> CompileResult<Option<String>> {
    let Some(value) = object.get("name") else {
        return Ok(None);
    };
    let name = value
        .as_str()
        .ok_or_else(|| CompileError::ScanOutputInvalid {
            detail: "a module entry has a non-string name".to_owned(),
        })?;
    if name.is_empty() {
        return Err(CompileError::ScanOutputInvalid {
            detail: "a module entry has an empty name".to_owned(),
        });
    }
    Ok(Some(name.to_owned()))
}

/// Builds the node of a v1-heritage entry (or a canonical payload entry):
/// `name`/`kind`/`sourceFiles`/`dependsOn` plus the additive per-kind
/// detail fields the payload carries.
fn heritage_node(
    kind: ScanModuleKind,
    name: String,
    object: &serde_json::Map<String, serde_json::Value>,
) -> CompileResult<ModuleScanNode> {
    let source_files = string_list(object.get("sourceFiles"))?;
    let depends_on: BTreeSet<String> = string_list(object.get("dependsOn"))?.into_iter().collect();
    Ok(ModuleScanNode {
        kind,
        name,
        source_files,
        depends_on: depends_on.into_iter().collect(),
        module_path: optional_string(object.get("modulePath")),
        module_map_path: optional_string(object.get("moduleMapPath")),
        command_line: string_list(object.get("commandLine"))?,
    })
}

/// Builds the node of a real-schema description object: `modulePath`,
/// `sourceFiles`, `directDependencies` and the `details` sub-object whose
/// clang arm carries `moduleMapPath` and `commandLine`.
fn description_node(
    kind: ScanModuleKind,
    name: String,
    object: &serde_json::Map<String, serde_json::Value>,
) -> CompileResult<ModuleScanNode> {
    let mut depends_on: BTreeSet<String> = BTreeSet::new();
    let direct = object
        .get("directDependencies")
        .map(string_list_value)
        .transpose()?
        .into_iter()
        .flatten();
    for dependency in direct {
        // Real-schema entries are kind-id objects; plain strings are the
        // tolerated legacy rendering. Unknown kind labels fail closed.
        match dependency {
            DependencyRef::Name(name) => {
                depends_on.insert(name);
            }
            DependencyRef::KindName(kind_label, dep_name) => {
                parse_kind_label(&kind_label)?;
                depends_on.insert(dep_name);
            }
        }
    }
    // The heritage `dependsOn` field is tolerated on descriptions too.
    for dep in string_list(object.get("dependsOn"))? {
        depends_on.insert(dep);
    }

    let mut module_map_path = None;
    let mut command_line = Vec::new();
    if let Some(details) = object.get("details") {
        let Some(details) = details.as_object() else {
            return Err(CompileError::ScanOutputInvalid {
                detail: format!("module {name} carries a non-object details field"),
            });
        };
        for (label, value) in details {
            // The accepted detail arms are the plan's five kinds; anything
            // else is schema drift and fails closed.
            let arm = parse_kind_label(label)?;
            if arm == ScanModuleKind::Clang {
                let clang = value
                    .as_object()
                    .ok_or_else(|| CompileError::ScanOutputInvalid {
                        detail: format!("module {name} carries a non-object clang details arm"),
                    })?;
                module_map_path = optional_string(clang.get("moduleMapPath"));
                command_line = string_list(clang.get("commandLine"))?;
            }
        }
    }

    Ok(ModuleScanNode {
        kind,
        name,
        source_files: string_list(object.get("sourceFiles"))?,
        depends_on: depends_on.into_iter().collect(),
        module_path: optional_string(object.get("modulePath")).filter(|p| !p.is_empty()),
        module_map_path,
        command_line,
    })
}

/// One `directDependencies` entry: a plain name or a kind-and-name pair.
enum DependencyRef {
    /// A plain module name (`"Foundation"`).
    Name(String),
    /// A kind label and the module name (`"clang"`, `"Foundation"`).
    KindName(String, String),
}

/// Reads one loose value as a dependency list: plain strings and kind-id
/// objects (single-key objects) mix.
fn string_list_value(value: &serde_json::Value) -> CompileResult<Vec<DependencyRef>> {
    let Some(items) = value.as_array() else {
        return Err(CompileError::ScanOutputInvalid {
            detail: "a dependency list is not an array".to_owned(),
        });
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(name) = item.as_str() {
            out.push(DependencyRef::Name(name.to_owned()));
            continue;
        }
        let Some(object) = item.as_object() else {
            return Err(CompileError::ScanOutputInvalid {
                detail: "a dependency entry is neither a name nor a kind-id object".to_owned(),
            });
        };
        if object.len() != 1 {
            return Err(CompileError::ScanOutputInvalid {
                detail: "a kind-id dependency entry does not carry exactly one kind key".to_owned(),
            });
        }
        let (label, value) = object.iter().next().expect("exactly one key");
        let name = value
            .as_str()
            .ok_or_else(|| CompileError::ScanOutputInvalid {
                detail: format!("a kind-id dependency entry for {label} carries no name string"),
            })?;
        out.push(DependencyRef::KindName(label.to_owned(), name.to_owned()));
    }
    Ok(out)
}

/// Reads a list-of-strings field; absent fields are empty.
fn string_list(value: Option<&serde_json::Value>) -> CompileResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(CompileError::ScanOutputInvalid {
            detail: "a string-list field is not an array".to_owned(),
        });
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err(CompileError::ScanOutputInvalid {
                detail: "a string-list field carries a non-string entry".to_owned(),
            });
        };
        out.push(text.to_owned());
    }
    Ok(out)
}

/// Reads an optional string field.
fn optional_string(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

/// Parses a kind label, failing closed as `HBR-0615` on unknown labels.
fn parse_kind_label(label: &str) -> CompileResult<ScanModuleKind> {
    ScanModuleKind::parse_label(label).ok_or_else(|| CompileError::ScanKindUnknown {
        detail: label.to_owned(),
    })
}

/// Inserts a node, refusing duplicate module names.
fn insert_node(
    modules: &mut BTreeMap<String, ModuleScanNode>,
    node: ModuleScanNode,
) -> CompileResult<()> {
    if modules.contains_key(&node.name) {
        return Err(CompileError::ScanOutputInvalid {
            detail: format!("duplicate module name: {}", node.name),
        });
    }
    modules.insert(node.name.clone(), node);
    Ok(())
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

    #[test]
    fn the_real_schema_pairing_discipline_holds() {
        // An id object with no description: the NEXT entry must carry the
        // fields; a description without a pending id refuses.
        let json = r#"{"modules": [
            {"modulePath": "a.swiftmodule", "sourceFiles": ["a.swift"]}
        ]}"#;
        let error = parse_scan_dependencies(json).expect_err("no preceding id");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0604");
    }

    #[test]
    fn unknown_dependency_kind_labels_fail_closed() {
        let json = r#"{"modules": [
            {"name": "a", "sourceFiles": [], "dependsOn": []},
            {"swiftMacroHost": "b"},
            {"modulePath": "", "details": {}}
        ]}"#;
        let error = parse_scan_dependencies(json).expect_err("unknown dep kind");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0615");
    }

    #[test]
    fn direct_dependencies_accept_both_renderings() {
        let json = r#"{"modules": [
            {"name": "a", "sourceFiles": [], "dependsOn": []},
            {"swift": "app"},
            {"modulePath": "build/app/app.swiftmodule", "sourceFiles": ["m.swift"],
             "directDependencies": [{"clang": "core"}, "legacy"], "details": {"swift": {}}}
        ]}"#;
        let graph = parse_scan_dependencies(json).expect("parses");
        assert_eq!(
            graph.get("app").expect("app").depends_on,
            vec!["core".to_owned(), "legacy".to_owned()],
            "kind-id objects and plain names both normalize into depends_on"
        );
    }
}
