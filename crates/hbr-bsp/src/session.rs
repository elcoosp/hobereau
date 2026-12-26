//! The transport-agnostic BSP session: one JSON-RPC message in
//! ([`BspSession::handle`]), the ordered responses/notifications out —
//! over the REAL planning stack.
//!
//! The workspace lowers exactly once at open time through the real
//! importers (`hbr_swiftpm` for a `Package.swift`, `hbr_pbxproj` for an
//! `.xcodeproj`); the settings expand through the canonical stack
//! ([`hbr_model::resolved_settings`], the session's setting overrides
//! riding its CLI layer); the compiler arguments come from the real
//! `hbr-compile` factories with the hermeticity tokens resolved
//! ([`crate::options::resolve_tokens`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use hbr_compile::{ClangCompilePlan, SwiftCompilePlan, clang_compile_argv, swift_compile_argv};
use hbr_model::{Platform, Product, Project, SettingsContext, Target};

use crate::compile::daemon_compile_edge;
use crate::error::BspError;
use crate::options::resolve_tokens;
use crate::proto::{
    BuildTarget, BuildTargetCapabilities, BuildTargetIdentifier, CompileParams, CompileProvider,
    CompileReport, InitializeParams, InitializeResult, PrepareParams, PrepareResult,
    RegisterAction, RegisterForChangesParams, ServerCapabilities, SourceKitOptionsChangedParams,
    SourceKitOptionsParams, SourceKitOptionsResult, SourcesItem, SourcesParams, SourcesResult,
    TaskFinishParams, TaskId, TaskProgressParams, TaskStartParams, TaskStatus, TextDocument,
    WorkspaceBuildTargetsResult,
};
use crate::rpc::{Message, RequestId, ResponseError};

/// The settings keys the options synthesis expands (the same set HM-40's
/// conformance engine drives — the sourceKitOptions consistency test
/// compares against the plan over exactly these).
pub const PLANNED_SETTINGS_KEYS: [&str; 9] = [
    "COMPILER_INDEX_STORE_ENABLE",
    "FRAMEWORK_SEARCH_PATHS",
    "HEADER_SEARCH_PATHS",
    "OTHER_SWIFT_FLAGS",
    "SWIFT_COMPILATION_MODE",
    "SWIFT_OBJC_INTERFACE_HEADER_NAME",
    "SWIFT_OPTIMIZATION_LEVEL",
    "SWIFT_STRICT_CONCURRENCY",
    "SWIFT_VERSION",
];

/// The platform the session plans for (the samples plan macOS; the
/// destination model lands with the platform rows' own seams).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPlatform {
    /// macOS (the legacy triple stem).
    MacOs,
}

impl From<SessionPlatform> for Platform {
    fn from(platform: SessionPlatform) -> Self {
        match platform {
            SessionPlatform::MacOs => Platform::MacOs,
        }
    }
}

/// The session configuration: everything the real seams need, nothing
/// keyed or cached (execution data only — A.6).
#[derive(Clone, Debug)]
pub struct BspSessionConfig {
    /// The workspace root (the `initialize` root URI's path).
    pub workspace_root: PathBuf,
    /// The configuration name (`Debug`).
    pub configuration: String,
    /// The probed SDK root (`-sdk` / `-isysroot`).
    pub sdk_root: Option<PathBuf>,
    /// The derived-data root (`None` derives under the workspace).
    pub derived_root: Option<PathBuf>,
    /// The toolchain fingerprint scoping the module cache.
    pub toolchain_fingerprint: String,
    /// The platform the session plans for.
    pub platform: SessionPlatform,
    /// The daemon socket directory (`None` = the default).
    pub socket_dir: Option<PathBuf>,
    /// The environment the build edge receives (scrubbed upstream).
    pub env: BTreeMap<String, String>,
}

/// The BSP session over one lowered workspace.
#[derive(Debug)]
pub struct BspSession {
    /// The configuration the session opened with.
    config: BspSessionConfig,
    /// The project name (the URI namespace).
    project_name: String,
    /// The real target table (the importers' lowering).
    targets: Vec<Target>,
    /// The files registered for option-change pushes (per-file plus the
    /// per-target registrations).
    registered_files: BTreeSet<String>,
    registered_targets: BTreeSet<String>,
    /// The last computed argv per registered file (the change detector).
    last_options: BTreeMap<String, Vec<String>>,
    /// The CLI-layer setting overrides (A3's settings change).
    overrides: BTreeMap<String, String>,
    /// `true` after the `exit` notification (the stdio loop's stop).
    exit_requested: bool,
}

impl BspSession {
    /// Opens a session over the workspace root: lowers through the real
    /// importer (Package.swift → hbr-swiftpm, .xcodeproj → hbr-pbxproj).
    ///
    /// # Errors
    ///
    /// [`BspError::WorkspaceUnsupported`] when no importable project
    /// lives at the root; the importers' own diagnostics wrap into
    /// [`BspError::WorkspaceUnsupported`] with the underlying message.
    pub fn open(config: &BspSessionConfig) -> crate::error::BspResult<Self> {
        let root = &config.workspace_root;
        let package_manifest = root.join("Package.swift");
        let (project, targets) = if package_manifest.is_file() {
            let text = std::fs::read_to_string(&package_manifest).map_err(|error| {
                BspError::WorkspaceUnsupported {
                    detail: format!("Package.swift does not read ({error})"),
                }
            })?;
            let package = hbr_swiftpm::parse_manifest(&text).map_err(|reason| {
                BspError::WorkspaceUnsupported {
                    detail: format!(
                        "Package.swift is outside the declarative subset ({})",
                        reason.detail
                    ),
                }
            })?;
            let lowered = hbr_swiftpm::lower_package_at(root, &package, None).map_err(|error| {
                BspError::WorkspaceUnsupported {
                    detail: error.diagnostic().message().to_owned(),
                }
            })?;
            (Project::new(package.name.clone()), lowered.targets)
        } else {
            let mut xcodeprojs = Vec::new();
            let entries =
                std::fs::read_dir(root).map_err(|error| BspError::WorkspaceUnsupported {
                    detail: format!("the root does not list ({error})"),
                })?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && path
                        .extension()
                        .is_some_and(|extension| extension == "xcodeproj")
                {
                    xcodeprojs.push(path);
                }
            }
            xcodeprojs.sort();
            let xcodeproj = xcodeprojs
                .first()
                .ok_or_else(|| BspError::WorkspaceUnsupported {
                    detail: String::from("no Package.swift and no .xcodeproj"),
                })?;
            let pbxproj_path = xcodeproj.join("project.pbxproj");
            let text = std::fs::read_to_string(&pbxproj_path).map_err(|error| {
                BspError::WorkspaceUnsupported {
                    detail: format!("project.pbxproj does not read ({error})"),
                }
            })?;
            let project = hbr_pbxproj::import_project(&text, root).map_err(|error| {
                BspError::WorkspaceUnsupported {
                    detail: error.diagnostic().message().to_owned(),
                }
            })?;
            let targets = project.targets.clone();
            (project, targets)
        };
        Ok(BspSession {
            config: config.clone(),
            project_name: project.name.clone(),
            targets,
            registered_files: BTreeSet::new(),
            registered_targets: BTreeSet::new(),
            last_options: BTreeMap::new(),
            overrides: BTreeMap::new(),
            exit_requested: false,
        })
    }

    /// The configuration the session opened with.
    #[must_use]
    pub fn config(&self) -> &BspSessionConfig {
        &self.config
    }

    /// `true` once the `exit` notification arrived.
    #[must_use]
    pub fn should_exit(&self) -> bool {
        self.exit_requested
    }

    /// `workspace/buildTargets`: the real target table, deterministic
    /// (sorted by URI).
    #[must_use]
    pub fn workspace_build_targets(&self) -> WorkspaceBuildTargetsResult {
        let mut targets: Vec<BuildTarget> = self
            .targets
            .iter()
            .map(|target| self.build_target_of(target))
            .collect();
        targets.sort_by(|left, right| left.id.uri.cmp(&right.id.uri));
        WorkspaceBuildTargetsResult { targets }
    }

    /// The BSP target for one model target.
    fn build_target_of(&self, target: &Target) -> BuildTarget {
        let mut languages = BTreeSet::new();
        for source in &target.sources {
            if let Some(extension) = std::path::Path::new(source)
                .extension()
                .and_then(|e| e.to_str())
            {
                languages.insert(match extension {
                    "swift" => String::from("swift"),
                    "c" => String::from("c"),
                    "cc" | "cpp" | "cxx" => String::from("cpp"),
                    "m" => String::from("objective-c"),
                    "mm" => String::from("objective-c++"),
                    _ => continue,
                });
            }
        }
        let tag = match target.product {
            Product::Application => "application",
            Product::TestBundle => "test",
            _ => "library",
        };
        BuildTarget {
            id: self.target_id(target),
            display_name: target.name.clone(),
            base_directory: Some(self.file_uri("")),
            tags: vec![tag.to_owned()],
            capabilities: BuildTargetCapabilities::default(),
            language_ids: languages.into_iter().collect(),
            dependencies: Vec::new(),
        }
    }

    /// The deterministic target URI: `bsp://<project>/<target>`.
    fn target_id(&self, target: &Target) -> BuildTargetIdentifier {
        BuildTargetIdentifier {
            uri: format!("bsp://{}/{}", self.project_name, target.name),
        }
    }

    /// The concrete `file://` URI for a repo-relative path.
    fn file_uri(&self, relative: &str) -> String {
        let root = &self.config.workspace_root;
        if relative.is_empty() {
            format!("file://{}", root.to_string_lossy())
        } else {
            format!("file://{}", root.join(relative).to_string_lossy())
        }
    }

    /// Maps a document URI (concrete or `@repo`-anchored) to the
    /// repo-relative path it names; `None` when the URI names nothing
    /// under the workspace (including a `..` escape or a URI outside the
    /// root).
    ///
    /// The concrete form resolves through the canonical filesystem path,
    /// so a client that opened the checkout through a symlink (or macOS
    /// `/var` versus `/private/var`) still reaches the same target table.
    #[must_use]
    fn relative_of_uri(&self, uri: &str) -> Option<String> {
        // The anchored fixture form: everything after `file://@repo/` is
        // already repo-relative.
        if let Some(relative) = uri.strip_prefix("file://@repo/") {
            return safe_relative(relative);
        }
        // The concrete wire form: strip the scheme, then the root prefix.
        // Both sides canonicalize so a symlinked or non-canonical client
        // path resolves to the same file; any `..` component and a path
        // outside the canonical root are refused, never joined.
        let path = Path::new(uri.strip_prefix("file://")?);
        if path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return None;
        }
        let root = &self.config.workspace_root;
        let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let canonical_path = canonicalize_existing(path).unwrap_or_else(|| path.to_path_buf());
        let relative = canonical_path
            .strip_prefix(&canonical_root)
            .or_else(|_| path.strip_prefix(root))
            .ok()?;
        safe_relative(&relative.to_string_lossy())
    }

    /// The model target a repo-relative source belongs to.
    fn target_of_source(&self, relative: &str) -> Option<&Target> {
        self.targets
            .iter()
            .find(|target| target.sources.iter().any(|source| source == relative))
    }

    /// `buildTarget/sources`: the real target table's files, sorted.
    ///
    /// # Errors
    ///
    /// [`BspError::TargetUnknown`] for a URI outside the table.
    pub fn sources(&self, params: &SourcesParams) -> crate::error::BspResult<SourcesResult> {
        let mut items = Vec::new();
        for identifier in &params.targets {
            let target = self.target_of_id(identifier)?;
            let mut documents: Vec<crate::proto::SourceItem> = target
                .sources
                .iter()
                .map(|source| crate::proto::SourceItem {
                    uri: self.file_uri(source),
                    kind: crate::proto::SOURCE_ITEM_KIND_FILE,
                    generated: false,
                })
                .collect();
            documents.sort_by(|left, right| left.uri.cmp(&right.uri));
            items.push(SourcesItem {
                target: identifier.clone(),
                sources: documents,
            });
        }
        items.sort_by(|left, right| left.target.uri.cmp(&right.target.uri));
        Ok(SourcesResult { items })
    }

    /// Resolves a target URI against the real table.
    fn target_of_id(&self, identifier: &BuildTargetIdentifier) -> crate::error::BspResult<&Target> {
        self.targets
            .iter()
            .find(|target| self.target_id(target).uri == identifier.uri)
            .ok_or_else(|| BspError::TargetUnknown {
                detail: identifier.uri.clone(),
            })
    }

    /// `textDocument/sourceKitOptions`: the REAL planned argv with the
    /// tokens resolved (HM-106 A2).
    ///
    /// # Errors
    ///
    /// [`BspError::TargetUnknown`] / [`BspError::SourceUnknown`] when the
    /// document or target is unknown; [`BspError::OptionsPlanFailed`]
    /// when the real synthesis refuses.
    pub fn source_kit_options(
        &mut self,
        params: &SourceKitOptionsParams,
    ) -> crate::error::BspResult<SourceKitOptionsResult> {
        let relative = self
            .relative_of_uri(&params.text_document.uri)
            .ok_or_else(|| BspError::SourceUnknown {
                detail: params.text_document.uri.clone(),
            })?;
        // The requested target must exist; the file must belong to it
        // (the pull model names both).
        let target = self.target_of_id(&params.target)?;
        if !target.sources.contains(&relative) {
            return Err(BspError::SourceUnknown {
                detail: params.text_document.uri.clone(),
            });
        }
        let argv = self.synthesize_argv(&relative, target)?;
        let result = SourceKitOptionsResult {
            compiler_arguments: argv,
            working_directory: Some(self.config.workspace_root.to_string_lossy().to_string()),
        };
        self.last_options
            .insert(relative, result.compiler_arguments.clone());
        Ok(result)
    }

    /// The real synthesis chain for one repo-relative source: resolved
    /// settings (the CLI layer carries the session's overrides) → the
    /// real factory → token resolution.
    fn synthesize_argv(
        &self,
        relative: &str,
        target: &Target,
    ) -> crate::error::BspResult<Vec<String>> {
        let root = self.config.workspace_root.clone();
        let project = Project::new(self.project_name.clone());
        let context = SettingsContext::new(
            project.name.as_str(),
            target.name.as_str(),
            &self.config.configuration,
            Platform::from(self.config.platform),
        )
        .with_sdk("macosx");
        let keys: Vec<String> = PLANNED_SETTINGS_KEYS
            .iter()
            .map(|key| (*key).to_owned())
            .collect();
        let settings =
            hbr_model::resolved_settings(&project, target, &context, &self.overrides, &keys)
                .map_err(|error| BspError::OptionsPlanFailed {
                    detail: error.diagnostic().message().to_owned(),
                })?;
        let sdk_root = self.config.sdk_root.clone();
        let module_dir = format!("build/{}", target.name);
        let extension = std::path::Path::new(relative)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        let planned = if extension == "swift" {
            let plan = SwiftCompilePlan {
                module_name: target.name.as_str(),
                module_dir: &module_dir,
                sources: &target.sources,
                triple: &format!("arm64-apple-macos{}", target.min_os.as_str()),
                min_os: target.min_os.as_str(),
                settings: &settings,
                toolchain_fingerprint: &self.config.toolchain_fingerprint,
                parse_as_library: matches!(
                    target.product,
                    Product::Framework | Product::StaticLib | Product::DynamicLib
                ),
                num_threads: None,
                jobs: None,
                explicit_modules: false,
                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            };
            swift_compile_argv(&root, sdk_root.as_deref(), plan)
        } else {
            let language =
                hbr_compile::source_language(relative).ok_or_else(|| BspError::SourceUnknown {
                    detail: relative.to_owned(),
                })?;
            let object = format!("{module_dir}/{}.o", stem_of(relative));
            let plan = ClangCompilePlan {
                language,
                source: relative,
                output: &object,
                dep_file: &format!("{object}.d"),
                triple: &format!("arm64-apple-macos{}", target.min_os.as_str()),
                arch: "arm64",
                min_os: target.min_os.as_str(),
                settings: &settings,
                pch: None,
                module_files: &[],
                framework_dirs: &[],
                overlay: None,
                swift_header: None,
                link_backend: hbr_compile::LinkBackend::Ld64,
            };
            clang_compile_argv(&root, sdk_root.as_deref(), plan)
        }
        .map_err(|error| BspError::OptionsPlanFailed {
            detail: error.diagnostic().message().to_owned(),
        })?;
        let mut resolved = resolve_tokens(&planned, &root, sdk_root.as_deref());
        if extension == "swift" {
            // The Swift plan carries its inputs through the module's
            // output-file-map; `sourceKitOptions` is per-document, so the
            // queried file rides the argv as the editor's primary input
            // (sourcekitd refuses an argv that does not name the file).
            resolved.push(root.join(relative).to_string_lossy().to_string());
        }
        Ok(resolved)
    }

    /// `textDocument/registerForChanges`: adds/removes the push
    /// registrations (per file, or every file of a target).
    pub fn register_for_changes(&mut self, params: &RegisterForChangesParams) {
        match params.action {
            RegisterAction::Register => {
                if let Some(document) = &params.text_document
                    && let Some(relative) = self.relative_of_uri(&document.uri)
                {
                    self.registered_files.insert(relative);
                }
                if let Some(target) = &params.target {
                    self.registered_targets.insert(target.uri.clone());
                }
            }
            RegisterAction::Unregister => {
                if let Some(document) = &params.text_document
                    && let Some(relative) = self.relative_of_uri(&document.uri)
                {
                    self.registered_files.remove(&relative);
                    self.last_options.remove(&relative);
                }
                if let Some(target) = &params.target {
                    self.registered_targets.remove(&target.uri);
                }
            }
        }
    }

    /// Applies a CLI-layer setting override (the A3 "settings change")
    /// and returns the `build/sourceKitOptionsChanged` notifications for
    /// the affected registered files — exactly the files whose recomputed
    /// argv differs.
    ///
    /// # Errors
    ///
    /// [`BspError::OptionsPlanFailed`] when the recomputation refuses.
    pub fn apply_setting_override(
        &mut self,
        key: &str,
        value: &str,
    ) -> crate::error::BspResult<Vec<Message>> {
        self.overrides.insert(key.to_owned(), value.to_owned());
        self.change_notifications()
    }

    /// Recomputes every registered file's argv and renders the changed
    /// ones as notifications (A3).
    fn change_notifications(&mut self) -> crate::error::BspResult<Vec<Message>> {
        let mut notifications = Vec::new();
        let mut registered: Vec<String> = self.registered_files.iter().cloned().collect();
        // Per-target registrations push for every file of the target.
        for uri in &self.registered_targets {
            if let Some(target) = self
                .targets
                .iter()
                .find(|target| self.target_id(target).uri == *uri)
            {
                registered.extend(target.sources.iter().cloned());
            }
        }
        registered.sort();
        registered.dedup();
        for relative in registered {
            let Some(target) = self.target_of_source(&relative) else {
                continue;
            };
            let argv = self.synthesize_argv(&relative, target)?;
            let changed = self
                .last_options
                .get(&relative)
                .is_none_or(|previous| *previous != argv);
            self.last_options.insert(relative.clone(), argv.clone());
            if changed {
                notifications.push(Message::notification(
                    "build/sourceKitOptionsChanged",
                    serde_json::to_value(SourceKitOptionsChangedParams {
                        text_document: TextDocument {
                            uri: self.file_uri(&relative),
                            kind: Some(String::from("file")),
                            generate: None,
                        },
                        options: Some(SourceKitOptionsResult {
                            compiler_arguments: argv,
                            working_directory: Some(
                                self.config.workspace_root.to_string_lossy().to_string(),
                            ),
                        }),
                        reason: Some(String::from("settings-changed")),
                    })
                    .expect("notification serializes"),
                ));
            }
        }
        Ok(notifications)
    }

    /// `buildTarget/prepare`: validates the targets against the real
    /// table (the extension's empty result).
    ///
    /// # Errors
    ///
    /// [`BspError::TargetUnknown`] for a URI outside the table.
    pub fn prepare(&self, params: &PrepareParams) -> crate::error::BspResult<PrepareResult> {
        for identifier in &params.targets {
            self.target_of_id(identifier)?;
        }
        Ok(PrepareResult {})
    }

    /// `buildTarget/compile`: rides the real daemon seam
    /// ([`crate::compile::daemon_compile_edge`]) and folds the outcome
    /// into the task notifications plus the verdict — a successful run
    /// yields the report, a refusal yields the typed error with a
    /// failed `build/taskFinish` (the honest refusal the pin asserts:
    /// never a fake run).
    ///
    /// # Errors
    ///
    /// [`BspError::TargetUnknown`] for a URI outside the table;
    /// [`BspError::DaemonBuildFailed`] when the daemon edge refuses.
    ///
    /// # Panics
    ///
    /// Panics only if the typed notification params fail to serialize
    /// (a programmer error the DTO tests pin).
    pub fn compile(
        &mut self,
        params: &CompileParams,
    ) -> (crate::error::BspResult<CompileReport>, Vec<Message>) {
        for identifier in &params.targets {
            if let Err(error) = self.target_of_id(identifier) {
                return (Err(error), Vec::new());
            }
        }
        let target_name = params
            .targets
            .first()
            .map(|identifier| {
                identifier
                    .uri
                    .rsplit('/')
                    .next()
                    .unwrap_or(&identifier.uri)
                    .to_owned()
            })
            .unwrap_or_default();
        let task_root = TaskId {
            id: String::from("build"),
            parent: None,
        };
        let task_id = TaskId {
            id: format!("build:{target_name}"),
            parent: Some(String::from("build")),
        };
        let mut messages = vec![Message::notification(
            "build/taskStart",
            serde_json::to_value(TaskStartParams {
                task_id: task_root,
                event_time: None,
                message: Some(format!("compiling {target_name}")),
                data: None,
                data_kind: None,
            })
            .expect("taskStart serializes"),
        )];
        let mut progress: Vec<Message> = Vec::new();
        let outcome = daemon_compile_edge(&self.config, &params.arguments, &mut |line| {
            // The daemon's streamed build lines ride the progress task
            // (P7: one event model feeds every surface).
            progress.push(Message::notification(
                "build/taskProgress",
                serde_json::to_value(TaskProgressParams {
                    task_id: task_id.clone(),
                    event_time: None,
                    message: Some(line.to_owned()),
                    data: None,
                    data_kind: None,
                })
                .expect("progress serializes"),
            ));
        });
        messages.extend(progress);
        match outcome {
            Ok(verdict) => {
                messages.push(Message::notification(
                    "build/taskFinish",
                    serde_json::to_value(TaskFinishParams {
                        task_id,
                        event_time: None,
                        status: TaskStatus::Succeeded,
                        message: Some(verdict.clone()),
                        data: Some(serde_json::json!({
                            "originId": params.origin_id,
                            "target": params.targets.first().map(|target| target.uri.clone()),
                        })),
                        data_kind: Some(String::from("compile-report")),
                    })
                    .expect("taskFinish serializes"),
                ));
                (
                    Ok(CompileReport {
                        target: BuildTargetIdentifier {
                            uri: format!("bsp://{}/{target_name}", self.project_name),
                        },
                        items: Vec::new(),
                        origin_id: params.origin_id.clone(),
                        message: verdict,
                    }),
                    messages,
                )
            }
            Err(refusal) => {
                messages.push(Message::notification(
                    "build/taskFinish",
                    serde_json::to_value(TaskFinishParams {
                        task_id,
                        event_time: None,
                        status: TaskStatus::Failed,
                        message: Some(refusal.diagnostic().message().to_owned()),
                        data: Some(serde_json::json!({
                            "originId": params.origin_id,
                            "target": params.targets.first().map(|target| target.uri.clone()),
                        })),
                        data_kind: Some(String::from("compile-report")),
                    })
                    .expect("taskFinish serializes"),
                ));
                (Err(refusal), messages)
            }
        }
    }

    /// The dispatch: one JSON-RPC message in, the ordered
    /// responses/notifications out. Unknown methods answer the typed
    /// method-not-found refusal; malformed params answer `HBR-2105`.
    pub fn handle(&mut self, message: &Message) -> Vec<Message> {
        match message {
            Message::Request {
                id, method, params, ..
            } => self.handle_request(id.clone(), method, params),
            Message::Notification { method, params, .. } => {
                self.handle_notification(method, params);
                Vec::new()
            }
            // A server never answers a response; replays drop it.
            Message::Response { .. } => Vec::new(),
        }
    }

    fn handle_request(
        &mut self,
        id: RequestId,
        method: &str,
        params: &serde_json::Value,
    ) -> Vec<Message> {
        let mut notifications: Vec<Message> = Vec::new();
        let result = match method {
            "initialize" | "build/initialize" => decode_params::<InitializeParams>(method, params)
                .and_then(|typed| {
                    let _ = typed;
                    serde_json::to_value(Self::initialize_result()).map_err(|error| {
                        BspError::ProtocolInvalid {
                            detail: format!("initialize result: {error}"),
                        }
                    })
                }),
            "workspace/buildTargets" => serde_json::to_value(self.workspace_build_targets())
                .map_err(|error| BspError::ProtocolInvalid {
                    detail: format!("buildTargets result: {error}"),
                }),
            "buildTarget/sources" => decode_params::<SourcesParams>(method, params)
                .and_then(|typed| self.sources(&typed))
                .and_then(|result| {
                    serde_json::to_value(result).map_err(|error| BspError::ProtocolInvalid {
                        detail: format!("sources result: {error}"),
                    })
                }),
            "textDocument/sourceKitOptions" | "sourcekit/textDocument/sourceKitOptions" => {
                decode_params::<SourceKitOptionsParams>(method, params)
                    .and_then(|typed| self.source_kit_options(&typed))
                    .and_then(|result| {
                        serde_json::to_value(result).map_err(|error| BspError::ProtocolInvalid {
                            detail: format!("options result: {error}"),
                        })
                    })
            }
            "textDocument/registerForChanges" => {
                decode_params::<RegisterForChangesParams>(method, params)
                    .map(|typed| self.register_for_changes(&typed))
                    .map(|()| serde_json::json!({}))
            }
            "buildTarget/prepare" | "sourcekit/buildTarget/prepare" => {
                decode_params::<PrepareParams>(method, params)
                    .and_then(|typed| self.prepare(&typed))
                    .and_then(|result| {
                        serde_json::to_value(result).map_err(|error| BspError::ProtocolInvalid {
                            detail: format!("prepare result: {error}"),
                        })
                    })
            }
            "buildTarget/compile" => match decode_params::<CompileParams>(method, params) {
                Ok(typed) => {
                    let (outcome, task_messages) = self.compile(&typed);
                    notifications.extend(task_messages);
                    match outcome {
                        Ok(report) => serde_json::to_value(report).map_err(|error| {
                            BspError::ProtocolInvalid {
                                detail: format!("compile report: {error}"),
                            }
                        }),
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            },
            "shutdown" | "build/shutdown" => Ok(serde_json::Value::Null),
            _ => Err(BspError::ProtocolInvalid {
                detail: format!("unknown method {method}"),
            }),
        };
        match result {
            Ok(value) => {
                notifications.push(Message::success(id, value));
                notifications
            }
            Err(error) => {
                let response_error = if method_is_known(method) {
                    ResponseError::from_diagnostic(&error.diagnostic())
                } else {
                    ResponseError::method_not_found(method)
                };
                notifications.push(Message::failure(id, response_error));
                notifications
            }
        }
    }

    fn handle_notification(&mut self, method: &str, params: &serde_json::Value) {
        match method {
            "exit" | "build/exit" => self.exit_requested = true,
            "workspace/didChangeWatchedFiles" | "build/didChangePlatform" => {
                // File-system events ride the watcher row's own seam; the
                // settings-change push is the A3 seam (apply_setting_override).
                let _ = params;
            }
            _ => {}
        }
    }

    /// The initialize result (the server identity and capabilities).
    /// The client's parameters ride the caller's logs, not the result —
    /// the server identity is the workspace's own.
    fn initialize_result() -> InitializeResult {
        InitializeResult {
            name: String::from("hobereau-bsp"),
            version: String::from(env!("CARGO_PKG_VERSION")),
            bsp_version: String::from("2.0.0"),
            capabilities: ServerCapabilities {
                compile_provider: Some(CompileProvider {
                    language_ids: vec![
                        String::from("swift"),
                        String::from("c"),
                        String::from("cpp"),
                        String::from("objective-c"),
                        String::from("objective-c++"),
                    ],
                }),
                inverse_source_provider: Some(true),
                sources_provider: Some(true),
            },
            data_kind: Some(String::from("sourceKit")),
            data: Some(serde_json::json!({
                "prepareProvider": true,
                "sourceKitOptionsProvider": true,
            })),
        }
    }
}

/// Whether the method is served at all — an unknown method answers the
/// JSON-RPC method-not-found code (`-32601`) with the registry code in
/// `data` instead of the generic server-error code.
fn method_is_known(method: &str) -> bool {
    matches!(
        method,
        "initialize"
            | "build/initialize"
            | "workspace/buildTargets"
            | "buildTarget/sources"
            | "textDocument/sourceKitOptions"
            | "sourcekit/textDocument/sourceKitOptions"
            | "textDocument/registerForChanges"
            | "buildTarget/prepare"
            | "sourcekit/buildTarget/prepare"
            | "buildTarget/compile"
            | "shutdown"
            | "build/shutdown"
    )
}

/// Decodes request params into the typed shape, refusing with
/// [`BspError::ProtocolInvalid`] (`HBR-2105`) on any shape mismatch.
fn decode_params<T: serde::de::DeserializeOwned>(
    method: &str,
    params: &serde_json::Value,
) -> crate::error::BspResult<T> {
    serde_json::from_value(params.clone()).map_err(|error| BspError::ProtocolInvalid {
        detail: format!("{method} params: {error}"),
    })
}

fn stem_of(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// A repo-relative path made only of normal components: an empty path,
/// an absolute path, a `.` or a `..` escape is refused (fail closed).
fn safe_relative(relative: &str) -> Option<String> {
    if relative.is_empty() {
        return None;
    }
    let path = Path::new(relative);
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(relative.to_owned())
}

/// Canonicalizes an existing path, falling back to canonicalizing its
/// parent and re-attaching the file name (the file an editor asks about
/// may not exist yet).
fn canonicalize_existing(path: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Some(canonical);
    }
    let parent = path.parent()?.canonicalize().ok()?;
    let name = path.file_name()?;
    Some(parent.join(name))
}

/// A compile verdict or the typed refusal (the daemon edge's outcome).
pub type CompileOutcome = crate::error::BspResult<String>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings-key list the pins test re-imports stays public.
    #[test]
    fn the_session_type_builds() {
        assert!(PLANNED_SETTINGS_KEYS.contains(&"SWIFT_VERSION"));
    }

    fn sample_session() -> BspSession {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
        BspSession::open(&BspSessionConfig {
            workspace_root: root,
            configuration: String::from("Debug"),
            sdk_root: None,
            derived_root: None,
            toolchain_fingerprint: String::from("unit-fp"),
            platform: SessionPlatform::MacOs,
            socket_dir: None,
            env: BTreeMap::new(),
        })
        .expect("the sample opens")
    }

    /// The URI mapping accepts the anchored and concrete forms, and
    /// refuses traversal, absent schemes and paths outside the root.
    #[test]
    fn relative_of_uri_maps_and_refuses() {
        let session = sample_session();
        let root = std::fs::canonicalize(&session.config.workspace_root)
            .expect("canonical sample root")
            .to_string_lossy()
            .to_string();
        assert_eq!(
            session.relative_of_uri("file://@repo/Sources/HelloApp/main.swift"),
            Some(String::from("Sources/HelloApp/main.swift"))
        );
        assert_eq!(
            session.relative_of_uri(&format!("file://{root}/Sources/HelloApp/main.swift")),
            Some(String::from("Sources/HelloApp/main.swift"))
        );
        for refused in [
            "file://@repo/../etc/passwd",
            "file://@repo/",
            &format!("file://{root}/../etc/passwd"),
            "file:///etc/passwd",
            "Sources/HelloApp/main.swift",
            "file://",
            "",
        ] {
            assert_eq!(
                session.relative_of_uri(refused),
                None,
                "{refused} must be refused"
            );
        }
    }

    /// The initialize result is the server identity with the `SourceKit`
    /// extension block; a second session produces identical bytes.
    #[test]
    fn initialize_result_is_deterministic() {
        let first = serde_json::to_value(BspSession::initialize_result()).expect("serializes");
        let second = serde_json::to_value(BspSession::initialize_result()).expect("serializes");
        assert_eq!(first, second);
        assert_eq!(first["displayName"], "hobereau-bsp");
        assert_eq!(first["dataKind"], "sourceKit");
        assert_eq!(first["data"]["prepareProvider"], true);
        assert_eq!(first["data"]["sourceKitOptionsProvider"], true);
    }
}
