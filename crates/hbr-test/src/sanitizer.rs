//! The sanitizer lane (HM-93 A2 + A3 and the scope's Main Thread
//! Checker injection): the sanitizer set refuses the thread sanitizer
//! beside another sanitizer before any run is planned (the compiler
//! refuses the runtime pair the same way), the runtime libraries
//! resolve per SDK through the clang-rt darwin naming
//! (`libclang_rt.<flag>_<component>_dynamic.dylib`), the embed copies
//! the required runtimes into the test bundle's `Contents/Frameworks/`
//! (fail-closed: every runtime must exist before the first copy) and
//! the rpath plan spells the `install_name_tool` changes the macOS
//! lane runs, and the Main Thread Checker's injection rides the
//! `DYLD_INSERT_LIBRARIES` environment pair the test environment
//! carries.
//!
//! The sanitizer nouns are [`hbr_compile::Sanitizer`] (the flags
//! catalog's own type — no mirror; the compile argv lowering lives in
//! the catalog's `Sanitizers` rule and `ENABLE_*_SANITIZER` settings),
//! the set and the embed are the test lane's own pieces: a test bundle
//! links the runtime dylibs beside itself and must carry them in the
//! runner environment.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hbr_compile::Sanitizer;

use crate::error::{TestError, TestResult};

/// The SDK name → clang-rt darwin runtime component mapping (the real
/// compiler-rt library naming: `macosx` builds the `osx` component,
/// the iOS simulator builds `iossim`, and so on).
///
/// # Errors
///
/// [`TestError::SanitizerSdkUnknown`] when the SDK does not map to a
/// runtime component.
pub fn runtime_component(sdk: &str) -> TestResult<&'static str> {
    match sdk {
        "macosx" => Ok("osx"),
        "iphoneos" => Ok("ios"),
        "iphonesimulator" => Ok("iossim"),
        "appletvos" => Ok("tvos"),
        "appletvsimulator" => Ok("tvossim"),
        "watchos" => Ok("watchos"),
        "watchsimulator" => Ok("watchossim"),
        "xros" => Ok("xros"),
        "xrsimulator" => Ok("xrsimulator"),
        other => Err(TestError::SanitizerSdkUnknown {
            detail: format!(
                "SDK {other} does not name a clang-rt darwin component (the toolchain \
                 names macosx, iphoneos, iphonesimulator, appletvos, appletvsimulator, \
                 watchos, watchsimulator, xros, xrsimulator)"
            ),
        }),
    }
}

/// The compiler-rt library component of one sanitizer (the runtime
/// dylib names spell the short form: `asan`, `tsan`, `ubsan` — not
/// the `-fsanitize=` flag spelling).
#[must_use]
pub const fn runtime_component_short(sanitizer: Sanitizer) -> &'static str {
    match sanitizer {
        Sanitizer::Address => "asan",
        Sanitizer::Thread => "tsan",
        Sanitizer::Undefined => "ubsan",
    }
}

/// The runtime dylib name for one sanitizer on one SDK: the clang-rt
/// darwin library `libclang_rt.<flag>_<component>_dynamic.dylib`.
///
/// # Errors
///
/// [`TestError::SanitizerSdkUnknown`] when the SDK does not map to a
/// runtime component.
pub fn sanitizer_runtime_library(sanitizer: Sanitizer, sdk: &str) -> TestResult<String> {
    let component = runtime_component(sdk)?;
    Ok(format!(
        "libclang_rt.{}_{}_dynamic.dylib",
        runtime_component_short(sanitizer),
        component
    ))
}

/// One planned sanitizer set: the sanitizers a test run configures,
/// in [`Sanitizer`] order. Building refuses the unsupported
/// combinations typed (A2): the thread sanitizer never shares a set
/// with another sanitizer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizerSet {
    sanitizers: BTreeSet<Sanitizer>,
}

impl SanitizerSet {
    /// Builds a set, refusing the thread sanitizer beside another
    /// sanitizer with the typed exclusion diagnostic.
    ///
    /// # Errors
    ///
    /// [`TestError::SanitizerExclusion`] when the set contains the
    /// thread sanitizer and at least one other sanitizer.
    pub fn from_sanitizers(sanitizers: impl IntoIterator<Item = Sanitizer>) -> TestResult<Self> {
        let set: BTreeSet<Sanitizer> = sanitizers.into_iter().collect();
        if set.contains(&Sanitizer::Thread) && set.len() > 1 {
            let companions: Vec<&str> = set
                .iter()
                .filter(|sanitizer| **sanitizer != Sanitizer::Thread)
                .map(|sanitizer| sanitizer.flag())
                .collect();
            return Err(TestError::SanitizerExclusion {
                detail: format!(
                    "the thread sanitizer does not combine with {} (the compiler refuses \
                     the runtime pair the same way); run the thread sanitizer alone",
                    companions.join(", ")
                ),
            });
        }
        Ok(Self { sanitizers: set })
    }

    /// The sanitizers in [`Sanitizer`] order.
    #[must_use]
    pub fn sanitizers(&self) -> Vec<Sanitizer> {
        self.sanitizers.iter().copied().collect()
    }

    /// Whether the set configures nothing (a plain run).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sanitizers.is_empty()
    }
}

/// One runtime embed entry: the library the embed copies, where it
/// reads from (the toolchain's clang resource dir) and where it lands
/// (the bundle's `Contents/Frameworks/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedEntry {
    /// The runtime library name (`libclang_rt.asan_osx_dynamic.dylib`).
    pub library: String,
    /// The toolchain path the copy reads.
    pub source: PathBuf,
    /// The bundle path the copy lands at.
    pub destination: PathBuf,
}

/// The embed report: one entry per required runtime, in [`Sanitizer`]
/// order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizerEmbedReport {
    /// The embed entries.
    pub entries: Vec<EmbedEntry>,
    /// The SDK the runtimes serve.
    pub sdk: String,
}

impl SanitizerEmbedReport {
    /// The embedded library names, in embed order.
    #[must_use]
    pub fn libraries(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| entry.library.clone())
            .collect()
    }
}

/// Embeds the set's runtime libraries into the test bundle: resolves
/// the toolchain's clang resource dir through the real
/// [`hbr_compile::clang_resource_dir`] seam, checks every required
/// runtime exists (fail-closed — before any copy), then copies each
/// into `Contents/Frameworks/`. The embed is a real file copy; the
/// macOS lane's rpath application is the planned argv (A3).
///
/// # Errors
///
/// [`TestError::SanitizerSdkUnknown`] when the SDK does not map;
/// [`TestError::SanitizerRuntimeMissing`] when a required runtime is
/// absent from the resource dir.
pub fn embed_sanitizer_runtimes(
    toolchain_dir: &Path,
    sdk: &str,
    set: &SanitizerSet,
    bundle: &Path,
) -> TestResult<SanitizerEmbedReport> {
    let component = runtime_component(sdk)?;
    let darwin = hbr_compile::clang_resource_dir(toolchain_dir).map_err(|error| {
        TestError::SanitizerRuntimeMissing {
            detail: error.to_string(),
        }
    })?;
    // Fail-closed: every runtime must exist before the first copy.
    let mut planned = Vec::new();
    for sanitizer in set.sanitizers() {
        let library = format!(
            "libclang_rt.{}_{}_dynamic.dylib",
            runtime_component_short(sanitizer),
            component
        );
        let source = darwin.join(&library);
        if !source.is_file() {
            return Err(TestError::SanitizerRuntimeMissing {
                detail: format!(
                    "{library} is missing from the clang resource dir ({})",
                    darwin.display()
                ),
            });
        }
        let destination = bundle.join("Contents/Frameworks").join(&library);
        planned.push(EmbedEntry {
            library,
            source,
            destination,
        });
    }
    // The copies land in Sanitizer order (deterministic tree).
    for entry in &planned {
        let parent =
            entry
                .destination
                .parent()
                .ok_or_else(|| TestError::SanitizerRuntimeMissing {
                    detail: format!(
                        "the embed destination has no parent ({})",
                        entry.destination.display()
                    ),
                })?;
        std::fs::create_dir_all(parent).map_err(|error| TestError::SanitizerRuntimeMissing {
            detail: format!("the bundle Frameworks dir does not create: {error}"),
        })?;
        std::fs::copy(&entry.source, &entry.destination).map_err(|error| {
            TestError::SanitizerRuntimeMissing {
                detail: format!(
                    "the runtime copy fails: {} → {}: {error}",
                    entry.source.display(),
                    entry.destination.display()
                ),
            }
        })?;
    }
    Ok(SanitizerEmbedReport {
        entries: planned,
        sdk: sdk.to_owned(),
    })
}

/// The rpath plan for the embedded runtimes: one `-add_rpath` for the
/// bundle-relative Frameworks dir, then one `-change` per embedded
/// library — the old operand is the runtime's toolchain source path
/// (the load path the binary's load commands record), the new operand
/// the `@rpath` spelling. The macOS lane runs the plan; the plan is
/// the T2 evidence.
#[must_use]
pub fn runtime_rpath_argv(
    bundle_executable: &Path,
    report: &SanitizerEmbedReport,
) -> Vec<Vec<String>> {
    let mut plan = Vec::with_capacity(report.entries.len() + 1);
    plan.push(vec![
        "install_name_tool".to_owned(),
        "-add_rpath".to_owned(),
        "@executable_path/../Frameworks".to_owned(),
        bundle_executable.display().to_string(),
    ]);
    for entry in &report.entries {
        plan.push(vec![
            "install_name_tool".to_owned(),
            "-change".to_owned(),
            entry.source.display().to_string(),
            format!("@rpath/{}", entry.library),
            bundle_executable.display().to_string(),
        ]);
    }
    plan
}

/// The Main Thread Checker injection pair: the environment the test
/// environment carries so the checker's dylib loads into the runner
/// (`DYLD_INSERT_LIBRARIES` with the dylib path the caller resolved —
/// Xcode ships the checker at `<developer>/usr/lib/libMainThreadChecker.dylib`).
#[must_use]
pub fn main_thread_checker_env(dylib: &Path) -> Vec<(String, String)> {
    vec![(
        "DYLD_INSERT_LIBRARIES".to_owned(),
        dylib.display().to_string(),
    )]
}

/// Renders the bundle tree after the embed: one line per entry, the
/// relative paths sorted, directories with a trailing slash — the
/// golden-tree shape A3 pins.
///
/// # Errors
///
/// [`TestError::SanitizerRuntimeMissing`] when the bundle does not
/// walk (never in practice over a created bundle).
pub fn render_bundle_tree(bundle: &Path) -> TestResult<String> {
    let mut lines = Vec::new();
    walk_tree(bundle, bundle, &mut lines).map_err(|error| TestError::SanitizerRuntimeMissing {
        detail: format!("the bundle does not walk: {error}"),
    })?;
    lines.sort();
    Ok(lines.join("\n"))
}

fn walk_tree(root: &Path, dir: &Path, lines: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        if path.is_dir() {
            lines.push(format!("{relative}/"));
            walk_tree(root, &path, lines)?;
        } else {
            lines.push(relative);
        }
    }
    Ok(())
}
