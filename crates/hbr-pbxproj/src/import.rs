//! The `hbr-model` importer (docs/ARCHITECTURE.md §3, §12 HM-07): lower the
//! `PBXNativeTarget` objects of a `.pbxproj` document into [`Target`]s.
//!
//! The DAG (§3) allows only `hbr-diag` and `hbr-model` dependencies here.
//! Lowering rules:
//!
//! - targets are returned sorted by name, for determinism;
//! - `productType` maps to the closed §5.6 product set; unknown or missing
//!   product types fail closed with `HBR-0408` (A3), never a silent skip;
//! - `SDKROOT` maps to the model platform; anything but `macosx` fails
//!   with `HBR-0404` (phase 1 is macOS-only, §1);
//! - sources and resources come from `PBXSourcesBuildPhase` /
//!   `PBXResourcesBuildPhase` via `PBXBuildFile.fileRef` →
//!   `PBXFileReference.path` (falling back to its `name`), in document
//!   order;
//! - dependencies resolve `PBXTargetDependency.target` to the referenced
//!   target's name; package-proxy dependencies are outside the phase-1
//!   subset and fail closed;
//! - build settings merge the configurations of the target's
//!   `XCConfigurationList` sorted by configuration name (later names
//!   override earlier ones); string arrays space-join in declaration
//!   order and any other value shape fails closed;
//! - `min_os` is the merged `MACOSX_DEPLOYMENT_TARGET`, defaulting to
//!   `"13.0"` (the §7 phase-1 default).

use std::collections::BTreeMap;

use hbr_model::{Dependency, Platform, Product, Target};

use crate::error::{PbxprojError, PbxprojResult};
use crate::plist::{PlistValue, parse_document};

/// Lowers the native targets of a `.pbxproj` document into the canonical
/// model, sorted by target name.
///
/// # Errors
///
/// [`PbxprojError`] variants with registered HBR codes: parse/document
/// shape (`HBR-0405`/`0406`), broken object references (`HBR-0407`),
/// unknown product types (`HBR-0408`) and non-macOS SDK roots (`HBR-0404`).
pub fn import_targets(text: &str) -> PbxprojResult<Vec<Target>> {
    let root = parse_document(text)?;
    import_targets_from_ast(&root)
}

/// Lowers native targets from an already-parsed document AST.
///
/// # Errors
///
/// The same [`PbxprojError`] variants as [`import_targets`], minus the
/// parse error.
pub fn import_targets_from_ast(root: &PlistValue) -> PbxprojResult<Vec<Target>> {
    let objects = root
        .as_dict()
        .and_then(|dict| dict.get("objects"))
        .and_then(PlistValue::as_dict)
        .ok_or_else(|| PbxprojError::InvalidDocument {
            detail: "the document has no objects dictionary".to_owned(),
        })?;

    let mut targets = Vec::new();
    for (id, object) in objects {
        let Some(dict) = object.as_dict() else {
            continue;
        };
        if isa(object).is_some_and(|isa| isa == "PBXNativeTarget") {
            targets.push(lower_target(id, dict, objects)?);
        }
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(targets)
}

/// The `isa` of an object dictionary, when it is a dict with a string isa.
fn isa(object: &PlistValue) -> Option<&str> {
    object
        .as_dict()
        .and_then(|dict| dict.get("isa"))
        .and_then(PlistValue::as_str)
}

/// A string field of an object dictionary.
fn str_field<'a>(object: &'a BTreeMap<String, PlistValue>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(PlistValue::as_str)
}

fn invalid_object(detail: impl Into<String>) -> PbxprojError {
    PbxprojError::InvalidObject {
        detail: detail.into(),
    }
}

/// Looks up one object id and requires it to carry the expected `isa`.
/// `context` names the referencing object for the diagnostic.
fn lookup_object<'a>(
    objects: &'a BTreeMap<String, PlistValue>,
    id: &str,
    expected_isa: &str,
    context: &str,
) -> PbxprojResult<&'a BTreeMap<String, PlistValue>> {
    let object = objects
        .get(id)
        .ok_or_else(|| invalid_object(format!("{context} references missing object id {id}")))?;
    let dict = object.as_dict().ok_or_else(|| {
        invalid_object(format!(
            "{context} references non-dictionary object id {id}"
        ))
    })?;
    let isa = str_field(dict, "isa")
        .ok_or_else(|| invalid_object(format!("object {id} referenced by {context} has no isa")))?;
    if isa != expected_isa {
        return Err(invalid_object(format!(
            "object {id} referenced by {context} has isa {isa:?}, expected {expected_isa:?}"
        )));
    }
    Ok(dict)
}

/// Lowers the `path` (or `name`) of a build file's file reference.
fn lower_file(
    objects: &BTreeMap<String, PlistValue>,
    build_file_id: &str,
    context: &str,
) -> PbxprojResult<String> {
    let build_file = lookup_object(objects, build_file_id, "PBXBuildFile", context)?;
    let Some(file_ref) = str_field(build_file, "fileRef") else {
        return Err(invalid_object(format!(
            "build file {build_file_id} has no fileRef"
        )));
    };
    let reference = lookup_object(objects, file_ref, "PBXFileReference", context)?;
    let path = str_field(reference, "path").or_else(|| str_field(reference, "name"));
    path.map(ToOwned::to_owned)
        .ok_or_else(|| invalid_object(format!("file reference {file_ref} has no path")))
}

/// Lowers one build phase into its file paths, in document order.
fn lower_phase_files(
    objects: &BTreeMap<String, PlistValue>,
    phase_id: &str,
    expected_isa: &str,
    context: &str,
) -> PbxprojResult<Vec<String>> {
    let phase = lookup_object(objects, phase_id, expected_isa, context)?;
    let Some(files) = phase.get("files").and_then(PlistValue::as_array) else {
        return Err(invalid_object(format!(
            "{expected_isa} {phase_id} has no files array"
        )));
    };
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        let Some(id) = file.as_str() else {
            return Err(invalid_object(format!(
                "{expected_isa} {phase_id} has a non-string file id"
            )));
        };
        paths.push(lower_file(objects, id, context)?);
    }
    Ok(paths)
}

/// Merges the build settings of a target's configuration list, later
/// configuration names overriding earlier ones.
fn lower_settings(
    objects: &BTreeMap<String, PlistValue>,
    target_id: &str,
    config_list_id: &str,
) -> PbxprojResult<BTreeMap<String, String>> {
    let context = format!("target {target_id}");
    let list = lookup_object(objects, config_list_id, "XCConfigurationList", &context)?;
    let Some(config_ids) = list
        .get("buildConfigurations")
        .and_then(PlistValue::as_array)
    else {
        return Err(invalid_object(format!(
            "XCConfigurationList {config_list_id} has no buildConfigurations"
        )));
    };
    let mut configs: Vec<(String, &BTreeMap<String, PlistValue>)> = Vec::new();
    for id in config_ids {
        let Some(id) = id.as_str() else {
            return Err(invalid_object(format!(
                "XCConfigurationList {config_list_id} has a non-string configuration id"
            )));
        };
        let config = lookup_object(
            objects,
            id,
            "XCBuildConfiguration",
            &format!("configuration list {config_list_id}"),
        )?;
        let name = str_field(config, "name")
            .ok_or_else(|| invalid_object(format!("XCBuildConfiguration {id} has no name")))?
            .to_owned();
        let settings = config.get("buildSettings").and_then(PlistValue::as_dict);
        configs.push((name, settings.unwrap_or(&EMPTY_SETTINGS)));
    }
    configs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut merged = BTreeMap::new();
    for (config_name, settings) in configs {
        for (key, value) in settings {
            let lowered = crate::plist::setting_string(value).map_err(|why| {
                invalid_object(format!(
                    "build setting {key:?} of configuration {config_name:?} {why}"
                ))
            })?;
            merged.insert(key.clone(), lowered);
        }
    }
    Ok(merged)
}

/// The shared empty settings map for configurations without buildSettings.
static EMPTY_SETTINGS: BTreeMap<String, PlistValue> = BTreeMap::new();

/// Lowers one `PBXNativeTarget` into the canonical model.
fn lower_target(
    id: &str,
    object: &BTreeMap<String, PlistValue>,
    objects: &BTreeMap<String, PlistValue>,
) -> PbxprojResult<Target> {
    let name = str_field(object, "name")
        .ok_or_else(|| invalid_object(format!("target {id} has no name")))?
        .to_owned();

    let product_type =
        str_field(object, "productType").ok_or_else(|| PbxprojError::UnsupportedProductType {
            detail: format!("target {id} ({name}) has no productType"),
        })?;
    let product = product_from_type(product_type)?;

    let mut sources = Vec::new();
    let mut resources = Vec::new();
    for phase in object
        .get("buildPhases")
        .and_then(PlistValue::as_array)
        .unwrap_or(&[])
    {
        let Some(phase_id) = phase.as_str() else {
            return Err(invalid_object(format!(
                "target {id} has a non-string build phase id"
            )));
        };
        let context = format!("target {id} ({name})");
        match objects.get(phase_id).and_then(isa) {
            Some("PBXSourcesBuildPhase") => {
                sources.extend(lower_phase_files(
                    objects,
                    phase_id,
                    "PBXSourcesBuildPhase",
                    &context,
                )?);
            }
            Some("PBXResourcesBuildPhase") => {
                resources.extend(lower_phase_files(
                    objects,
                    phase_id,
                    "PBXResourcesBuildPhase",
                    &context,
                )?);
            }
            // Frameworks/copy phases and friends are legitimately out of
            // scope for lowering; only the consumed phases are read.
            _ => {}
        }
    }

    let mut deps = Vec::new();
    for dependency in object
        .get("dependencies")
        .and_then(PlistValue::as_array)
        .unwrap_or(&[])
    {
        let Some(dependency_id) = dependency.as_str() else {
            return Err(invalid_object(format!(
                "target {id} has a non-string dependency id"
            )));
        };
        let context = format!("target {id} ({name})");
        let dependency = lookup_object(objects, dependency_id, "PBXTargetDependency", &context)?;
        let Some(dep_target) = str_field(dependency, "target") else {
            return Err(invalid_object(format!(
                "dependency {dependency_id} has no local target; package-proxy dependencies \
                 are outside the phase-1 subset"
            )));
        };
        let dep_object = lookup_object(
            objects,
            dep_target,
            "PBXNativeTarget",
            &format!("dependency {dependency_id}"),
        )?;
        let dep_name = str_field(dep_object, "name")
            .ok_or_else(|| invalid_object(format!("dependency target {dep_target} has no name")))?;
        deps.push(Dependency::target(dep_name));
    }

    let mut settings = match str_field(object, "buildConfigurationList") {
        Some(list_id) => lower_settings(objects, id, list_id)?,
        None => BTreeMap::new(),
    };
    // Xcode's `PRODUCT_MODULE_NAME` default is the c99-extended identifier
    // of the product/target name (`PRODUCT_NAME = $(TARGET_NAME)` in the
    // common template): a hyphenated target (`iina-cli`) compiles its Swift
    // module as `iina_cli`.
    if !settings.contains_key("PRODUCT_MODULE_NAME") {
        let product = settings
            .get("PRODUCT_NAME")
            .filter(|name| !name.is_empty() && !name.contains('$'))
            .cloned();
        let module = hbr_model::swift_module_name(product.as_deref().unwrap_or(&name));
        settings.insert("PRODUCT_MODULE_NAME".to_owned(), module);
    }
    let sdk_root = settings.get("SDKROOT").map_or("macosx", String::as_str);
    let platform = platform_from_sdkroot(sdk_root)?;
    let min_os = settings
        .get("MACOSX_DEPLOYMENT_TARGET")
        .cloned()
        .unwrap_or_else(|| "13.0".to_owned());

    Ok(Target {
        name,
        product,
        platforms: vec![platform],
        min_os,
        sources,
        resources,
        headers: Vec::new(),
        deps,
        settings,
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
    })
}

/// Lowers the registered `productType` spellings through the
/// `hbr-model` registry consult (HM-70 A1); everything else fails
/// closed — kext and dext with the type named (A3).
fn product_from_type(product_type: &str) -> PbxprojResult<Product> {
    // The registry consult (HM-70 A1): the supported spellings, the
    // verified alias and the deliberate refusals (kext, dext — named,
    // A3) are `hbr-model` data; the importer carries no match arms.
    hbr_model::from_product_type(product_type)
        .map(|row| row.product)
        .map_err(|error| PbxprojError::UnsupportedProductType {
            detail: format!("productType {product_type:?} does not lower: {error}"),
        })
}

/// Maps the phase-1 SDK root; anything but `macosx` fails closed.
fn platform_from_sdkroot(sdk_root: &str) -> PbxprojResult<Platform> {
    match sdk_root {
        "macosx" => Ok(Platform::MacOs),
        other => Err(PbxprojError::UnsupportedPlatform {
            detail: format!("SDKROOT {other:?} is outside the phase-1 platform set"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // HM-70 A1 (the importer half): "Each supported product type is
    // described by a ProductTypeSpec record and no importer or builder
    // branches on raw product-type strings." The mapping consults the
    // `hbr-model` registry — every registered spelling lowers, and the
    // mapping function carries no match arms of its own.
    #[test]
    fn product_types_lower_through_the_registry_consult() {
        let cases = [
            ("com.apple.product-type.application", Product::Application),
            ("com.apple.product-type.framework", Product::Framework),
            ("com.apple.product-type.library.static", Product::StaticLib),
            (
                "com.apple.product-type.library.dynamic",
                Product::DynamicLib,
            ),
            ("com.apple.product-type.bundle", Product::Bundle),
            (
                "com.apple.product-type.app-extension",
                Product::AppExtension,
            ),
            (
                "com.apple.product-type.bundle.unit-test",
                Product::TestBundle,
            ),
            ("com.apple.product-type.tool", Product::CommandLineTool),
        ];
        for (spelling, expected) in cases {
            assert_eq!(
                product_from_type(spelling),
                Ok(expected),
                "the registered spelling lowers"
            );
        }
        // The verified alias: XPC services are bundles (the HM-68 embed
        // policy installs them through the XPCServices slot).
        assert_eq!(
            product_from_type("com.apple.product-type.xpc-service"),
            Ok(Product::Bundle)
        );
        // The UI-testing bundle spelling lowers into the test-bundle
        // record (meshtastic-apple declares it).
        assert_eq!(
            product_from_type("com.apple.product-type.bundle.ui-testing"),
            Ok(Product::TestBundle)
        );
    }

    // HM-70 A3 (the importer half): "Unsupported product types (dext,
    // kext) fail with a typed diagnostic naming the type." The registry
    // consult's refusal carries the Apple name and the spelling.
    #[test]
    fn unsupported_product_types_refuse_naming_the_type() {
        for (spelling, name) in [
            ("com.apple.product-type.kernel-extension", "kext"),
            ("com.apple.product-type.driverkit", "dext"),
        ] {
            let error = product_from_type(spelling).expect_err("unsupported type");
            assert_eq!(error.diagnostic().code().to_string(), "HBR-0408");
            let message = error.diagnostic().message().to_owned();
            assert!(message.contains(name), "names the type: {message}");
            assert!(
                message.contains(spelling),
                "carries the spelling: {message}"
            );
        }
        // A spelling outside the registry fails closed too — typed,
        // never a silent skip.
        assert!(product_from_type("com.apple.product-type.widget-extension").is_err());
    }
}
