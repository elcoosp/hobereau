//! The `hobereau xcodebuild` compatibility runner (HM-111): the parsed
//! compat invocation mapped onto the real pipeline — `build` through the
//! compile/link/bundle stages (`build_selected_with_overrides`), `clean`
//! through the pipeline clean, `test` through the test runner, `archive`
//! through the real `hbr_dist::archive::write_archive` over the built
//! product — and the recorded xcodebuild surface behavior: the
//! `** BUILD SUCCEEDED **` / `** BUILD FAILED **` markers, exit 0/65 for
//! fixture runs, exit 2 for typed refusals, and the opt-in
//! `--install-shim` (the fence: no silent shim installation).
//!
//! The query surfaces lower through the REAL stack: `-list` and
//! `-showBuildSettings` read the same `load_project` lowering every other
//! verb rides, the settings resolve through `hbr_model::resolved_settings`
//! over the full catalog (the A4 oracle shape), and the overrides ride
//! the settings stack's CLI layer.

use std::collections::BTreeMap;
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hbr_diag::{Code, Diagnostic};
use hbr_exec::{RealDriver, ToolDriver};
use hbr_graph::CancelToken;
use hbr_model::{Platform, Project, SettingsContext, Target, resolved_settings};
use hbr_xcodegen::compat::{
    self, Action, BUILD_FAILED_MARKER, BUILD_SUCCEEDED_MARKER, EXIT_REFUSED, Invocation,
    ListDocument, Query, SettingsDocument, parse_invocation, render_list_json, render_list_text,
    render_settings_json, render_settings_text,
};

use crate::cli::Cli;
use crate::pipeline::{CliLayer, build_selected_with_layer, clean};
use crate::project::load_project;
use crate::query::Selection;

/// The shim wrapper script's marker comment: the content check that
/// distinguishes a hobereau shim (idempotent reinstall) from a foreign
/// file (never clobbered).
const SHIM_MARKER: &str = "# hobereau xcodebuild compatibility shim";

/// The verb's entry: parses the raw xcodebuild argv, dispatches the
/// query surfaces and actions, and returns the xcodebuild-compatible
/// exit code (0 success, 65 failed build/test action, 2 typed refusal —
/// the recorded deviation the compat table carries).
pub fn xcodebuild_command_exit(
    cli: &Cli,
    root: &Path,
    args: &[String],
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    // The `--install-shim PATH` extension is the opt-in consent (the
    // fence: no silent installation) — it takes the invocation alone and
    // never rides an xcodebuild surface token.
    let mut install: Option<PathBuf> = None;
    let mut surface: Vec<String> = Vec::with_capacity(args.len());
    let mut rest = args.iter();
    while let Some(token) = rest.next() {
        if token == "--install-shim" {
            install = rest.next().cloned().map(PathBuf::from);
            continue;
        }
        surface.push(token.clone());
    }
    if let Some(path) = install {
        return install_shim(root, &path, err);
    }
    let invocation = match parse_invocation(&surface) {
        Ok(invocation) => invocation,
        Err(error) => return refuse(&error.diagnostic(), err),
    };
    let effective: BTreeMap<String, String> =
        env.cloned().unwrap_or_else(|| std::env::vars().collect());
    let lowered = match project_surface(root, &invocation, &effective, driver) {
        Ok(lowered) => lowered,
        Err(error) => return refuse(&error, err),
    };
    if invocation.query == Some(Query::List) {
        let document = ListDocument {
            project_name: lowered.0,
            targets: lowered.1.iter().map(|target| target.name.clone()).collect(),
            configurations: compat::CONFIGURATIONS
                .iter()
                .map(|c| (*c).to_owned())
                .collect(),
            schemes: lowered.1.iter().map(|target| target.name.clone()).collect(),
        };
        let rendered = if invocation.json {
            render_list_json(&document)
        } else {
            render_list_text(&document)
        };
        let _ = write!(out, "{rendered}");
        return 0;
    }
    if invocation.query == Some(Query::ShowBuildSettings) {
        let configuration = invocation
            .configuration
            .clone()
            .unwrap_or_else(|| String::from("Debug"));
        let sdk = invocation
            .sdk
            .clone()
            .unwrap_or_else(|| String::from("macosx"));
        let project = project_view(&lowered.1, &lowered.0);
        let mut targets = Vec::new();
        for target in &lowered.1 {
            if let Some(filter) = invocation.target.as_ref().or(invocation.scheme.as_ref())
                && target.name != *filter
            {
                continue;
            }
            let context = SettingsContext {
                project_name: lowered.0.clone(),
                target_name: target.name.clone(),
                configuration: configuration.clone(),
                platform: Platform::MacOs,
                sdk: Some(sdk.clone()),
                sdk_version: None,
                arch: None,
            };
            let keys: Vec<String> = hbr_model::SettingsCatalog::load()
                .entries()
                .map(|spec| spec.name().to_owned())
                .collect();
            let resolved =
                match resolved_settings(&project, target, &context, &invocation.overrides, &keys) {
                    Ok(resolved) => resolved,
                    Err(error) => return refuse(&error.diagnostic(), err),
                };
            targets.push((target.name.clone(), resolved));
        }
        let document = SettingsDocument {
            action: String::from("build"),
            targets,
        };
        let rendered = if invocation.json {
            render_settings_json(&document)
        } else {
            render_settings_text(&document)
        };
        let _ = write!(out, "{rendered}");
        return 0;
    }
    // The action dispatch: every action runs through the real pipeline.
    run_action(cli, root, &invocation, env, driver, out, err)
}

/// The project surface the invocation names: the `-project`/`-workspace`
/// container resolved on disk, and the real lowering of its manifest.
/// The lowering rides the same `load_project` every verb rides; a
/// surface that names nothing, is not on disk, or cannot lower refuses
/// typed (the refusal family, exit 2).
fn project_surface(
    root: &Path,
    invocation: &Invocation,
    env: &BTreeMap<String, String>,
    driver: Option<&Arc<dyn ToolDriver>>,
) -> Result<(String, Vec<Target>), Diagnostic> {
    let Some(named) = invocation
        .project
        .as_ref()
        .or(invocation.workspace.as_ref())
    else {
        return Err(Diagnostic::new(
            Code::new(2507),
            "the xcodebuild shim cannot lower the named project surface: the \
             invocation names no -project or -workspace",
            "point -project at an .xcodeproj generated from the manifest (`hobereau \
             generate`) or at a directory that carries a hobereau.toml or \
             Package.swift; a foreign project lowers through `hobereau \
             import-report` first, never through the shim",
        ));
    };
    let container = root.join(named);
    if !container.exists() {
        return Err(Diagnostic::new(
            Code::new(2507),
            format!(
                "the xcodebuild shim cannot lower the named project surface: {named:?} \
                 is not on disk"
            ),
            "run `hobereau generate` to write the project from the current manifest, \
             or correct the -project path; the shim lowers the manifest the project \
             was generated from",
        ));
    }
    // The `-project App.xcodeproj` selector's project root is the
    // `.xcodeproj`'s parent (the manifest lives there).
    let parent = container
        .parent()
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
    let driver = driver
        .cloned()
        .unwrap_or_else(|| Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>);
    let loaded = load_project(&parent, env, &driver).map_err(|error| error.diagnostic())?;
    Ok((loaded.manifest.project.name.clone(), loaded.targets))
}

/// The action dispatch: build/test/archive/clean through the real
/// pipeline, the recorded markers and exit codes.
fn run_action(
    cli: &Cli,
    root: &Path,
    invocation: &Invocation,
    env: Option<&BTreeMap<String, String>>,
    driver: Option<&Arc<dyn ToolDriver>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let Some(action) = invocation.action else {
        return refuse(
            &Diagnostic::new(
                Code::new(2506),
                "the xcodebuild invocation is incomplete: the invocation names no \
                 action or query surface",
                "name an action (build, test, archive or clean) or a query surface \
                 (-list, -showBuildSettings); the shim never guesses a missing piece",
            ),
            err,
        );
    };
    if !invocation.quiet {
        let _ = writeln!(err, "note: hobereau xcodebuild shim ({})", action.as_str());
    }
    let (mut pipeline, _recording) = match crate::cli::pipeline_from(cli, driver.cloned(), env) {
        Ok(pair) => pair,
        Err(error) => return failed(&error.diagnostic(), invocation.quiet, out, err),
    };
    // `-derivedDataPath PATH` is the run's scratch root: the cache and
    // derived state lands there instead of the default cache root (the
    // A.11 env layer's `HBR_CACHE_DIR` shape).
    if let Some(derived) = invocation.derived_data_path.as_ref() {
        let derived_root = root.join(derived);
        if let Err(error) = std::fs::create_dir_all(&derived_root) {
            return failed(
                &Diagnostic::new(
                    Code::new(902),
                    format!(
                        "the derived data path {} is unwritable: {error}",
                        derived_root.display()
                    ),
                    "check the -derivedDataPath is a creatable directory; the scratch \
                     root holds the journals, the CAS and the build outputs for this \
                     run",
                ),
                invocation.quiet,
                out,
                err,
            );
        }
        pipeline.cache_dir = derived_root;
    }
    // The `-project App.xcodeproj` selector's root is the `.xcodeproj`'s
    // parent: the pipeline re-roots there (the clean stage and the
    // archive's relative paths agree).
    if let Some(named) = invocation
        .project
        .as_ref()
        .or(invocation.workspace.as_ref())
    {
        let container = root.join(named);
        pipeline.root = container
            .parent()
            .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
    }
    let selection = selection_of(root, invocation);
    match action {
        Action::Clean => match clean(&pipeline) {
            Ok(_) => succeed(invocation.quiet, Some(&pipeline), out, err),
            Err(error) => failed(&error.diagnostic(), invocation.quiet, out, err),
        },
        Action::Build => match build_selected_with_layer(
            &pipeline,
            &selection,
            None,
            &CliLayer {
                profile: hbr_compile::Profile::Default,
                overrides: &invocation.overrides,
            },
            false,
            err,
            &CancelToken::new(),
        ) {
            Ok(_) => succeed(invocation.quiet, Some(&pipeline), out, err),
            Err(error) => failed(&error.diagnostic(), invocation.quiet, out, err),
        },
        Action::Test => match crate::test_cmd::test_run(&pipeline, &selection) {
            Ok(report) => {
                // `-resultBundlePath PATH`: the test report lands as
                // `report.json` inside the named bundle directory (the
                // recorded shim mapping; the real .xcresult shape rides
                // the test milestones' lanes).
                if let Some(bundle) = invocation.result_bundle_path.as_ref() {
                    let bundle_dir = pipeline.root.join(bundle);
                    let _ = std::fs::create_dir_all(&bundle_dir);
                    if let Ok(json) = serde_json::to_string_pretty(&report) {
                        let _ = std::fs::write(bundle_dir.join("report.json"), json);
                    }
                }
                succeed(invocation.quiet, Some(&pipeline), out, err)
            }
            Err(error) => failed(&error.diagnostic(), invocation.quiet, out, err),
        },
        Action::Archive => archive(&pipeline, root, invocation, &selection, out, err),
    }
}

/// The `archive` action: build, then seal the built app product through
/// the real `hbr_dist::archive::write_archive` — the `.xcarchive` lands
/// at the `-resultBundlePath` (or `<scheme>.xcarchive` beside the
/// project), carrying the identity the built `Info.plist` records.
fn archive(
    pipeline: &crate::pipeline::Pipeline,
    root: &Path,
    invocation: &Invocation,
    selection: &Selection,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let report = match build_selected_with_layer(
        pipeline,
        selection,
        None,
        &CliLayer {
            profile: hbr_compile::Profile::Default,
            overrides: &invocation.overrides,
        },
        false,
        err,
        &CancelToken::new(),
    ) {
        Ok(report) => report,
        Err(error) => return failed(&error.diagnostic(), invocation.quiet, out, err),
    };
    let Some(targets) = report["targets"].as_array() else {
        return failed(
            &Diagnostic::new(
                Code::new(902),
                "the build report carries no targets to archive",
                "archive the app product of a successful build; the shim archives \
                 the app the pipeline assembled, never a synthetic product",
            ),
            invocation.quiet,
            out,
            err,
        );
    };
    let Some(app) = targets
        .iter()
        .find(|target| target["product"] == "app")
        .or_else(|| targets.first())
    else {
        return failed(
            &Diagnostic::new(
                Code::new(902),
                "the build produced no archivable product",
                "archive an application target; the shim archives the app the \
                 pipeline assembled, never a synthetic product",
            ),
            invocation.quiet,
            out,
            err,
        );
    };
    let Some(bundle_rel) = app["bundle"].as_str() else {
        return failed(
            &Diagnostic::new(
                Code::new(902),
                "the build report carries no bundle path for the app product",
                "archive an application target whose bundle stage assembled; the \
                 report's `bundle` field names the app directory",
            ),
            invocation.quiet,
            out,
            err,
        );
    };
    let app_dir = pipeline.root.join(bundle_rel);
    let identity = std::fs::read_to_string(app_dir.join("Contents/Info.plist"))
        .ok()
        .map_or_else(
            || (None, None, None),
            |text| {
                (
                    plist_value(&text, "CFBundleIdentifier"),
                    plist_value(&text, "CFBundleShortVersionString"),
                    plist_value(&text, "CFBundleVersion"),
                )
            },
        );
    let scheme = invocation
        .scheme
        .clone()
        .or_else(|| {
            invocation.project.as_ref().map(|project| {
                Path::new(project)
                    .file_stem()
                    .and_then(std::ffi::OsStr::to_str)
                    .map_or_else(|| String::from("Project"), ToOwned::to_owned)
            })
        })
        .unwrap_or_else(|| String::from("Project"));
    let archive_dir = root.join(
        invocation
            .result_bundle_path
            .clone()
            .unwrap_or_else(|| format!("{scheme}.xcarchive")),
    );
    let created_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let spec = hbr_dist::archive::ArchiveSpec {
        name: app["name"].as_str().unwrap_or(&scheme).to_owned(),
        scheme: scheme.clone(),
        bundle_identifier: identity
            .0
            .unwrap_or_else(|| format!("dev.hobereau.shim.{scheme}")),
        short_version: identity.1.unwrap_or_else(|| String::from("1.0")),
        bundle_version: identity.2.unwrap_or_else(|| String::from("1")),
        app_dir,
        dsym_dirs: Vec::new(),
        created_unix,
    };
    match hbr_dist::archive::write_archive(&archive_dir, &spec) {
        Ok(_) => succeed(invocation.quiet, Some(pipeline), out, err),
        Err(error) => failed(
            &Diagnostic::new(
                Code::new(902),
                format!("the archive write failed: {error}"),
                "check the -resultBundlePath is a creatable path; the archive \
                 carries the built app product, its Info.plist identity and the \
                 dSYMs the link stage produced",
            ),
            invocation.quiet,
            out,
            err,
        ),
    }
}

/// The selection the invocation maps onto: the container selector (the
/// `.xcodeproj`'s parent), the filters and the tuple, exactly the
/// `Selection` fields `build_selected` consumes.
fn selection_of(root: &Path, invocation: &Invocation) -> Selection {
    let container = invocation
        .project
        .as_ref()
        .or(invocation.workspace.as_ref())
        .map(|named| {
            let parent = root.join(named);
            let parent = parent
                .parent()
                .map(Path::to_string_lossy)
                .unwrap_or_default();
            if parent.is_empty() {
                String::from(".")
            } else {
                parent.to_string()
            }
        });
    Selection {
        workspace: if invocation.workspace.is_some() {
            container.clone()
        } else {
            None
        },
        project: if invocation.project.is_some() {
            container
        } else {
            None
        },
        package: None,
        scheme: invocation.scheme.clone(),
        target: invocation.target.clone(),
        configuration: invocation.configuration.clone(),
        destination: invocation.destination.clone(),
        sdk: invocation.sdk.clone(),
        arch: None,
        oracle: None,
    }
}

/// The success outcome: the recorded `** BUILD SUCCEEDED **` marker on
/// stdout, the progress drain unless `-quiet`, exit 0.
fn succeed(
    quiet: bool,
    pipeline: Option<&crate::pipeline::Pipeline>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    let _ = writeln!(out, "{BUILD_SUCCEEDED_MARKER}");
    drain_progress(quiet, pipeline, err);
    0
}

/// The failure outcome: the tool/pipeline error on stderr, the recorded
/// `** BUILD FAILED **` marker on stdout, the progress drain unless
/// `-quiet`, exit 65.
fn failed(
    diagnostic: &Diagnostic,
    quiet: bool,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> i32 {
    // The errors are not chatter: real xcodebuild prints them under
    // `-quiet` too — quiet suppresses the preamble and the progress
    // drain, never a diagnostic.
    let _ = writeln!(err, "{}", diagnostic.message());
    if !quiet && !diagnostic.remediation().is_empty() {
        let _ = writeln!(err, "fix: {}", diagnostic.remediation());
    }
    let _ = writeln!(out, "{BUILD_FAILED_MARKER}");
    65
}

/// The pipeline's progress buffer drains to stderr after the action —
/// suppressed under `-quiet` (the recorded quiet semantics: only the
/// markers and the query output print).
fn drain_progress(
    quiet: bool,
    pipeline: Option<&crate::pipeline::Pipeline>,
    err: &mut dyn IoWrite,
) {
    if quiet {
        return;
    }
    if let Some(pipeline) = pipeline
        && let Some(buffer) = &pipeline.progress
        && let Ok(guard) = buffer.lock()
    {
        let _ = err.write_all(&guard);
    }
}

/// The refusal outcome: the typed diagnostic (message + fix) on stderr,
/// exit 2 (the recorded hobereau usage code the compat table carries).
fn refuse(diagnostic: &Diagnostic, err: &mut dyn IoWrite) -> i32 {
    let _ = writeln!(err, "{}", diagnostic.message());
    let _ = writeln!(err, "fix: {}", diagnostic.remediation());
    EXIT_REFUSED
}

/// The opt-in shim installer: writes the wrapper script exec'ing this
/// binary's `xcodebuild` verb. The fence: the path must be explicit (the
/// flag IS the consent), an existing foreign file refuses instead of
/// being clobbered, and re-running over an existing hobereau shim is the
/// documented idempotent reinstall.
fn install_shim(root: &Path, path: &Path, err: &mut dyn IoWrite) -> i32 {
    let target = root.join(path);
    let exe = match std::env::current_exe() {
        Ok(exe) => exe.display().to_string(),
        Err(error) => {
            return refuse(
                &Diagnostic::new(
                    Code::new(902),
                    format!("the shim cannot locate the hobereau binary: {error}"),
                    "install the shim on the host that runs hobereau; the wrapper \
                     execs the running binary's xcodebuild verb",
                ),
                err,
            );
        }
    };
    let body = format!(
        "#!/bin/sh\n{SHIM_MARKER} (HM-111; regenerate with `hobereau xcodebuild \
         --install-shim <path>`).\nexec \"{exe}\" xcodebuild \"$@\"\n"
    );
    if let Ok(existing) = std::fs::read_to_string(&target)
        && !existing.contains(SHIM_MARKER)
    {
        return refuse(
            &Diagnostic::new(
                Code::new(902),
                "the shim install path carries a foreign file; clobbering it would \
                 be a silent replacement",
                "choose a fresh shim path, remove the foreign file yourself, or \
                 reinstall over an existing hobereau shim (the content check makes \
                 the reinstall idempotent)",
            ),
            err,
        );
    }
    if let Some(parent) = target.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return refuse(
            &Diagnostic::new(
                Code::new(902),
                format!("the shim directory is unwritable: {error}"),
                "check the --install-shim path's parent is a creatable directory; \
                 the shim installs only where the explicit opt-in names",
            ),
            err,
        );
    }
    if let Err(error) = std::fs::write(&target, body) {
        return refuse(
            &Diagnostic::new(
                Code::new(902),
                format!("the shim write failed: {error}"),
                "check the --install-shim path is writable; the shim installs only \
                 where the explicit opt-in names",
            ),
            err,
        );
    }
    #[cfg(unix)]
    if let Err(error) =
        std::fs::set_permissions(&target, std::os::unix::fs::PermissionsExt::from_mode(0o755))
    {
        return refuse(
            &Diagnostic::new(
                Code::new(902),
                format!("the shim is not executable: {error}"),
                "chmod +x the shim path; the wrapper must be executable for the \
                 PATH lookup scripts rely on",
            ),
            err,
        );
    }
    let _ = writeln!(
        err,
        "installed the hobereau xcodebuild shim at {}",
        target.display()
    );
    0
}

/// The canonical plist's string value for `key` (the fixed deterministic
/// XML the bundle stage writes): the `<string>` that follows the
/// `<key>`.
fn plist_value(plist: &str, key: &str) -> Option<String> {
    let anchor = format!("<key>{key}</key>");
    let start = plist.find(&anchor)? + anchor.len();
    let rest = &plist[start..];
    let open = rest.find("<string>")? + "<string>".len();
    let after = &rest[open..];
    let close = after.find("</string>")?;
    Some(after[..close].to_owned())
}

/// The canonical project view the settings resolution composes (the
/// same shape `generate_command` builds from the loaded targets).
fn project_view(targets: &[Target], name: &str) -> Project {
    let mut project = Project::new(name.to_owned());
    for target in targets {
        project = project.with_target(target.clone());
    }
    project
}
