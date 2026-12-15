//! The UI test runner assembly (HM-91 A2): a runner app assembled from
//! the platform's `XCTRunner.app`, the test bundle embedded under
//! `PlugIns/`, the suite re-signed — every step through a real seam:
//!
//! - the tree copies ride `hbr-fs`'s `copy_tree` (the workspace's copy
//!   seam, HM-05's policy model);
//! - the runner's bundle identifier rewrites through `hbr-bundle`'s
//!   real `parse_info_plist_xml`/`render_canonical` machinery (HM-70's
//!   Info.plist subset — the machine-written canonical XML the re-seal
//!   reads);
//! - the re-sign rides `hbr-sign`'s real ad-hoc sealing seam: the
//!   embedded `.xctest` bundle seals first (`reseal`, HM-13 §4), then
//!   the runner itself deep-seals (`deep_reseal`, HM-82) so the
//!   sealed child bytes hash into the parent's `CodeResources`.
//!
//! The macOS lane is the layout this crate assembles and re-seals: the
//! platform's macOS `XCTRunner.app` (the `Contents/` layout the
//! re-seal machinery consumes, `Contents/MacOS/XCTRunner`,
//! `Contents/PlugIns/<Suite>.xctest` with its own `Contents/` layout).
//! The iOS-simulator flat layout (the recorded `XCTRunner`-at-root
//! tree in `fixtures/test/provenance.md`) stays the recorded lane: the
//! delegation runs `xcodebuild test-without-building` there, and the
//! runner assembly's T3 recording rides the corpus job like every
//! macOS-only fixture (A.12 tiering).

use std::path::{Path, PathBuf};

use hbr_bundle::{InfoPlist, PlistEntry, parse_info_plist_xml};
use hbr_fs::{FileCopy, MaterializePolicy, SymlinkPolicy, copy_tree};
use hbr_sign::reseal::ResealReport;
use hbr_sign::{DeepSealCache, DeepSealOptions, DeepSealReport, reseal};

use crate::error::{TestError, TestResult};

/// The runner-app layout the assembly produces (the `Contents/`
/// layout): every path is runner-bundle-relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerLayout {
    /// The executable (`Contents/MacOS/XCTRunner`).
    pub executable: String,
    /// The embedded test bundle directory
    /// (`Contents/PlugIns/<Suite>.xctest`).
    pub plug_in: String,
    /// The copied platform frameworks directory (`Contents/Frameworks`).
    pub frameworks: String,
    /// The bundle's Info.plist (`Contents/Info.plist`).
    pub info_plist: String,
}

impl RunnerLayout {
    /// The macOS `XCTRunner` layout the assembly writes.
    #[must_use]
    pub fn macos() -> Self {
        Self {
            executable: "Contents/MacOS/XCTRunner".to_owned(),
            plug_in: "Contents/PlugIns".to_owned(),
            frameworks: "Contents/Frameworks".to_owned(),
            info_plist: "Contents/Info.plist".to_owned(),
        }
    }
}

/// The assembly input: the platform runner source, the output root,
/// the runner name and identifier, and the built test bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerAssemblyInput {
    /// The platform's `XCTRunner.app` source (the `Contents/` layout).
    pub platform_runner_app: PathBuf,
    /// The output root; the runner writes to
    /// `<output_root>/<runner_name>`.
    pub output_root: PathBuf,
    /// The runner bundle name (`UITests-Runner.app`).
    pub runner_name: String,
    /// The runner bundle identifier (the recorded convention:
    /// `<prefix>.<Suite>.xctrunner`).
    pub runner_bundle_identifier: String,
    /// The built test bundle to embed (a `.xctest` directory with its
    /// own `Contents/` layout).
    pub test_bundle_dir: PathBuf,
}

/// The assembly report: where the runner landed, what was embedded,
/// how much was copied, and both re-seal reports (the embedded bundle's
/// and the runner's).
#[derive(Clone, Debug)]
pub struct RunnerAssemblyReport {
    /// The assembled runner bundle directory.
    pub runner_dir: PathBuf,
    /// The embedded test bundle directory (absolute).
    pub embedded_bundle: PathBuf,
    /// The runner-bundle-relative layout the assembly wrote.
    pub layout: RunnerLayout,
    /// The number of files the copies materialized (the runner tree's
    /// own files plus the embedded bundle's).
    pub copied_files: u64,
    /// The embedded bundle's re-seal report (the ad-hoc seam).
    pub test_bundle_seal: ResealReport,
    /// The runner's deep re-seal report (inside-out, HM-82's order).
    pub runner_seal: DeepSealReport,
}

/// Validates the assembly's platform pieces before any copy (typed
/// refusals, HBR-1708): the runner source carries `Contents/Info.plist`
/// with `CFBundleExecutable`, the executable exists; the test bundle
/// carries its own `Contents/Info.plist` + executable and its name ends
/// in `.xctest`.
fn validate_sources(input: &RunnerAssemblyInput) -> TestResult<(String, String)> {
    let runner_plist_path = input
        .platform_runner_app
        .join("Contents")
        .join("Info.plist");
    let runner_plist =
        std::fs::read(&runner_plist_path).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!(
                "the platform runner {} carries no Contents/Info.plist: {error}",
                input.platform_runner_app.display()
            ),
        })?;
    let runner_exec = bundle_executable(&runner_plist, &runner_plist_path)?;
    if !input
        .platform_runner_app
        .join("Contents/MacOS")
        .join(&runner_exec)
        .is_file()
    {
        return Err(TestError::RunnerAssemblyFailed {
            detail: format!(
                "the platform runner's executable {runner_exec:?} is missing under \
                 Contents/MacOS"
            ),
        });
    }
    if !input
        .test_bundle_dir
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.ends_with(".xctest"))
    {
        return Err(TestError::RunnerAssemblyFailed {
            detail: format!(
                "the embedded bundle {:?} does not end in .xctest",
                input
                    .test_bundle_dir
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            ),
        });
    }
    let bundle_plist_path = input.test_bundle_dir.join("Contents").join("Info.plist");
    let bundle_plist =
        std::fs::read(&bundle_plist_path).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!(
                "the test bundle {} carries no Contents/Info.plist: {error}",
                input.test_bundle_dir.display()
            ),
        })?;
    let bundle_exec = bundle_executable(&bundle_plist, &bundle_plist_path)?;
    if !input
        .test_bundle_dir
        .join("Contents/MacOS")
        .join(&bundle_exec)
        .is_file()
    {
        return Err(TestError::RunnerAssemblyFailed {
            detail: format!(
                "the test bundle's executable {bundle_exec:?} is missing under \
                 Contents/MacOS"
            ),
        });
    }
    Ok((runner_exec, bundle_exec))
}

/// Reads `CFBundleExecutable` out of the canonical Info.plist subset
/// through `hbr-bundle`'s real reader (typed refusal when absent).
fn bundle_executable(plist_bytes: &[u8], path: &Path) -> TestResult<String> {
    let entries =
        parse_info_plist_xml(plist_bytes).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!("{} does not read: {error}", path.display()),
        })?;
    match entries.get("CFBundleExecutable") {
        Some(PlistEntry::String(name)) => Ok(name.clone()),
        _ => Err(TestError::RunnerAssemblyFailed {
            detail: format!("{} carries no CFBundleExecutable", path.display()),
        }),
    }
}

/// Assembles the runner (HM-91 A2): copies the platform runner tree,
/// rewrites the runner's bundle identifier, embeds the test bundle
/// under `Contents/PlugIns/`, re-seals the embedded bundle and then the
/// runner itself (inside-out).
///
/// # Errors
///
/// [`TestError::RunnerAssemblyFailed`] when a platform piece is
/// missing (typed, before any copy), when a copy or the plist rewrite
/// fails, or when the re-seal refuses the assembled tree.
pub fn assemble_runner(input: &RunnerAssemblyInput) -> TestResult<RunnerAssemblyReport> {
    let (runner_exec, _bundle_exec) = validate_sources(input)?;
    let layout = RunnerLayout::macos();
    let runner_dir = input.output_root.join(&input.runner_name);
    if runner_dir.exists() {
        return Err(TestError::RunnerAssemblyFailed {
            detail: format!(
                "the output {} already exists (the assembly never overwrites a tree)",
                runner_dir.display()
            ),
        });
    }
    // The copy seam needs the output root to exist (its parent is
    // canonicalized); the assembly creates it as part of the real I/O.
    std::fs::create_dir_all(&input.output_root).map_err(|error| {
        TestError::RunnerAssemblyFailed {
            detail: format!(
                "the output root {} does not create: {error}",
                input.output_root.display()
            ),
        }
    })?;

    // The runner tree: a real copy of the platform runner (the same
    // policy the toolchain staging uses).
    let copy = FileCopy::new();
    let stats = copy_tree(
        &input.platform_runner_app,
        &runner_dir,
        MaterializePolicy::Copy,
        &SymlinkPolicy::Record,
        &copy,
    )
    .map_err(|error| TestError::RunnerAssemblyFailed {
        detail: format!("the runner tree copy failed: {error}"),
    })?;
    let mut copied_files = stats.files;

    // The runner's identity: the bundle identifier the delegation
    // launches (the recorded `<prefix>.<Suite>.xctrunner` convention),
    // rewritten through hbr-bundle's real plist machinery.
    let plist_rel = Path::new(&layout.info_plist);
    let plist_path = runner_dir.join(plist_rel);
    let plist_bytes =
        std::fs::read(&plist_path).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!("{} does not read: {error}", plist_path.display()),
        })?;
    let mut entries =
        parse_info_plist_xml(&plist_bytes).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!("{} does not read: {error}", plist_path.display()),
        })?;
    entries.insert(
        "CFBundleIdentifier".to_owned(),
        PlistEntry::String(input.runner_bundle_identifier.clone()),
    );
    let rendered = InfoPlist::from_entries(std::mem::take(&mut entries))
        .to_xml()
        .map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!("the runner Info.plist does not render: {error}"),
        })?;
    hbr_fs::write_atomic(&plist_path, rendered.as_bytes()).map_err(|error| {
        TestError::RunnerAssemblyFailed {
            detail: format!("{} does not write: {error}", plist_path.display()),
        }
    })?;

    // The embed: the test bundle under Contents/PlugIns/ (a real tree
    // copy; the destination must not exist yet).
    let plug_ins_dir = runner_dir.join(&layout.plug_in);
    std::fs::create_dir_all(&plug_ins_dir).map_err(|error| TestError::RunnerAssemblyFailed {
        detail: format!("{} does not create: {error}", plug_ins_dir.display()),
    })?;
    let bundle_name = input
        .test_bundle_dir
        .file_name()
        .ok_or_else(|| TestError::RunnerAssemblyFailed {
            detail: "the test bundle path carries no file name".to_owned(),
        })?
        .to_owned();
    let embedded_bundle = plug_ins_dir.join(&bundle_name);
    let bundle_stats = copy_tree(
        &input.test_bundle_dir,
        &embedded_bundle,
        MaterializePolicy::Copy,
        &SymlinkPolicy::Record,
        &copy,
    )
    .map_err(|error| TestError::RunnerAssemblyFailed {
        detail: format!("the test bundle embed failed: {error}"),
    })?;
    copied_files += bundle_stats.files;

    // The re-sign, inside-out: the embedded bundle first (its sealed
    // bytes become content under the runner), then the runner's deep
    // re-seal (HM-82's dependencies-first order). The embedded bundle
    // seals through the same ad-hoc reseal seam the deep pass uses per
    // component — hbr-sign's deep component set classifies
    // .appex/.xpc/.framework/.dylib, so the .xctest seals explicitly
    // here (the drift note rides the PR body).
    let test_bundle_seal =
        reseal(&embedded_bundle).map_err(|error| TestError::RunnerAssemblyFailed {
            detail: format!("the embedded bundle re-seal failed: {error}"),
        })?;
    let mut cache = DeepSealCache::default();
    let runner_seal = hbr_sign::deep_reseal(
        &runner_dir,
        &mut cache,
        DeepSealOptions {
            embedded_profile: None,
            journal: None,
        },
    )
    .map_err(|error| TestError::RunnerAssemblyFailed {
        detail: format!("the runner re-seal failed: {error}"),
    })?;

    let _ = runner_exec; // validated above; the executable name rides the tree copy
    Ok(RunnerAssemblyReport {
        runner_dir,
        embedded_bundle,
        layout,
        copied_files,
        test_bundle_seal,
        runner_seal,
    })
}
