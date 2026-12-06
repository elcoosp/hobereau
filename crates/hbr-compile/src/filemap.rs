//! Deterministic `output-file-map.json` and explicit-module map synthesis
//! (docs/ARCHITECTURE.md §12 HM-09: "output-file-map …
//! `-explicit-swift-module-map-file`, `-Xcc -fmodule-file=`").

use std::collections::BTreeMap;

use serde_json::json;

use crate::scan::ModuleScanGraph;

/// The deterministic output layout prefix for a module's build products.
const MODULE_OUT_PREFIX: &str = "build";

/// Renders the `output-file-map.json` for one Swift module (§12 HM-09):
/// every source maps to its object and dependency-file paths, in a
/// canonical sorted serialization (a `BTreeMap` emits sorted keys). Paths
/// are repo-relative; the tool runs with the worktree root as cwd, so the
/// map stays hermetic and two different checkout roots render it
/// identically.
///
/// Object paths are `build/<module>/<source stem>.o` (the `.swift`
/// extension is replaced, directories preserved), so distinct sources never
/// collide and the layout is a pure function of the source list.
#[must_use]
pub fn output_file_map(module_name: &str, sources: &[String]) -> String {
    let mut map = BTreeMap::new();
    for source in sources {
        let stem = source.trim_end_matches(".swift");
        map.insert(
            source.clone(),
            json!({
                "object": format!("{MODULE_OUT_PREFIX}/{module_name}/{stem}.o"),
                "dependencies": format!("{MODULE_OUT_PREFIX}/{module_name}/{stem}.d"),
            }),
        );
    }
    serde_json::to_string(&map).unwrap_or_else(|e| {
        // Keys are plain strings and values are serde_json values; this
        // cannot fail in practice.
        format!("{{\"__invalid__\": \"{e}\"}}")
    })
}

/// Renders the explicit-module map file passed via
/// `-explicit-swift-module-map-file`: every internal module of `graph`
/// maps to its deterministic `.swiftmodule` path
/// (`build/<module>/<module>.swiftmodule`), serialized with sorted keys.
/// External (SDK) modules are resolved by the toolchain at compile time
/// and are not part of the map.
#[must_use]
pub fn module_map_file(graph: &ModuleScanGraph) -> String {
    let mut map = BTreeMap::new();
    for name in graph.names() {
        map.insert(
            name.to_owned(),
            format!("{MODULE_OUT_PREFIX}/{name}/{name}.swiftmodule"),
        );
    }
    serde_json::to_string(&map).unwrap_or_else(|e| format!("{{\"__invalid__\": \"{e}\"}}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_file_map_is_deterministic_sorted_and_collision_free() {
        let sources = vec![
            "Sources/App/main.swift".to_owned(),
            "Sources/App/main copy.swift".to_owned(),
            "Sources/App/Zed.swift".to_owned(),
        ];
        let first = output_file_map("App", &sources);
        let second = output_file_map("App", &sources);
        assert_eq!(first, second, "the map is a pure function of its inputs");
        let map: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&first).expect("the map is valid JSON");
        let keys: Vec<&str> = map.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            vec![
                "Sources/App/Zed.swift",
                "Sources/App/main copy.swift",
                "Sources/App/main.swift"
            ],
            "keys serialize in sorted order"
        );
        let entry = &map["Sources/App/main.swift"];
        assert_eq!(entry["object"], "build/App/Sources/App/main.o");
        assert_eq!(entry["dependencies"], "build/App/Sources/App/main.d");
    }

    #[test]
    fn module_map_covers_internal_modules_in_sorted_order() {
        let json = r#"{"modules": [
            {"name": "app", "sourceFiles": [], "dependsOn": ["util", "Foundation"]},
            {"name": "util", "sourceFiles": [], "dependsOn": []}
        ]}"#;
        let graph = crate::parse_scan_dependencies(json).expect("parses");
        let map_text = module_map_file(&graph);
        let map: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&map_text).expect("the map is valid JSON");
        assert_eq!(map.len(), 2, "external Foundation is not mapped");
        assert_eq!(map["app"], "build/app/app.swiftmodule");
        assert_eq!(map["util"], "build/util/util.swiftmodule");
    }
}
