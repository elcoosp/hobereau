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
/// `-explicit-swift-module-map-file`: the Swift frontend's JSON array of
/// `{moduleName, modulePath, isFramework}` entries (the shape
/// swift-driver's `ExplicitSwiftModuleMap` writes and the frontend's
/// `ExplicitModuleLoader` parses). Every source module of `graph` maps to
/// its deterministic `.swiftmodule` path
/// (`build/<module>/<module>.swiftmodule`); prebuilt external Swift modules
/// carry their recorded interface path; clang, placeholder and swift-source
/// modules are not part of the Swift module map (clang modules ride
/// `-Xcc -fmodule-file=`, the others have no separate binary). Entries are
/// sorted by module name.
#[must_use]
pub fn module_map_file(graph: &ModuleScanGraph) -> String {
    let mut entries = Vec::new();
    for (name, node) in graph.nodes() {
        let module_path = match node.kind {
            crate::scan::ScanModuleKind::Swift => {
                format!("{MODULE_OUT_PREFIX}/{name}/{name}.swiftmodule")
            }
            crate::scan::ScanModuleKind::SwiftPrebuiltExternal => {
                let Some(path) = &node.module_path else {
                    continue;
                };
                path.clone()
            }
            crate::scan::ScanModuleKind::Clang
            | crate::scan::ScanModuleKind::SwiftPlaceholder
            | crate::scan::ScanModuleKind::SwiftSource => continue,
        };
        entries.push(json!({
            "moduleName": name,
            "modulePath": module_path,
            "isFramework": false,
        }));
    }
    serde_json::to_string(&entries).unwrap_or_else(|e| format!("[{{\"__invalid__\": \"{e}\"}}]"))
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
        let map: Vec<serde_json::Value> =
            serde_json::from_str(&map_text).expect("the map is the frontend's JSON array");
        assert_eq!(map.len(), 2, "external Foundation is not mapped");
        assert_eq!(map[0]["moduleName"], "app");
        assert_eq!(map[0]["modulePath"], "build/app/app.swiftmodule");
        assert_eq!(map[0]["isFramework"], false);
        assert_eq!(map[1]["moduleName"], "util");
        assert_eq!(map[1]["modulePath"], "build/util/util.swiftmodule");
    }

    #[test]
    fn module_map_skips_clang_and_keeps_prebuilt_interface_paths() {
        let json = r#"{
          "mainModuleName": "app",
          "modules": [
            { "swift": "app" },
            {
              "modulePath": "build/app/app.swiftmodule",
              "sourceFiles": ["Sources/app/main.swift"],
              "directDependencies": [
                { "clang": "shared" },
                { "swiftPrebuiltExternal": "ExtKit" }
              ],
              "details": { "swift": {} }
            },
            { "clang": "shared" },
            {
              "modulePath": "build/shared/shared.pcm",
              "sourceFiles": ["Include/shared/shared.h"],
              "details": { "clang": { "moduleMapPath": "Include/shared/module.modulemap" } }
            },
            { "swiftPrebuiltExternal": "ExtKit" },
            {
              "modulePath": "Vendor/ExtKit/ExtKit.swiftmodule",
              "directDependencies": [],
              "details": { "swiftPrebuiltExternal": {} }
            }
          ]
        }"#;
        let graph = crate::parse_scan_dependencies(json).expect("parses");
        let map: Vec<serde_json::Value> =
            serde_json::from_str(&module_map_file(&graph)).expect("valid JSON array");
        let names: Vec<&str> = map
            .iter()
            .map(|entry| entry["moduleName"].as_str().expect("moduleName"))
            .collect();
        assert_eq!(names, vec!["ExtKit", "app"], "sorted, clang omitted");
        let ext = map
            .iter()
            .find(|m| m["moduleName"] == "ExtKit")
            .expect("ExtKit");
        assert_eq!(ext["modulePath"], "Vendor/ExtKit/ExtKit.swiftmodule");
    }
}
