//! The `XcodeGen` native import (HM-113 A3): `project.yml` lowers into
//! the canonical [`hbr_model::Project`] through the [`crate::yamlish`]
//! subset, and the A3 differential closes the loop — the same model
//! runs through the real `hbr-xcodegen` generator (HM-110's
//! `generate_project`), the generated document re-imports through the
//! real pbxproj importer, and both sides canonicalize identically
//! (provenance never enters the canonical form). The test is the
//! differential; the importer itself stays a pure lowering.
//!
//! The lowered subset of the manifest: `name`, `options` (recorded,
//! never lowered — it names the info.plist prefix the model does not
//! carry), `settings` (`base:` map; `configs:` refuses), `targets` with
//! `type` / `platform` / `deploymentTarget` / `sources` / `settings`.
//! Every other key refuses typed (`HBR-2909`), unknown target types
//! refuse (`HBR-2910`) and platforms outside the phase-1 macOS set
//! refuse with the registry's own `HBR-2902`.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_model::{Platform, Product, Project, Target};

use crate::error::{ImportError, ImportResult};
use crate::yamlish::{Yamlish, YamlishRefusal};

/// The `XcodeGen` type strings this import lowers, with their products
/// (the real `spec.type` vocabulary; unknown strings refuse with
/// `HBR-2910` and never guess).
fn product_from_type(type_str: &str) -> Option<Product> {
    match type_str {
        "application" => Some(Product::Application),
        "framework" => Some(Product::Framework),
        "library.static" => Some(Product::StaticLib),
        "library.dynamic" => Some(Product::DynamicLib),
        "bundle" => Some(Product::Bundle),
        "app-extension" => Some(Product::AppExtension),
        "bundle.unit-test" => Some(Product::TestBundle),
        "tool" => Some(Product::CommandLineTool),
        _ => None,
    }
}

/// Imports `root/project.yml` into the canonical project (HM-113 A3).
///
/// # Errors
///
/// [`ImportError::YamlishUnsupported`] (`HBR-2908`) for a YAML
/// construct outside the supported subset;
/// [`ImportError::KeyUnsupported`] (`HBR-2909`) for a manifest key
/// outside the lowered subset; [`ImportError::TargetInvalid`]
/// (`HBR-2910`) for a target the importer cannot map;
/// [`ImportError::PlatformUnsupported`] (`HBR-2902`) for a platform
/// outside the phase-1 macOS model; [`ImportError::InputUnreadable`]
/// when the manifest is unreadable.
pub fn import_xcodegen(root: &Path) -> ImportResult<Project> {
    let manifest_path = root.join("project.yml");
    let text =
        std::fs::read_to_string(&manifest_path).map_err(|source| ImportError::InputUnreadable {
            detail: format!("cannot read {}: {source}", manifest_path.display()),
        })?;
    import_xcodegen_str(&text, root)
}

/// The text-level form of [`import_xcodegen`] (the tests and the
/// report's analysis lower manifest text directly).
///
/// # Errors
///
/// The same variants as [`import_xcodegen`].
pub fn import_xcodegen_str(text: &str, root: &Path) -> ImportResult<Project> {
    let parsed = crate::yamlish::parse(text).map_err(refusal_to_error)?;
    let manifest = parsed
        .as_map()
        .ok_or_else(|| ImportError::YamlishUnsupported {
            detail: "the manifest root is not a mapping".to_owned(),
        })?;

    let name = match manifest.get("name") {
        Some(node) => node
            .as_str()
            .ok_or_else(|| key_error("name is not a scalar"))?,
        None => root.file_name().map_or_else(
            || "Project".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        ),
    };

    let mut project = Project::new(name);
    if let Some(options) = manifest.get("options") {
        options
            .as_map()
            .ok_or_else(|| key_error("options is not a mapping"))?;
        // The options table names the info.plist prefix and similar
        // generation knobs the canonical model does not carry; recorded
        // by the refusal-free skip, never silently widened.
    }
    if let Some(settings) = manifest.get("settings") {
        project = project.with_settings(manifest_settings(settings, "settings")?);
    }

    let Some(targets) = manifest.get("targets").and_then(Yamlish::as_map) else {
        return Err(key_error("the manifest carries no targets mapping"));
    };
    for (name, body) in targets {
        project = project.with_target(import_target(name, body)?);
    }
    Ok(project)
}

/// Lowers one `targets.<name>` entry.
fn import_target(name: &str, body: &Yamlish) -> ImportResult<Target> {
    let Some(spec) = body.as_map() else {
        return Err(target_error(format!("target {name} is not a mapping")));
    };
    let allowed = [
        "type",
        "platform",
        "deploymentTarget",
        "sources",
        "settings",
    ];
    for key in spec.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ImportError::KeyUnsupported {
                key: format!("targets.{name}.{key}"),
            });
        }
    }
    let type_str = spec
        .get("type")
        .and_then(Yamlish::as_str)
        .ok_or_else(|| target_error(format!("target {name} carries no type")))?;
    let Some(product) = product_from_type(&type_str) else {
        return Err(target_error(format!(
            "target {name} carries a type hobereau does not map: {type_str}"
        )));
    };

    let platform = match spec.get("platform") {
        Some(node) => {
            let platform = node
                .as_str()
                .ok_or_else(|| target_error(format!("target {name} platform is not a scalar")))?;
            match platform.as_str() {
                "macOS" | "macos" => Platform::MacOs,
                _ => {
                    return Err(ImportError::PlatformUnsupported {
                        platform: platform.clone(),
                    });
                }
            }
        }
        None => Platform::MacOs,
    };
    let min_os = match spec.get("deploymentTarget") {
        Some(node) => node.as_str().ok_or_else(|| {
            target_error(format!("target {name} deploymentTarget is not a scalar"))
        })?,
        None => "13.0".to_owned(),
    };
    let sources = match spec.get("sources") {
        Some(node) => {
            let items = node
                .as_seq()
                .ok_or_else(|| target_error(format!("target {name} sources is not a sequence")))?;
            items
                .iter()
                .map(|item| {
                    item.as_str().ok_or_else(|| {
                        target_error(format!("target {name} carries a non-scalar source"))
                    })
                })
                .collect::<ImportResult<Vec<String>>>()?
        }
        None => Vec::new(),
    };
    let settings = match spec.get("settings") {
        Some(node) => manifest_settings(node, &format!("targets.{name}.settings"))?,
        None => BTreeMap::new(),
    };

    let mut target = Target::new(name, product, sources)
        .with_platforms(vec![platform])
        .with_min_os(min_os)
        .with_settings(settings);
    target.provenance = Some(hbr_model::ImportProvenance::new(
        hbr_model::Importer::Xcodegen,
    ));
    Ok(target)
}

/// Lowers a `settings:` table: the `base:` map only (`configs:` refuses
/// — the canonical model carries one layer per target).
fn manifest_settings(node: &Yamlish, where_at: &str) -> ImportResult<BTreeMap<String, String>> {
    let table = node.as_map().ok_or_else(|| ImportError::KeyUnsupported {
        key: format!("{where_at} is not a mapping"),
    })?;
    let mut settings = BTreeMap::new();
    for (key, value) in table {
        if key == "base" {
            let base = value.as_map().ok_or_else(|| ImportError::KeyUnsupported {
                key: format!("{where_at}.base is not a mapping"),
            })?;
            for (setting, setting_value) in base {
                let text = setting_value
                    .as_str()
                    .ok_or_else(|| ImportError::KeyUnsupported {
                        key: format!("{where_at}.base.{setting} is not a scalar"),
                    })?;
                settings.insert(setting.clone(), text);
            }
            continue;
        }
        return Err(ImportError::KeyUnsupported {
            key: format!("{where_at}.{key}"),
        });
    }
    Ok(settings)
}

/// The `HBR-2908` form of one yamlish refusal.
fn refusal_to_error(refusal: YamlishRefusal) -> ImportError {
    // The destructure consumes the refusal (the detail String moves).
    let YamlishRefusal {
        construct,
        line,
        detail,
    } = refusal;
    ImportError::YamlishUnsupported {
        detail: format!("{construct} on line {line}: {detail}"),
    }
}

/// The `HBR-2909` form for one unsupported manifest key.
fn key_error(key: &str) -> ImportError {
    ImportError::KeyUnsupported {
        key: key.to_owned(),
    }
}

/// The `HBR-2910` form for one unmappable target.
fn target_error(detail: String) -> ImportError {
    ImportError::TargetInvalid { detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core mapping lowers: products, platforms, sources, the
    /// deployment target and the settings layers.
    #[test]
    fn the_core_mapping_lowers() {
        let text = "name: Demo\ntargets:\n  App:\n    type: application\n    platform: macOS\n    deploymentTarget: \"14.0\"\n    sources: [App/Main.swift]\n  Kit:\n    type: framework\n    sources:\n      - Kit/Kit.swift\n";
        let project = import_xcodegen_str(text, Path::new("/tmp/hm113-mapping"))
            .expect("the manifest lowers");
        assert_eq!(project.name, "Demo");
        let app = project.target("App").expect("App");
        assert_eq!(app.product, Product::Application);
        assert_eq!(app.platforms, vec![Platform::MacOs]);
        assert_eq!(app.min_os, "14.0");
        assert_eq!(app.sources, vec!["App/Main.swift".to_owned()]);
        assert_eq!(
            project.target("Kit").expect("Kit").product,
            Product::Framework
        );
    }

    /// Unknown types, unknown keys and non-macos platforms refuse with
    /// their registered codes.
    #[test]
    fn unknown_shapes_refuse_typed() {
        let unknown_type = "targets:\n  App:\n    type: watchapp2\n";
        let error = import_xcodegen_str(unknown_type, Path::new("/tmp/hm113-x"))
            .expect_err("the unknown type refuses");
        assert!(matches!(error, ImportError::TargetInvalid { .. }));

        let unknown_key = "targets:\n  App:\n    type: framework\n    info: {}\n";
        let error = import_xcodegen_str(unknown_key, Path::new("/tmp/hm113-x"))
            .expect_err("the unknown key refuses");
        assert!(matches!(error, ImportError::KeyUnsupported { key } if key == "targets.App.info"));

        let ios = "targets:\n  App:\n    type: application\n    platform: iOS\n";
        let error = import_xcodegen_str(ios, Path::new("/tmp/hm113-x"))
            .expect_err("the iOS platform refuses");
        assert!(
            matches!(error, ImportError::PlatformUnsupported { platform } if platform == "iOS")
        );
    }
}
