//! Deterministic `output-file-map.json` and explicit-module map synthesis
//! (docs/ARCHITECTURE.md §12 HM-09: "output-file-map …
//! `-explicit-swift-module-map-file`, `-Xcc -fmodule-file=`"; the five
//! entry kinds and the primary-file module interface are HM-25).

use std::collections::BTreeMap;

use serde_json::json;

use crate::scan::ModuleScanGraph;

/// The deterministic output layout prefix for a module's build products.
const MODULE_OUT_PREFIX: &str = "build";

/// Renders the `output-file-map.json` for one Swift module (§12 HM-09;
/// entry kinds per HM-25 scope: "object, swiftmodule, swiftdeps,
/// dependencies, diagnostics … deterministic and tokenized"): every source
/// maps to its object, swiftdeps, dependencies and diagnostics paths, and
/// the module interface (`swiftmodule`) rides the primary source — the
/// first source in sorted order, so the choice is a pure function of the
/// source list — when `interface` names the module. Serialized with sorted
/// keys (a `BTreeMap`). Paths are repo-relative; the tool runs with the
/// worktree root as cwd, so the map stays hermetic and two different
/// checkout roots render it byte-identically (HM-25 A2).
///
/// Object paths are `build/<module>/<source stem>.o` (the `.swift`
/// extension is replaced, directories preserved), so distinct sources never
/// collide and the layout is a pure function of the source list.
#[must_use]
pub fn output_file_map(module_name: &str, sources: &[String], interface: Option<&str>) -> String {
    output_file_map_in(
        &format!("{MODULE_OUT_PREFIX}/{module_name}"),
        sources,
        interface
            .map(|module| format!("{MODULE_OUT_PREFIX}/{module}"))
            .as_deref(),
    )
}

/// The prefix-aware output-file map (HM-71 A2): the same per-source paths
/// as [`output_file_map`] under `module_dir` (the planner's
/// `build/<platform>/<module>`), the primary source's `.swiftmodule`
/// under `interface_module_dir` when present — the per-platform plans
/// render per-platform maps without blending with the legacy layout.
#[must_use]
pub fn output_file_map_in(
    module_dir: &str,
    sources: &[String],
    interface_module_dir: Option<&str>,
) -> String {
    let mut map = BTreeMap::new();
    let primary = sources.iter().min();
    for source in sources {
        let stem = source.trim_end_matches(".swift");
        let mut entry = json!({
            "object": format!("{module_dir}/{stem}.o"),
            "swiftdeps": format!("{module_dir}/{stem}.swiftdeps"),
            "dependencies": format!("{module_dir}/{stem}.d"),
            "diagnostics": format!("{module_dir}/{stem}.dia"),
        });
        if Some(source) == primary
            && let Some(interface_dir) = interface_module_dir
        {
            let interface_module = interface_dir.rsplit('/').next().unwrap_or(interface_dir);
            entry["swiftmodule"] = json!(format!("{interface_dir}/{interface_module}.swiftmodule"));
        }
        map.insert(source.clone(), entry);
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
        let first = output_file_map("App", &sources, Some("App"));
        let second = output_file_map("App", &sources, Some("App"));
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
    fn the_module_interface_rides_the_primary_source_only() {
        let sources = vec![
            "Sources/App/b.swift".to_owned(),
            "Sources/App/a.swift".to_owned(),
        ];
        let map: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&output_file_map("App", &sources, Some("App")))
                .expect("the map is valid JSON");
        assert_eq!(
            map["Sources/App/a.swift"]["swiftmodule"], "build/App/App.swiftmodule",
            "the first sorted source carries the interface"
        );
        assert!(
            map["Sources/App/b.swift"].get("swiftmodule").is_none(),
            "non-primary sources carry no swiftmodule entry"
        );
        // Without an interface module no entry carries a swiftmodule path.
        let plain: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&output_file_map("App", &sources, None))
                .expect("the map is valid JSON");
        assert!(plain["Sources/App/a.swift"].get("swiftmodule").is_none());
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
