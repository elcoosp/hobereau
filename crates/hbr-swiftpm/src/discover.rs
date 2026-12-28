//! Source discovery and per-target synthesis (milestones/HM-23.md A2/A3):
//! the on-disk file walk that materializes [`Target`]
//! sources/resources/headers, the resource rules, the C target's
//! synthesized module map and the `<Pkg>_<Target>.bundle` records.
//!
//! Every behavioral rule below mirrors `SwiftPM`'s loader, verified against
//! the `SwiftPM` 6.0 snapshot sources (cited inline):
//! - target-path resolution: `PackageBuilder.findPath` + the predefined
//!   roots `["Sources", "Source", "src", "srcs"]` (tests: `Tests` first;
//!   plugins: `Plugins`), a single target at tools ≥ 5.9 may occupy the
//!   whole predefined directory, and the module-not-found message;
//! - the walk: `TargetSourcesBuilder.computeContents` — dot files skipped,
//!   `xcodeproj`/`playground`/`xcworkspace` directories skipped,
//!   `Package.swift`/`Package.resolved`/versioned manifests skipped at the
//!   package root, excluded paths (and everything under them) pruned,
//!   opaque directories (`.xcassets`, `.xcdatamodeld`, …) recorded as one
//!   resource entry, results sorted;
//! - rules: `TargetSourcesBuilder.computeRule` — declared resources, then
//!   declared sources, then the automatic extension rules (swift; clang
//!   `c/m/mm/cc/cpp/cxx`; asm `s/S` since tools 5.0; `module.modulemap`;
//!   headers; the resource extensions; `.lproj` localization parents);
//!   declared `sources:` disable only the automatic *compile* matching;
//! - the module map: `ModuleMapGenerator.determineModuleMapType` +
//!   `generateModuleMap` — custom map wins, `<include>/<c99name>.h` is the
//!   umbrella header, the nested `<include>/<c99name>/<c99name>.h` form,
//!   else the umbrella directory; content `module <c99name> { … }`;
//! - the resource bundle name: `PackageBuilder` line 982,
//!   `manifest.displayName + "_" + targetName`.
//!
//! Hermeticity deltas (documented drift): `SwiftPM` writes module maps and
//! accessors with absolute paths; hobereau's paths stay target-relative
//! (P1: no absolute paths in the model), and the synthesized accessor
//! probes only name-derived candidate locations — `SwiftPM` additionally
//! embeds the absolute build path, which cannot appear in a keyed record.

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{ResourceRule, TargetDecl, TargetKind};
use crate::tools_version::ToolsVersion;

/// One discovered resource file and the rule that applies to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredResource {
    /// The repo-relative file path (sorted, `/`-separated).
    pub path: String,
    /// The rule the file was discovered under.
    pub rule: ResourceRule,
}

/// The on-disk discovery result for one target: the materialized source,
/// header and resource lists (sorted) plus the resolved target path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetDiscovery {
    /// The target path, repo-relative (`Sources/HelloApp`).
    pub target_path: String,
    /// Repo-relative compile sources, sorted (A2).
    pub sources: Vec<String>,
    /// Repo-relative header files, sorted.
    pub headers: Vec<String>,
    /// Discovered resources with their rules, sorted by path (A1).
    pub resources: Vec<DiscoveredResource>,
}

/// The predefined source roots for non-test, non-plugin targets, in
/// `SwiftPM`'s preference order (`PackageBuilder.predefinedSourceDirectories`).
const PREDEFINED_SOURCE_DIRS: [&str; 4] = ["Sources", "Source", "src", "srcs"];

/// The predefined roots for test targets (`predefinedTestDirectories`).
const PREDEFINED_TEST_DIRS: [&str; 5] = ["Tests", "Sources", "Source", "src", "srcs"];

/// The predefined roots for plugin targets (`predefinedPluginDirectories`).
const PREDEFINED_PLUGIN_DIRS: [&str; 1] = ["Plugins"];

/// Directory extensions the walk never enters
/// (`TargetSourcesBuilder.ignoredDirectoryExtensions`).
const IGNORED_DIRECTORY_EXTENSIONS: [&str; 3] = ["xcodeproj", "playground", "xcworkspace"];

/// The clang compile extensions (`FileRuleDescription.clang.fileTypes`).
const CLANG_EXTENSIONS: [&str; 6] = ["c", "m", "mm", "cc", "cpp", "cxx"];

/// The assembler extensions, tools ≥ 5.0 (`FileRuleDescription.asm`).
const ASM_EXTENSIONS: [&str; 2] = ["s", "S"];

/// The header extensions (`FileRuleDescription.header.fileTypes`).
const HEADER_EXTENSIONS: [&str; 9] = ["h", "hh", "hpp", "h++", "hp", "hxx", "H", "ipp", "def"];

/// The resource extensions that auto-match as `.process`
/// (`FileRuleDescription.xcbuildFileTypes` minus the ignored `.docc`,
/// plus `xcprivacy`, the Xcode-build behavior hobereau mirrors).
const RESOURCE_EXTENSIONS: [&str; 10] = [
    "nib",
    "xib",
    "storyboard",
    "xcassets",
    "xcstrings",
    "xcdatamodeld",
    "xcdatamodel",
    "xcmappingmodel",
    "metal",
    "xcprivacy",
];

/// The localization directory extension (`Resource.localizationDirectoryExtension`).
const LPROJ_EXTENSION: &str = "lproj";

/// Opaque directory extensions: a directory of one of these types is
/// recorded as a single resource entry instead of being walked
/// (`FileRuleDescription.opaqueDirectoriesExtensions`, tools ≥ 5.3).
const OPAQUE_DIRECTORY_EXTENSIONS: [&str; 10] = [
    "nib",
    "xib",
    "storyboard",
    "xcassets",
    "xcstrings",
    "xcdatamodeld",
    "xcdatamodel",
    "xcmappingmodel",
    "metal",
    "xcprivacy",
];

/// The C99-valid Unicode scalar ranges of `SwiftPM`'s
/// `spm_mangledToC99ExtendedIdentifier` (`TSCUtility` `StringMangling.swift`);
/// every other scalar mangles to `_`.
const C99_SCALAR_RANGES: [(u32, u32); 24] = [
    (0x0041, 0x005A), // A-Z
    (0x0061, 0x007A), // a-z
    (0x0030, 0x0039), // 0-9
    (0x005F, 0x005F), // _
    (0x00AA, 0x00AA),
    (0x00B5, 0x00B5),
    (0x00B7, 0x00B7),
    (0x00BA, 0x00BA),
    (0x00C0, 0x00D6),
    (0x00D8, 0x00F6),
    (0x00F8, 0x01F5),
    (0x01FA, 0x0217),
    (0x0250, 0x02A8),
    (0x02B0, 0x02B8),
    (0x02BB, 0x02BB),
    (0x02BD, 0x02C1),
    (0x02D0, 0x02D1),
    (0x02E0, 0x02E4),
    (0x0374, 0x0374),
    (0x037A, 0x037A),
    (0x0384, 0x0384),
    (0x0386, 0x0386),
    (0x0388, 0x03E1),
    (0x03EE, 0x1FFF),
];

/// The file type of one walked entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// A compile source (Swift or C-family).
    Compile,
    /// A header file.
    Header,
    /// `module.modulemap` — handled by the module-map synthesis.
    ModuleMap,
    /// A resource file.
    Resource,
    /// No rule: the file is ignored, exactly as `SwiftPM`'s `.none` rule.
    None,
}

/// Discovers the sources, headers, resources and module map of one target
/// under `package_root` (HM-23 A2/A3).
pub(crate) fn discover_target(
    package_root: &Path,
    target: &TargetDecl,
    tools: ToolsVersion,
    targets_of_kind: usize,
) -> SwiftpmResult<TargetDiscovery> {
    let target_root = resolve_target_path(package_root, target, tools, targets_of_kind)?;
    let target_path = rel_string(package_root, &target_root)?;
    let excluded = resolve_exclusions(package_root, target)?;
    let declared_resources = resolve_declared_resources(package_root, target)?;

    let mut sources = Vec::new();
    let mut headers = Vec::new();
    let mut resources = Vec::new();
    for (path, rule) in walk(package_root, &target_root, &excluded, tools) {
        let relative = rel_string(package_root, &path)?;
        let rule = match_rule(
            &relative,
            rule,
            &declared_resources,
            target,
            package_root,
            &mut resources,
        )?;
        match rule {
            Rule::Compile => sources.push(relative),
            Rule::Header => headers.push(relative),
            Rule::Resource | Rule::ModuleMap | Rule::None => {}
        }
    }
    sources.sort();
    headers.sort();
    resources.sort_by(|a, b| a.path.cmp(&b.path));

    check_mixed_language(&sources, &target_path)?;
    if sources.is_empty() {
        let (predefined, _) = predefined_roots(&target.kind);
        let dir = predefined
            .iter()
            .find(|name| package_root.join(name).is_dir())
            .unwrap_or(&predefined[0]);
        return Err(module_not_found(target, predefined[0], dir));
    }

    Ok(TargetDiscovery {
        target_path,
        sources,
        headers,
        resources,
    })
}

/// The module map kind `SwiftPM`'s generator picks for a C target
/// (`ModuleMapGenerator.determineModuleMapType`); the paths are
/// target-relative (hermeticity delta, documented in the module header).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ModuleMapKind {
    /// `umbrella header "<path>"` — `<include>/<c99name>.h` exists.
    UmbrellaHeader(String),
    /// `umbrella "<dir>"` — the include directory holds only headers.
    UmbrellaDirectory(String),
}

/// Determines the module map type for the target's public headers
/// directory. `None` = `SwiftPM` generates nothing (a custom
/// `module.modulemap` exists and is used as-is, or the directory is
/// missing — which `SwiftPM` warns about and continues).
pub(crate) fn determine_module_map_type(
    target_root: &Path,
    public_headers: &str,
    module_name: &str,
) -> SwiftpmResult<Option<ModuleMapKind>> {
    let dir = target_root.join(public_headers);
    // A custom module map is used as-is, never regenerated.
    if dir.join("module.modulemap").exists() {
        return Ok(None);
    }
    // A missing public-headers directory warns in SwiftPM and produces no
    // map; the lowering mirrors that (no map, no error).
    if !dir.is_dir() {
        return Ok(None);
    }
    let mut files: Vec<String> = Vec::new();
    let mut directories: Vec<String> = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|error| SwiftpmError::SourceDiscovery {
        detail: format!(
            "cannot access public-headers directory for target '{module_name}': {error}"
        ),
    })? {
        let entry = entry.map_err(|error| SwiftpmError::SourceDiscovery {
            detail: format!(
                "cannot access public-headers directory for target '{module_name}': {error}"
            ),
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            directories.push(name);
        } else {
            files.push(name);
        }
    }
    files.sort();
    directories.sort();

    // `PublicHeadersDir/<ModuleName>.h` is the umbrella header; SwiftPM
    // requires no sibling directories next to it.
    let umbrella_header = format!("{module_name}.h");
    if files.contains(&umbrella_header) {
        if !directories.is_empty() {
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "target '{module_name}' has invalid header layout: umbrella header found \
                     at '{public_headers}/{umbrella_header}', but directories exist next to \
                     it: {}; consider removing them",
                    directories.join(", ")
                ),
            });
        }
        return Ok(Some(ModuleMapKind::UmbrellaHeader(format!(
            "{public_headers}/{umbrella_header}"
        ))));
    }

    // `PublicHeadersDir/<ModuleName>/<ModuleName>.h` is the nested umbrella
    // header; no sibling directories beyond `<ModuleName>` and no top-level
    // header files are allowed.
    let nested_header = format!("{module_name}/{umbrella_header}");
    if dir.join(module_name).join(&umbrella_header).is_file() {
        if directories.len() != 1 {
            let siblings: Vec<String> = directories
                .iter()
                .filter(|name| name.as_str() != module_name)
                .cloned()
                .collect();
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "target '{module_name}' has invalid header layout: umbrella header \
                     found at '{public_headers}/{nested_header}', but more than one \
                     directory exists next to its parent directory: {}; consider reducing \
                     them to one",
                    siblings.join(", ")
                ),
            });
        }
        if !files.is_empty() {
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "target '{module_name}' has invalid header layout: umbrella header \
                     found at '{public_headers}/{nested_header}', but additional header \
                     files exist: {}; consider reducing them to one",
                    files.join(", ")
                ),
            });
        }
        return Ok(Some(ModuleMapKind::UmbrellaHeader(nested_header)));
    }

    // Otherwise SwiftPM falls back to the umbrella directory, even when the
    // directory holds non-headers (`determineModuleMapType`'s final rule).
    Ok(Some(ModuleMapKind::UmbrellaDirectory(
        public_headers.to_owned(),
    )))
}

/// Renders the synthesized module map content, byte-identical to `SwiftPM`'s
/// `ModuleMapGenerator.generateModuleMap` (`module <name> { … }`, a
/// four-space indent, `export *`, and the trailing blank line).
pub(crate) fn generate_module_map(module_name: &str, kind: &ModuleMapKind) -> String {
    let mut map = format!("module {module_name} {{\n");
    match kind {
        ModuleMapKind::UmbrellaHeader(path) => {
            let _ = writeln!(map, "    umbrella header \"{}\"", escape_path(path));
        }
        ModuleMapKind::UmbrellaDirectory(dir) => {
            let _ = writeln!(map, "    umbrella \"{}\"", escape_path(dir));
        }
    }
    map.push_str("    export *\n}\n\n");
    map
}

/// Escapes the path inside a module map string (`SwiftPM`
/// `escapedPathString`: backslashes and quotes).
fn escape_path(path: &str) -> String {
    path.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Resolves the target path: the declared `path:` override or the
/// predefined-root convention (`PackageBuilder.findPath`).
pub(crate) fn resolve_target_path(
    package_root: &Path,
    target: &TargetDecl,
    tools: ToolsVersion,
    targets_of_kind: usize,
) -> SwiftpmResult<PathBuf> {
    if let Some(declared) = &target.path {
        // SwiftPM: the declared path must be relative to the package root
        // and inside it (`targetOutsidePackage` / `invalidCustomPath`).
        if declared.starts_with('/') {
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "target path '{declared}' of target {} is not supported; it should be \
                     relative to package root",
                    target.name
                ),
            });
        }
        let path = package_root.join(declared);
        // Both sides canonicalized: a temp root under macOS's `/var`
        // (a symlink to `/private/var`) resolves to a different prefix
        // than the root as spelled.
        let inside = path.canonicalize().is_ok_and(|canonical| {
            package_root
                .canonicalize()
                .is_ok_and(|root| canonical.starts_with(root))
        });
        if !inside {
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "invalid custom path '{declared}' for target {}",
                    target.name
                ),
            });
        }
        if !path.exists() {
            return Err(SwiftpmError::SourceDiscovery {
                detail: format!(
                    "declared path '{declared}' of target {} does not exist (File not found)",
                    target.name
                ),
            });
        }
        return Ok(path);
    }

    let (predefined, _) = predefined_roots(&target.kind);
    // The first predefined directory that exists on disk wins
    // (`PackageBuilder.findPredefinedTargetDirectory`).
    let dir = predefined
        .iter()
        .find(|name| package_root.join(name).is_dir())
        .unwrap_or(&predefined[0]);
    let root = package_root.join(dir);
    let candidate = root.join(&target.name);
    if candidate.is_dir() {
        return Ok(candidate);
    }
    // A single target may occupy the whole predefined directory (tools ≥ 5.9
    // and one target sharing that source root,
    // `manifest.toolsVersion >= .v5_9 && commonTargetsOfSimilarType == 1`).
    if root.is_dir() && tools.at_least(5, 9) && targets_of_kind == 1 {
        return Ok(root);
    }
    Err(module_not_found(target, predefined[0], dir))
}

/// The `HBR-0513` failure shaped after `SwiftPM`'s `ModuleError.moduleNotFound`
/// / `targetHasNoSources` text (the same clauses `SwiftPM` emits for a target
/// whose sources cannot be located; phase 1 fails closed on both).
fn module_not_found(target: &TargetDecl, first_root: &str, dir: &str) -> SwiftpmError {
    SwiftpmError::SourceDiscovery {
        detail: format!(
            "Source files for target {} should be located under '{first_root}/{}', '{dir}', or \
             a custom sources path can be set with the 'path' property in Package.swift",
            target.name, target.name,
        ),
    }
}

/// The predefined roots for a target kind, and whether the whole-directory
/// rule may apply to it (`targetsWithCommonSourceRoot` counts test targets
/// under their own root).
fn predefined_roots(kind: &TargetKind) -> (&'static [&'static str], bool) {
    match kind {
        TargetKind::Test => (&PREDEFINED_TEST_DIRS, false),
        TargetKind::Plugin { .. } => (&PREDEFINED_PLUGIN_DIRS, false),
        _ => (&PREDEFINED_SOURCE_DIRS, true),
    }
}

/// Resolves the declared `exclude:` entries into a set of repo-relative
/// paths. Entries that do not exist inside the target are ignored, exactly
/// as `SwiftPM`'s `try? AbsolutePath(validating:)` drops them (the author
/// warning surfaces through the import report, not the lowering).
fn resolve_exclusions(package_root: &Path, target: &TargetDecl) -> SwiftpmResult<BTreeSet<String>> {
    let target_root = target_root_for(package_root, target);
    let mut excluded = BTreeSet::new();
    for entry in &target.exclude {
        let path = target_root.join(entry);
        if path.exists() {
            excluded.insert(rel_string(package_root, &path)?);
        }
    }
    Ok(excluded)
}

/// The target root for declaration-relative entries, before discovery
/// (used to resolve `exclude:`/`resources:`/`sources:` entries).
fn target_root_for(package_root: &Path, target: &TargetDecl) -> PathBuf {
    if let Some(declared) = &target.path {
        return package_root.join(declared);
    }
    let (predefined, _) = predefined_roots(&target.kind);
    let dir = predefined
        .iter()
        .find(|name| package_root.join(name).is_dir())
        .unwrap_or(&predefined[0]);
    package_root.join(dir).join(&target.name)
}

/// Resolves the declared `resources:` entries into repo-relative paths with
/// their rules (the rule matcher consumes these).
fn resolve_declared_resources(
    package_root: &Path,
    target: &TargetDecl,
) -> SwiftpmResult<Vec<(String, ResourceRule)>> {
    let target_root = target_root_for(package_root, target);
    let mut declared = Vec::new();
    for resource in &target.resources {
        let path = target_root.join(&resource.path);
        if path.exists() {
            declared.push((rel_string(package_root, &path)?, resource.rule));
        }
    }
    Ok(declared)
}

/// Walks the target root breadth-first with a sorted queue, applying
/// `SwiftPM`'s skip rules (`computeContents`), and returns `(path, rule)`
/// pairs where `rule` carries only the walk-level knowledge (a directory
/// entry of an opaque extension is already `Rule::Resource`).
fn walk(
    package_root: &Path,
    target_root: &Path,
    excluded: &BTreeSet<String>,
    tools: ToolsVersion,
) -> Vec<(PathBuf, Rule)> {
    let mut found = Vec::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(target_root.to_path_buf());
    while let Some(path) = queue.pop_front() {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Ignore dot files and dot directories.
        if name.starts_with('.') {
            continue;
        }
        // Ignore Xcode-specific directories (and `.lproj` below tools 5.3).
        let ignored = path_extension(&path).is_some_and(|ext| {
            IGNORED_DIRECTORY_EXTENSIONS.contains(&ext)
                || (!tools.at_least(5, 3) && ext == LPROJ_EXTENSION)
        });
        if ignored {
            continue;
        }
        // Ignore the manifest files at the package root.
        if path.parent() == Some(package_root)
            && (name == "Package.swift"
                || name == "Package.resolved"
                || (name.starts_with("Package@") && path_extension(&path) == Some("swift")))
        {
            continue;
        }
        // Ignore excluded paths (directories here prune their whole subtree,
        // because they are never enqueued).
        if rel_string(package_root, &path).is_ok_and(|relative| excluded.contains(&relative)) {
            continue;
        }
        let is_dir = path.is_dir();
        if is_dir {
            // A `.docc` documentation bundle is opaque and ignored
            // (`FileRuleDescription.docc`, a SwiftPM-only rule): its
            // snippets are documentation, not target sources or resources.
            if path_extension(&path) == Some("docc") {
                continue;
            }
            // Break symlink cycles the way SwiftPM does: by real path.
            if !visited.insert(fs::canonicalize(&path).unwrap_or_else(|_| path.clone())) {
                continue;
            }
            // An opaque directory is one resource entry, not a walk target
            // (tools ≥ 5.3; `opaqueDirectoriesExtensions`).
            let opaque =
                path_extension(&path).is_some_and(|ext| OPAQUE_DIRECTORY_EXTENSIONS.contains(&ext));
            if opaque && tools.at_least(5, 3) {
                found.push((path, Rule::Resource));
                continue;
            }
            let Ok(entries) = fs::read_dir(&path) else {
                continue;
            };
            let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            children.sort();
            for child in children {
                queue.push_back(child);
            }
        } else {
            let rule = file_rule(&path, tools);
            found.push((path, rule));
        }
    }
    found
}

/// The lowercase extension of a path (`None` for extension-less names).
fn path_extension(path: &Path) -> Option<&str> {
    path.extension().and_then(|ext| ext.to_str())
}

/// The walk-level rule of a file, from its extension only
/// (`FileRuleDescription.builtinRules` + the resource rules; the
/// declaration-level refinements happen in [`match_rule`]).
fn file_rule(path: &Path, tools: ToolsVersion) -> Rule {
    let Some(ext) = path_extension(path) else {
        return Rule::None;
    };
    if ext == "swift" || CLANG_EXTENSIONS.contains(&ext) {
        return Rule::Compile;
    }
    if tools.at_least(5, 0) && ASM_EXTENSIONS.contains(&ext) {
        return Rule::Compile;
    }
    if ext == "modulemap" {
        return Rule::ModuleMap;
    }
    if HEADER_EXTENSIONS.contains(&ext) {
        return Rule::Header;
    }
    if RESOURCE_EXTENSIONS.contains(&ext) {
        return Rule::Resource;
    }
    Rule::None
}

/// Resolves the final rule of one walked entry
/// (`TargetSourcesBuilder.computeRule`): declared resources, then declared
/// sources, then the automatic rules; the resource records accumulate here.
fn match_rule(
    relative: &str,
    walked: Rule,
    declared_resources: &[(String, ResourceRule)],
    target: &TargetDecl,
    package_root: &Path,
    resources: &mut Vec<DiscoveredResource>,
) -> SwiftpmResult<Rule> {
    // First: declared resources. A file under a declared resource directory
    // inherits that directory's rule.
    let mut declared_rule: Option<ResourceRule> = None;
    for (ancestor, rule) in declared_resources {
        if relative == ancestor.as_str() || relative.starts_with(&format!("{ancestor}/")) {
            if declared_rule.is_some() {
                return Err(SwiftpmError::ResourceRuleDuplicate {
                    detail: format!(
                        "'{relative}' is covered by more than one declared resource rule"
                    ),
                });
            }
            declared_rule = Some(*rule);
        }
    }
    if let Some(rule) = declared_rule {
        resources.push(DiscoveredResource {
            path: relative.to_owned(),
            rule,
        });
        return Ok(Rule::Resource);
    }

    // Second: declared sources disable only the automatic *compile* matching
    // (`effectiveRules` filters `.compile` when `declaredSources != nil`).
    let declared_sources = declared_source_paths(package_root, target)?;
    let under_declared_source = declared_sources.iter().any(|ancestor| {
        relative == ancestor.as_str() || relative.starts_with(&format!("{ancestor}/"))
    });
    let auto_compile_allowed = declared_sources.is_empty() || under_declared_source;

    // Third: the automatic rules.
    let Some(ext) = Path::new(relative).extension().and_then(|e| e.to_str()) else {
        // No extension: SwiftPM's rules match only files with one; a file
        // under a localization directory still becomes a resource.
        return Ok(localization_resource(relative, resources));
    };
    if auto_compile_allowed
        && matches!(walked, Rule::Compile)
        && (ext == "swift" || CLANG_EXTENSIONS.contains(&ext) || ASM_EXTENSIONS.contains(&ext))
    {
        return Ok(Rule::Compile);
    }
    if ext == "modulemap" {
        return Ok(Rule::ModuleMap);
    }
    if HEADER_EXTENSIONS.contains(&ext) {
        return Ok(Rule::Header);
    }
    if RESOURCE_EXTENSIONS.contains(&ext) {
        resources.push(DiscoveredResource {
            path: relative.to_owned(),
            rule: ResourceRule::Process,
        });
        return Ok(Rule::Resource);
    }
    Ok(localization_resource(relative, resources))
}

/// A file whose parent directory is a `.lproj` localization directory
/// becomes a `.process` resource; everything else is ignored
/// (`computeRule`'s localization fallback).
fn localization_resource(relative: &str, resources: &mut Vec<DiscoveredResource>) -> Rule {
    let parent_ext = Path::new(relative).parent().and_then(path_extension);
    if parent_ext == Some(LPROJ_EXTENSION) {
        resources.push(DiscoveredResource {
            path: relative.to_owned(),
            rule: ResourceRule::Process,
        });
        return Rule::Resource;
    }
    Rule::None
}

/// The declared `sources:` entries that exist, repo-relative.
fn declared_source_paths(package_root: &Path, target: &TargetDecl) -> SwiftpmResult<Vec<String>> {
    let target_root = target_root_for(package_root, target);
    let mut declared = Vec::new();
    for entry in &target.sources {
        let path = target_root.join(entry);
        if path.exists() {
            declared.push(rel_string(package_root, &path)?);
        }
    }
    Ok(declared)
}

/// Mixed Swift + C-family sources fail closed until HM-43 (`SwiftPM`:
/// `Module.Error.mixedSources`, "mixed language targets require a tools
/// version of 6.5 or later"; the hobereau fence keeps the message and
/// names the milestone).
fn check_mixed_language(sources: &[String], target_path: &str) -> SwiftpmResult<()> {
    let has_swift = sources
        .iter()
        .any(|path| path_extension(Path::new(path)) == Some("swift"));
    let has_clang = sources.iter().any(|path| {
        path_extension(Path::new(path)).is_some_and(|ext| CLANG_EXTENSIONS.contains(&ext))
    });
    if has_swift && has_clang {
        return Err(SwiftpmError::SourceDiscovery {
            detail: format!(
                "target at '{target_path}' contains mixed language source files; mixed language \
                 targets require a tools version of 6.5 or later and are fenced until HM-43"
            ),
        });
    }
    Ok(())
}

/// The C99 name of a target (`spm_mangledToC99ExtendedIdentifier`): every
/// Unicode scalar inside [`C99_SCALAR_RANGES`] stays, every other one
/// becomes `_`.
pub(crate) fn c99name(name: &str) -> String {
    name.chars()
        .map(|ch| {
            let scalar = ch as u32;
            if C99_SCALAR_RANGES
                .iter()
                .any(|(low, high)| scalar >= *low && scalar <= *high)
            {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// Renders a path relative to `package_root` with `/` separators. Paths
/// outside the root cannot render — a walk invariant violation.
pub(crate) fn rel_string(package_root: &Path, path: &Path) -> SwiftpmResult<String> {
    path.strip_prefix(package_root)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .map_err(|_| SwiftpmError::SourceDiscovery {
            detail: format!(
                "internal: walked path '{}' is outside the package root",
                path.display()
            ),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c99_mangling_maps_invalid_scalars_to_underscores() {
        assert_eq!(c99name("MyLib"), "MyLib");
        assert_eq!(c99name("My-Clib"), "My_Clib");
        assert_eq!(c99name("a b.c"), "a_b_c");
        assert_eq!(c99name(""), "");
    }

    #[test]
    fn predefined_roots_follow_the_target_kind() {
        assert_eq!(
            predefined_roots(&TargetKind::Test).0,
            ["Tests", "Sources", "Source", "src", "srcs"]
        );
        assert_eq!(
            predefined_roots(&TargetKind::Executable).0,
            ["Sources", "Source", "src", "srcs"]
        );
        assert_eq!(
            predefined_roots(&TargetKind::Plugin {
                capability: crate::manifest::PluginCapability::BuildTool
            })
            .0,
            ["Plugins"]
        );
    }

    #[test]
    fn file_rules_match_the_builtin_rule_tables() {
        let tools = ToolsVersion::parse("5.9").expect("parses");
        assert_eq!(file_rule(Path::new("a.swift"), tools), Rule::Compile);
        assert_eq!(file_rule(Path::new("a.mm"), tools), Rule::Compile);
        assert_eq!(file_rule(Path::new("a.s"), tools), Rule::Compile);
        assert_eq!(file_rule(Path::new("a.modulemap"), tools), Rule::ModuleMap);
        assert_eq!(file_rule(Path::new("a.h"), tools), Rule::Header);
        assert_eq!(file_rule(Path::new("a.xcassets"), tools), Rule::Resource);
        assert_eq!(file_rule(Path::new("a.txt"), tools), Rule::None);
    }
}
