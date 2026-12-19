//! The `DocC` documentation actions (HM-114): symbol graph extraction
//! (`swiftc -emit-symbol-graph`, `clang -extract-api`), `docc convert`,
//! the deterministic static-hosting transform, `.docc` auto-detection and
//! the symbol-graph-only fallback — planned as cached graph actions over
//! the same key discipline as the compile actions.
//!
//! The plan is host-independent: every action's argv is the documented
//! tool surface (repo-relative), keyed by input digests under
//! [`Domain::Doc`]. Execution rides the single process seam
//! (`ToolDriver`, the [`hbr_graph::Action`] contract); a host without
//! `docc` fails the spawn through that seam, and the `hobereau doc`
//! front end probes the binary first and refuses typed (`HBR-0633`) —
//! never a faked convert.
//!
//! Design tradeoff (HM-114): the planned `docc convert` argv carries no
//! `--hosting-base-path` — the static hosting transform below is the
//! single owner of base-path rewriting, so the pass stays deterministic,
//! testable on any host (T1/T2) and idempotent, instead of being split
//! between docc's own flag and a post-pass.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionKey, Domain};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::{Digest, PathToken, write_atomic};
use hbr_graph::{Action, ActionId, ActionKind, ActionOutput, ExecCtx};
use hbr_model::Target;

use crate::actions::{build_key, digest_input, expect_ok, scrubbed_env};
use crate::clang::source_language;
use crate::error::{CompileError, CompileResult};
use crate::swift::ModuleProduct;

/// The tool a symbol-graph extraction action runs (HM-114 scope line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolGraphTool {
    /// `swiftc -emit-symbol-graph` over the target's Swift sources.
    Swift,
    /// `clang -extract-api` over one C-family translation unit.
    Clang,
}

/// What `.docc` auto-detection found under a target's source roots
/// (HM-114; the plan refuses an invalid or ambiguous catalog typed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogDetection {
    /// No `.docc` catalog under the target's source roots — the
    /// symbol-graph-only fallback applies (A3).
    None,
    /// Exactly one catalog, repo-relative, with a valid `Info.plist`.
    One(String),
}

/// The per-target documentation options (HM-114).
#[derive(Clone, Debug, Default)]
pub struct DoccOptions {
    /// The A3 fallback: synthesize a minimal catalog when the target has
    /// none, so the convert still produces symbol-graph-only docs.
    pub symbol_graph_only: bool,
    /// The static hosting base path for [`apply_hosting_transform`]
    /// (planning never consumes it; the transform validates it).
    pub hosting_base_path: Option<String>,
}

/// The synthesized minimal catalog of the A3 fallback: the module
/// identity `Info.plist` plus nothing else — the extracted symbol graphs
/// ride the convert's `--additional-symbol-graph-dir`, never invented
/// catalog content. The bytes are deterministic (no clock, no absolute
/// paths), so the same target plans byte-identical catalogs on every host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SynthesizedCatalog {
    /// The repo-relative catalog path the convert consumes.
    pub catalog_rel: String,
    /// The catalog's files, catalog-relative path to bytes.
    pub files: BTreeMap<String, String>,
}

/// One planned action's golden block: the id, the documented argv and the
/// content-addressed key (the A1 golden's source).
#[derive(Clone, Debug)]
pub struct DoccPlanEntry {
    /// The action id (`docc:symbol-graph:swift:App:App`).
    pub id: String,
    /// The documented argv (repo-relative).
    pub argv: Vec<String>,
    /// The action's cache key (`hbr:v1:doc:<hex>`).
    pub key: String,
}

/// The planned documentation actions for one target (HM-114): the
/// symbol-graph extraction actions (one per language) and the
/// `docc convert` over the detected or synthesized catalog. The shape
/// mirrors [`crate::TargetCompilePlan`] so a pipeline can append the
/// actions to the build graph unchanged.
pub struct DoccPlan {
    /// The graph actions, dependency-first (extractions, then convert).
    pub actions: Vec<Arc<dyn Action>>,
    /// The per-action golden blocks, in plan order.
    pub entries: Vec<DoccPlanEntry>,
    /// The repo-relative catalog the convert consumes (detected or
    /// synthesized).
    pub catalog_rel: String,
    /// The synthesized catalog when the A3 fallback applied.
    pub synthesized_catalog: Option<SynthesizedCatalog>,
    /// The repo-relative output dir every action writes into
    /// (`build/docs/<target>`).
    pub output_dir: String,
}

impl std::fmt::Debug for DoccPlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DoccPlan")
            .field(
                "actions",
                &self
                    .actions
                    .iter()
                    .map(|action| action.id().to_string())
                    .collect::<Vec<_>>(),
            )
            .field("catalog_rel", &self.catalog_rel)
            .field("synthesized_catalog", &self.synthesized_catalog)
            .field("output_dir", &self.output_dir)
            .finish_non_exhaustive()
    }
}

impl DoccPlan {
    /// The root-erased golden render: one `id / argv / key` block per
    /// action, in plan order. The argvs are repo-relative by
    /// construction and the keys are content addresses, so the render is
    /// stable across hosts and roots (the A1 golden).
    #[must_use]
    pub fn rendered(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(&entry.id);
            out.push('\n');
            out.push_str("  argv: ");
            out.push_str(&entry.argv.join(" "));
            out.push('\n');
            out.push_str("  key: ");
            out.push_str(&entry.key);
            out.push('\n');
        }
        out.trim_end_matches('\n').to_owned()
    }
}

/// One symbol-graph extraction action (HM-114 A1): `swiftc
/// -emit-symbol-graph` over the target's Swift sources or `clang
/// -extract-api` over one C-family translation unit, keyed by the source
/// digests under [`Domain::Doc`].
pub struct SymbolGraphAction {
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
    env_path: String,
    id: ActionId,
    key: ActionKey,
    /// The extraction tool this action runs.
    pub tool: SymbolGraphTool,
    /// The documented argv (repo-relative, cwd = root).
    pub argv: Vec<String>,
    /// The repo-relative output the extraction declares.
    pub out_rel: String,
}

impl Action for SymbolGraphAction {
    fn kind(&self) -> ActionKind {
        ActionKind::custom("docc")
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, hbr_diag::Diagnostic> {
        let response = invoke_docc(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "docc", &self.root)?;
        let payload = std::fs::read(self.root.join(&self.out_rel)).map_err(|error| {
            doc_diagnostic(self.id.as_str())(CompileError::DoccOutputMissing {
                detail: format!("{} is unreadable: {error}", self.out_rel),
            })
        })?;
        Ok(ActionOutput { payload })
    }
}

impl SymbolGraphAction {
    /// The action's id (`docc:symbol-graph:<tool>:<target>:<module|tu>`).
    #[must_use]
    pub fn id(&self) -> &ActionId {
        &self.id
    }

    /// The action's cache key.
    #[must_use]
    pub fn key(&self) -> &ActionKey {
        &self.key
    }
}

/// One `docc convert` action (HM-114 A1): the documented convert surface
/// over the detected (or synthesized) catalog, depending on the target's
/// extraction actions and keyed by the catalog file digests plus the
/// extraction keys. The run materializes a synthesized catalog before the
/// invocation (the VFS-overlay pattern: declared content written before
/// the tool runs) and reads the whole output tree back as the CAS
/// payload.
pub struct DoccConvertAction {
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
    env_path: String,
    id: ActionId,
    key: ActionKey,
    /// The documented argv (repo-relative, cwd = root).
    pub argv: Vec<String>,
    /// The repo-relative output dir the convert declares.
    pub out_dir: String,
    /// The synthesized catalog written before the invocation, when the
    /// A3 fallback synthesized one.
    catalog_materialization: Option<SynthesizedCatalog>,
    deps: Vec<ActionId>,
}

impl Action for DoccConvertAction {
    fn kind(&self) -> ActionKind {
        ActionKind::custom("docc")
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, hbr_diag::Diagnostic> {
        if let Some(catalog) = &self.catalog_materialization {
            let catalog_root = self.root.join(&catalog.catalog_rel);
            std::fs::create_dir_all(&catalog_root).map_err(|error| {
                doc_diagnostic(self.id.as_str())(CompileError::DoccOutputMissing {
                    detail: format!(
                        "the synthesized catalog {} is not writable: {error}",
                        catalog.catalog_rel
                    ),
                })
            })?;
            for (rel, content) in &catalog.files {
                write_atomic(&catalog_root.join(rel), content.as_bytes()).map_err(|error| {
                    doc_diagnostic(self.id.as_str())(CompileError::DoccOutputMissing {
                        detail: format!(
                            "the synthesized catalog {} is not writable: {error}",
                            catalog.catalog_rel
                        ),
                    })
                })?;
            }
        }
        let response = invoke_docc(&self.argv, &self.env_path, &self.root, &*self.driver, ctx)?;
        expect_ok(response, "docc", &self.root)?;
        let output_root = self.root.join(&self.out_dir);
        let files = sorted_tree(&output_root).map_err(|error| {
            doc_diagnostic(self.id.as_str())(CompileError::DoccOutputMissing {
                detail: format!("{} is unreadable: {error}", self.out_dir),
            })
        })?;
        if files.is_empty() {
            return Err(doc_diagnostic(self.id.as_str())(
                CompileError::DoccOutputMissing {
                    detail: format!("the convert output dir {} is empty", self.out_dir),
                },
            ));
        }
        let mut product = ModuleProduct::new();
        for rel in &files {
            let bytes = std::fs::read(output_root.join(rel)).map_err(|error| {
                doc_diagnostic(self.id.as_str())(CompileError::DoccOutputMissing {
                    detail: format!("{} is unreadable: {error}", self.out_dir),
                })
            })?;
            product.push(format!("{}/{}", self.out_dir, rel), bytes);
        }
        Ok(ActionOutput {
            payload: product.encode(),
        })
    }
}

impl DoccConvertAction {
    /// The action's id (`docc:convert:<target>`).
    #[must_use]
    pub fn id(&self) -> &ActionId {
        &self.id
    }

    /// The action's cache key.
    #[must_use]
    pub fn key(&self) -> &ActionKey {
        &self.key
    }
}

/// The docc-spawn wrapper over the single process seam: the compile
/// actions' `invoke` stamps its requests `compile`; the documentation
/// actions stamp `docc` so the journal distinguishes the tool families.
fn invoke_docc(
    argv: &[String],
    env_path: &str,
    root: &Path,
    driver: &dyn ToolDriver,
    ctx: &ExecCtx,
) -> Result<ToolResponse, hbr_diag::Diagnostic> {
    let request = ToolRequest {
        argv: argv.to_vec(),
        env: scrubbed_env(env_path, ctx),
        cwd: root.to_path_buf(),
        tag: "docc".to_owned(),
        ..ToolRequest::default()
    };
    driver.run(&request)
}

/// The `.docc` auto-detection (HM-114): walks the parent directories of
/// the target's sources (recursively, each directory once, `.docc`
/// directories are leaves of the walk) and classifies the catalog set.
/// Zero catalogs is [`CatalogDetection::None`]; one catalog with an
/// `Info.plist` is [`CatalogDetection::One`]; a catalog without an
/// `Info.plist` refuses `HBR-0634` and two or more refuse `HBR-0635` —
/// both before any action is planned.
///
/// # Errors
///
/// [`CompileError::DoccCatalogInvalid`] (`HBR-0634`) when the single
/// found catalog carries no `Info.plist`;
/// [`CompileError::DoccCatalogAmbiguous`] (`HBR-0635`) when two or more
/// catalogs live under the target's source roots.
pub fn detect_catalogs(root: &Path, target: &Target) -> CompileResult<CatalogDetection> {
    let mut found: Vec<String> = Vec::new();
    let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
    for source in &target.sources {
        let Some(parent) = Path::new(source).parent() else {
            continue;
        };
        let dir = root.join(parent);
        if !dir.is_dir() || visited.contains(&dir) {
            continue;
        }
        walk_docc_catalogs(&dir, root, &mut visited, &mut found)?;
    }
    match found.len() {
        0 => Ok(CatalogDetection::None),
        1 => Ok(CatalogDetection::One(found.remove(0))),
        _ => Err(CompileError::DoccCatalogAmbiguous {
            detail: found.join(", "),
        }),
    }
}

/// Recursively collects `*.docc` directories under `dir` (repo-relative),
/// never descending into a found catalog nor revisiting a walked
/// directory, in sorted order. A found catalog without an `Info.plist`
/// refuses typed (`HBR-0634`).
fn walk_docc_catalogs(
    dir: &Path,
    root: &Path,
    visited: &mut BTreeSet<PathBuf>,
    found: &mut Vec<String>,
) -> CompileResult<()> {
    visited.insert(dir.to_path_buf());
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|error| CompileError::DoccCatalogInvalid {
            detail: format!("{} is unreadable: {error}", display_repo(root, dir)),
        })?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in entries {
        let name = entry
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        if entry.is_dir() {
            if docc_extension(&name) {
                let rel = display_repo(root, &entry);
                if !entry.join("Info.plist").is_file() {
                    return Err(CompileError::DoccCatalogInvalid {
                        detail: format!("{rel} carries no Info.plist"),
                    });
                }
                found.push(rel);
            } else if !visited.contains(&entry) {
                walk_docc_catalogs(&entry, root, visited, found)?;
            }
        }
    }
    Ok(())
}

/// Plans the documentation actions for one target (HM-114): the
/// symbol-graph extraction per language over the target's sources, then
/// the `docc convert` over the detected or synthesized catalog. Every
/// action is keyed by input digests under [`Domain::Doc`] through the
/// same rewriter discipline as the compile actions.
///
/// # Errors
///
/// [`CompileError::SymbolGraphSourcesEmpty`] (`HBR-0638`) when the target
/// has no compilable sources; the [`detect_catalogs`] refusals and the
/// `HBR-0634` no-catalog-without-fallback refusal ride through;
/// [`CompileError::KeyInvalid`] (`HBR-0608`) when a key cannot be built.
///
/// # Panics
///
/// Only if `ActionId::new` rejects a `docc:*` id, which cannot happen:
/// every id is built from the sanitized module name, which is non-empty
/// for a target with sources (the empty-sources refusal precedes it).
pub fn docc_plan(
    config: &crate::CompileConfig,
    target: &Target,
    options: &DoccOptions,
) -> CompileResult<DoccPlan> {
    let module = crate::sanitize_module_name(&target.name);
    let swift_sources: Vec<&String> = target
        .sources
        .iter()
        .filter(|source| has_extension(source, "swift"))
        .collect();
    let clang_sources: Vec<&String> = target
        .sources
        .iter()
        .filter(|source| !has_extension(source, "swift") && source_language(source).is_some())
        .collect();
    if swift_sources.is_empty() && clang_sources.is_empty() {
        return Err(CompileError::SymbolGraphSourcesEmpty {
            detail: format!(
                "target {} carries no .swift or C-family source",
                target.name
            ),
        });
    }
    let output_dir = format!("build/docs/{module}");
    let detection = detect_catalogs(&config.root, target)?;
    let (catalog_rel, synthesized) = match (&detection, options.symbol_graph_only) {
        (CatalogDetection::One(catalog), _) => (catalog.clone(), None),
        (CatalogDetection::None, true) => {
            let synthesized = synthesize_catalog(&output_dir, &module);
            (synthesized.catalog_rel.clone(), Some(synthesized))
        }
        (CatalogDetection::None, false) => {
            return Err(CompileError::DoccCatalogInvalid {
                detail: format!(
                    "target {} declares no .docc catalog; request symbol-graph-only docs \
                     to synthesize one",
                    target.name
                ),
            });
        }
    };
    let mut actions: Vec<Arc<dyn Action>> = Vec::new();
    let mut entries: Vec<DoccPlanEntry> = Vec::new();
    let mut extraction_ids: Vec<ActionId> = Vec::new();
    let mut extraction_keys: BTreeMap<String, String> = BTreeMap::new();
    if !swift_sources.is_empty() {
        let argv: Vec<String> = [
            "swiftc".to_owned(),
            "-module-name".to_owned(),
            module.clone(),
            "-emit-symbol-graph".to_owned(),
            "-emit-symbol-graph-dir".to_owned(),
            output_dir.clone(),
        ]
        .into_iter()
        .chain(swift_sources.iter().map(|source| (*source).clone()))
        .collect();
        let out_rel = format!("{output_dir}/{module}.symbols.json");
        let mut inputs = BTreeMap::new();
        for source in &swift_sources {
            let token = source_token(source)?;
            let digest = digest_input(&config.root, &token)?;
            inputs.insert(token, digest);
        }
        let mut settings = BTreeMap::new();
        settings.insert("module".to_owned(), module.clone());
        let key = build_key(config, Domain::Doc, &argv, inputs, settings)?;
        let id = ActionId::new(format!("docc:symbol-graph:swift:{module}"))
            .expect("module ids are valid");
        extraction_ids.push(id.clone());
        extraction_keys.insert(id.to_string(), key.to_string());
        entries.push(DoccPlanEntry {
            id: id.to_string(),
            argv: argv.clone(),
            key: key.to_string(),
        });
        actions.push(Arc::new(SymbolGraphAction {
            root: config.root.clone(),
            driver: Arc::clone(&config.driver),
            env_path: config.env_path.clone(),
            id,
            key,
            tool: SymbolGraphTool::Swift,
            argv,
            out_rel,
        }));
    }
    for source in &clang_sources {
        let stem = Path::new(source.as_str())
            .file_stem()
            .map_or_else(|| module.clone(), |stem| stem.to_string_lossy().to_string());
        let out_rel = format!("{output_dir}/{stem}.symbols.json");
        let argv = vec![
            "clang".to_owned(),
            "-extract-api".to_owned(),
            "--extract-api-output-path".to_owned(),
            out_rel.clone(),
            (*source).clone(),
        ];
        let token = source_token(source)?;
        let mut inputs = BTreeMap::new();
        let digest = digest_input(&config.root, &token)?;
        inputs.insert(token, digest);
        let mut settings = BTreeMap::new();
        settings.insert("module".to_owned(), module.clone());
        let key = build_key(config, Domain::Doc, &argv, inputs, settings)?;
        let id = ActionId::new(format!("docc:symbol-graph:clang:{module}:{stem}"))
            .expect("module ids are valid");
        extraction_ids.push(id.clone());
        extraction_keys.insert(id.to_string(), key.to_string());
        entries.push(DoccPlanEntry {
            id: id.to_string(),
            argv: argv.clone(),
            key: key.to_string(),
        });
        actions.push(Arc::new(SymbolGraphAction {
            root: config.root.clone(),
            driver: Arc::clone(&config.driver),
            env_path: config.env_path.clone(),
            id,
            key,
            tool: SymbolGraphTool::Clang,
            argv,
            out_rel,
        }));
    }
    // The convert rides the catalog's file digests plus every extraction
    // key (the TU-rides-PCH discipline: a dependent's key carries the
    // dependency's key), so an extraction rekey rekeys the convert.
    let mut inputs = BTreeMap::new();
    if let Some(catalog) = &synthesized {
        for (rel, content) in &catalog.files {
            let token = catalog_file_token(&catalog.catalog_rel, rel)?;
            inputs.insert(token, Digest::of_bytes(content.as_bytes()));
        }
    } else {
        let catalog_root = config.root.join(&catalog_rel);
        for rel in sorted_tree(&catalog_root).map_err(|error| CompileError::DoccCatalogInvalid {
            detail: format!("{catalog_rel} is unreadable: {error}"),
        })? {
            let token = catalog_file_token(&catalog_rel, &rel)?;
            let digest = digest_input(&config.root, &token)?;
            inputs.insert(token, digest);
        }
    }
    let mut settings = BTreeMap::new();
    settings.insert("module".to_owned(), module.clone());
    for (id, key) in &extraction_keys {
        settings.insert(format!("dep:{id}"), key.clone());
    }
    let argv = vec![
        "docc".to_owned(),
        "convert".to_owned(),
        catalog_rel.clone(),
        "--output-path".to_owned(),
        format!("{output_dir}/output"),
        "--diagnostics-file".to_owned(),
        format!("{output_dir}/diagnostics.json"),
        "--additional-symbol-graph-dir".to_owned(),
        output_dir.clone(),
    ];
    let convert_key = build_key(config, Domain::Doc, &argv, inputs, settings)?;
    let convert_id = ActionId::new(format!("docc:convert:{module}")).expect("module ids are valid");
    entries.push(DoccPlanEntry {
        id: convert_id.to_string(),
        argv: argv.clone(),
        key: convert_key.to_string(),
    });
    actions.push(Arc::new(DoccConvertAction {
        root: config.root.clone(),
        driver: Arc::clone(&config.driver),
        env_path: config.env_path.clone(),
        id: convert_id,
        key: convert_key,
        argv,
        out_dir: format!("{output_dir}/output"),
        catalog_materialization: synthesized.clone(),
        deps: extraction_ids,
    }));
    Ok(DoccPlan {
        actions,
        entries,
        catalog_rel,
        synthesized_catalog: synthesized,
        output_dir,
    })
}

/// The source's repo-relative [`PathToken`] (`HBR-0603` outside the root).
fn source_token(source: &str) -> CompileResult<PathToken> {
    PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
        path: source.to_owned(),
    })
}

/// The catalog file's repo-relative [`PathToken`].
fn catalog_file_token(catalog_rel: &str, rel: &str) -> CompileResult<PathToken> {
    PathToken::new(format!("{catalog_rel}/{rel}")).map_err(|_| CompileError::DepPathOutside {
        path: catalog_rel.to_owned(),
    })
}

/// The A3 fallback's synthesized minimal catalog: one deterministic
/// `Info.plist` carrying the module identity (the real docc's minimum:
/// `CFBundleIdentifier` + `CFBundleName`). The extracted symbol graphs
/// ride the convert's `--additional-symbol-graph-dir`, so the catalog
/// carries no invented content.
fn synthesize_catalog(output_dir: &str, module: &str) -> SynthesizedCatalog {
    let mut files = BTreeMap::new();
    files.insert(
        "Info.plist".to_owned(),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n\t\
             <key>CFBundleIdentifier</key>\n\t\
             <string>hobereau.{module}</string>\n\t\
             <key>CFBundleName</key>\n\t\
             <string>{module}</string>\n\
             </dict>\n</plist>\n"
        ),
    );
    SynthesizedCatalog {
        catalog_rel: format!("{output_dir}/{module}.docc"),
        files,
    }
}

/// The static hosting transform (HM-114 A2): rewrites every
/// root-absolute reference in the generated tree's text files to the
/// base-path-prefixed form, leaving binary assets byte-identical and
/// already-based references untouched (the pass is idempotent).
///
/// The rewritten forms (documented, conservative — a miss defers to the
/// tool's own base handling, never corrupts):
///
/// - quoted literals `"<root-absolute path>"` and `'<root-absolute
///   path>'` in `.html`, `.js`, `.json` and `.css` (HTML attribute
///   values, JS strings and JSON values share the shape);
/// - unquoted `url(<root-absolute path>)` in `.css`.
///
/// A root-absolute path is `/` followed by a path whose first character
/// is alphanumeric or `_` (so `//cdn`, `/` and `#anchors` stay
/// untouched), and which is not already the base prefix.
///
/// # Errors
///
/// [`CompileError::HostingBasePathInvalid`] (`HBR-0636`) when the base
/// path fails [`validate_hosting_base_path`];
/// [`CompileError::DoccOutputMissing`] (`HBR-0637`) when a text file is
/// unreadable or unwritable.
pub fn apply_hosting_transform(root: &Path, base: &str) -> CompileResult<HostingReport> {
    validate_hosting_base_path(base)?;
    let mut report = HostingReport {
        rewritten: 0,
        files: 0,
    };
    for rel in sorted_tree(root).map_err(|error| CompileError::DoccOutputMissing {
        detail: format!("{} is unreadable: {error}", root.display()),
    })? {
        if !is_transformable(&rel) {
            continue;
        }
        let path = root.join(&rel);
        let bytes = std::fs::read(&path).map_err(|error| CompileError::DoccOutputMissing {
            detail: format!("{rel} is unreadable: {error}"),
        })?;
        let text = String::from_utf8(bytes).map_err(|error| CompileError::DoccOutputMissing {
            detail: format!("{rel} is not UTF-8 text: {error}"),
        })?;
        let (rewritten, count) = rewrite_references(&text, base);
        if count > 0 {
            write_atomic(&path, rewritten.as_bytes()).map_err(|error| {
                CompileError::DoccOutputMissing {
                    detail: format!("{rel} is unwritable: {error}"),
                }
            })?;
            report.rewritten += count;
        }
        report.files += 1;
    }
    Ok(report)
}

/// The transform's per-run report: how many references were rewritten
/// across how many text files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostingReport {
    /// The total rewritten reference count.
    pub rewritten: usize,
    /// The text files the transform visited.
    pub files: usize,
}

/// Validates the static hosting base path (HM-114 A2 guard): a rooted URL
/// prefix — a leading slash, no protocol-relative double slash, no `..`
/// or `.` segment, no empty segment, no trailing slash, and only URL-safe
/// characters (alphanumerics, `-`, `_`, `.`).
///
/// # Errors
///
/// [`CompileError::HostingBasePathInvalid`] (`HBR-0636`) for every rule
/// violation.
pub fn validate_hosting_base_path(base: &str) -> Result<(), CompileError> {
    let refuse = |detail: String| CompileError::HostingBasePathInvalid { detail };
    if base.is_empty() {
        return Err(refuse("the base path is empty".to_owned()));
    }
    if !base.starts_with('/') {
        return Err(refuse(format!("{base:?} does not start with /")));
    }
    if base.starts_with("//") {
        return Err(refuse(format!("{base:?} is protocol-relative")));
    }
    if base == "/" {
        return Err(refuse(
            "the bare root rewrites nothing; pass a named prefix".to_owned(),
        ));
    }
    if base.ends_with('/') {
        return Err(refuse(format!("{base:?} carries a trailing slash")));
    }
    for segment in base[1..].split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(refuse(format!("{base:?} carries the segment {segment:?}")));
        }
        if !segment.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'.'
        }) {
            return Err(refuse(format!("{base:?} carries a non-URL-safe character")));
        }
    }
    Ok(())
}

/// The canonical tree digest (HM-114 A2): BLAKE3 over the sorted walk's
/// `<repo-relative path>\0<content>` records. Root-agnostic — the same
/// logical tree under two roots digests identically, which is exactly the
/// A2 determinism pin.
///
/// # Errors
///
/// [`CompileError::DoccOutputMissing`] (`HBR-0637`) when a file is
/// unreadable.
pub fn docc_tree_digest(root: &Path) -> CompileResult<String> {
    let files = sorted_tree(root).map_err(|error| CompileError::DoccOutputMissing {
        detail: format!("{} is unreadable: {error}", root.display()),
    })?;
    let mut canonical = Vec::new();
    for rel in &files {
        let bytes =
            std::fs::read(root.join(rel)).map_err(|error| CompileError::DoccOutputMissing {
                detail: format!("{rel} is unreadable: {error}"),
            })?;
        canonical.extend_from_slice(rel.as_bytes());
        canonical.push(0x00);
        canonical.extend_from_slice(&bytes);
    }
    Ok(Digest::of_bytes(&canonical).to_hex())
}

/// The file extensions the transform rewrites (the docc output's text
/// files); everything else passes through byte-identical.
fn is_transformable(rel: &str) -> bool {
    ["html", "js", "json", "css"].iter().any(|extension| {
        rel.rsplit('.')
            .next()
            .is_some_and(|last| last.eq_ignore_ascii_case(extension))
    })
}

/// `true` when the path's last extension is `extension` (ASCII-case
/// insensitive — the catalog and source names the compilers accept).
fn has_extension(path: &str, extension: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case(extension) && path.contains('.'))
}

/// `true` when the directory name is a documentation catalog (`*.docc`,
/// ASCII-case insensitive).
fn docc_extension(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("docc") && name.contains('.'))
}

/// Rewrites the root-absolute references per the documented forms and
/// returns the new text plus the rewrite count. The scan is left to
/// right, every rewritten literal is emitted with the base prefix and the
/// scan resumes after it, so no rewrite output is re-scanned; the
/// base-prefixed skip keeps the pass idempotent.
fn rewrite_references(text: &str, base: &str) -> (String, usize) {
    let base_rel = base.trim_start_matches('/');
    let already_based = |path: &str| {
        path == base_rel || (path.starts_with(base_rel) && path[base_rel.len()..].starts_with('/'))
    };
    let root_absolute = |path: &str| -> bool {
        let Some(first) = path.chars().next() else {
            return false;
        };
        first.is_ascii_alphanumeric() || first == '_'
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut count = 0usize;
    while let Some(index) = rest.find(['/', '"', '\'']) {
        match rest[index..].chars().next() {
            // The quoted-literal form: `"` or `'` immediately followed by
            // `/<path>` and closed before the text ends.
            Some(quote @ ('"' | '\''))
                if rest[index + 1..].starts_with('/') && rest[index + 2..].contains(quote) =>
            {
                let path_start = index + 2;
                let path_end = path_start + rest[path_start..].find(quote).expect("checked");
                let path = &rest[path_start..path_end];
                if root_absolute(path) && !already_based(path) {
                    out.push_str(&rest[..index]);
                    out.push(quote);
                    out.push_str(base);
                    out.push('/');
                    out.push_str(path);
                    out.push(quote);
                    count += 1;
                    rest = &rest[path_end..];
                } else {
                    out.push_str(&rest[..path_end]);
                    rest = &rest[path_end..];
                }
            }
            // The unquoted CSS `url(/<path>)` form.
            Some('/') if rest[..index].ends_with("url(") && rest[index..].contains(')') => {
                let path_end = index + 1 + rest[index + 1..].find(')').expect("checked");
                let path = &rest[index + 1..path_end];
                if root_absolute(path) && !already_based(path) {
                    out.push_str(&rest[..index]);
                    out.push_str(base);
                    out.push('/');
                    out.push_str(path);
                    count += 1;
                    rest = &rest[path_end..];
                } else {
                    out.push_str(&rest[..path_end]);
                    rest = &rest[path_end..];
                }
            }
            // Any other scanned character passes through untouched.
            _ => {
                out.push_str(&rest[..=index]);
                rest = &rest[index + 1..];
            }
        }
    }
    out.push_str(rest);
    (out, count)
}

/// The sorted repo-relative file list under `dir` (directories recursed,
/// plain files collected; the transform's determinism needs the sorted
/// order, not the walk order).
fn sorted_tree(dir: &Path) -> std::io::Result<Vec<String>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    walk_files(dir, dir, &mut found)?;
    found.sort();
    Ok(found)
}

fn walk_files(dir: &Path, root: &Path, found: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, root, found)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .to_string();
            found.push(rel);
        }
    }
    Ok(())
}

/// Renders `path` relative to `root` when inside it (the refusal
/// details' repo-relative discipline), else the raw path.
fn display_repo(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).map_or_else(
        |_| path.to_string_lossy().to_string(),
        |rel| rel.to_string_lossy().to_string(),
    )
}

/// Wraps a [`CompileError`] into the action id's typed
/// [`hbr_diag::Diagnostic`] (the `HBR-0637` read-back refusals).
fn doc_diagnostic(id: &str) -> impl Fn(CompileError) -> hbr_diag::Diagnostic + '_ {
    move |error| error.diagnostic().with_context("action_id", id)
}
