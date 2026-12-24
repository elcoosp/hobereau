//! The test bundle target: the build-side noun of HM-91 A1 —
//! testability, the `XCTest` search paths, `TEST_HOST` and
//! `BUNDLE_LOADER`. Every flag synthesizes through a real seam, never
//! a mirror: the swift/clang argv rides the `hbr-compile`
//! settings-to-flags catalog (HM-45's `swift_compile_argv`, whose
//! `ENABLE_TESTABILITY` row lowers to `-enable-testing` and whose
//! `FRAMEWORK_SEARCH_PATHS` lowering emits `-F<dir>`), and the bundle
//! link consult rides `hbr-bundle`'s real loadable-bundle consult
//! (HM-70 A2's `Product::TestBundle` row → `MH_BUNDLE` +
//! `-bundle_loader`).

use std::collections::BTreeMap;
use std::path::Path;

use hbr_bundle::{LoadableBundleLink, loadable_bundle_link};
use hbr_compile::{SwiftCompilePlan, swift_compile_argv};
use hbr_model::Product;

use crate::error::{TestError, TestResult};

/// The `.xctest` extension the bundle name carries (the registry's
/// `Product::TestBundle` row is the consult).
pub const TEST_BUNDLE_EXTENSION: &str = ".xctest";

/// A unit-test bundle target (HM-91 A1): one `.xctest` product built
/// with testability and the `XCTest` search paths, optionally app-hosted
/// (`TEST_HOST` + `BUNDLE_LOADER`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestBundleTarget {
    /// The module name the compiler gets (`-module-name`; the
    /// `PRODUCT_MODULE_NAME` the xctestrun target may carry).
    pub module_name: String,
    /// The bundle product name, ending in `.xctest` (the
    /// `TestBundlePath`'s last component).
    pub bundle_name: String,
    /// The target's sources, repo-relative.
    pub sources: Vec<String>,
    /// The deployment triple (`-target`).
    pub triple: String,
    /// The target arch (`-arch`; the simulator slices plan `x86_64`
    /// too).
    pub arch: String,
    /// The minimum deployment OS (`"18.0"`).
    pub min_os: String,
    /// `ENABLE_TESTABILITY` — test bundles build testable (the real
    /// catalog row lowers `YES` to `-enable-testing`).
    pub testability: bool,
    /// The framework search paths the `XCTest` headers and frameworks
    /// resolve through (the platform's `Developer/Library/Frameworks`
    /// directories; see [`xctest_framework_search_paths`]).
    pub framework_search_paths: Vec<String>,
    /// The app-hosted test host (`TEST_HOST`, the app's repo-relative
    /// executable path); `None` for a logic test bundle.
    pub test_host: Option<String>,
    /// The link-side host symbol reference (`BUNDLE_LOADER`, the same
    /// path as `TEST_HOST`); the consult refuses an app-hosted target
    /// without it.
    pub bundle_loader: Option<String>,
}

impl TestBundleTarget {
    /// Validates the target description before any build or run is
    /// planned (HBR-1703): a module name, at least one source, a
    /// `.xctest` bundle name, and the host/loader pair complete.
    ///
    /// # Errors
    ///
    /// [`TestError::TargetInvalid`] naming the violated rule.
    pub fn validate(&self) -> TestResult<()> {
        if self.module_name.is_empty() {
            return Err(TestError::TargetInvalid {
                detail: "the target carries an empty module name".to_owned(),
            });
        }
        if self.sources.is_empty() {
            return Err(TestError::TargetInvalid {
                detail: format!("target {} carries no sources", self.module_name),
            });
        }
        if !self.bundle_name.ends_with(TEST_BUNDLE_EXTENSION)
            || self.bundle_name.len() <= TEST_BUNDLE_EXTENSION.len()
        {
            return Err(TestError::TargetInvalid {
                detail: format!(
                    "bundle name {:?} does not end in {}",
                    self.bundle_name, TEST_BUNDLE_EXTENSION
                ),
            });
        }
        match (&self.test_host, &self.bundle_loader) {
            (Some(host), None) => {
                return Err(TestError::TargetInvalid {
                    detail: format!(
                        "app-hosted target {} declares TEST_HOST {host:?} without \
                         BUNDLE_LOADER",
                        self.module_name
                    ),
                });
            }
            (None, Some(loader)) => {
                return Err(TestError::TargetInvalid {
                    detail: format!(
                        "target {} declares BUNDLE_LOADER {loader:?} without TEST_HOST",
                        self.module_name
                    ),
                });
            }
            // The complete pair (or a logic bundle with neither) is
            // valid.
            _ => {}
        }
        Ok(())
    }
}

/// The `XCTest` framework search paths a test target compiles through:
/// the SDK's `Developer/Library/Frameworks` (where `XCTest.framework`
/// and friends live on the current SDK) and the platform directory's
/// own `Developer/Library/Frameworks` (where the platform's developer
/// frameworks live across SDKs). Paths return as the two-value
/// settings list, in the order Xcode composes them.
#[must_use]
pub fn xctest_framework_search_paths(sdk_root: &str, platform_dir: &str) -> Vec<String> {
    vec![
        format!("{sdk_root}/Developer/Library/Frameworks"),
        format!("{platform_dir}/Developer/Library/Frameworks"),
    ]
}

/// The expanded key-affecting build settings the target compiles
/// through (the map the catalog consumes): `ENABLE_TESTABILITY`,
/// `FRAMEWORK_SEARCH_PATHS` (space-joined, the settings-list form),
/// and the `TEST_HOST`/`BUNDLE_LOADER` pair when the target is
/// app-hosted.
///
/// # Errors
///
/// [`TestError::TargetInvalid`] when the target fails validation.
pub fn test_settings(target: &TestBundleTarget) -> TestResult<BTreeMap<String, String>> {
    target.validate()?;
    let mut settings = BTreeMap::new();
    if target.testability {
        settings.insert("ENABLE_TESTABILITY".to_owned(), "YES".to_owned());
    }
    if !target.framework_search_paths.is_empty() {
        settings.insert(
            "FRAMEWORK_SEARCH_PATHS".to_owned(),
            target.framework_search_paths.join(" "),
        );
    }
    if let Some(host) = &target.test_host {
        settings.insert("TEST_HOST".to_owned(), host.clone());
    }
    if let Some(loader) = &target.bundle_loader {
        settings.insert("BUNDLE_LOADER".to_owned(), loader.clone());
    }
    Ok(settings)
}

/// Synthesizes the swift compile argv for the target through the real
/// `hbr-compile` catalog (HM-45's seam): the testability setting
/// lowers to `-enable-testing` through the catalog row, the `XCTest`
/// search paths lower to `-F<dir>`, and the module/output-file-map
/// layout follows the compiler planner's own contract.
///
/// # Errors
///
/// [`TestError::TargetInvalid`] when the target fails validation or
/// the catalog refuses one of the target's settings.
pub fn swift_test_compile_argv(
    root: &Path,
    sdk_root: Option<&Path>,
    target: &TestBundleTarget,
) -> TestResult<Vec<String>> {
    let settings = test_settings(target)?;
    let module_dir = format!("build/{}", target.module_name);
    let argv = swift_compile_argv(
        root,
        sdk_root,
        SwiftCompilePlan {
            module_name: &target.module_name,
            module_dir: &module_dir,
            sources: &target.sources,
            triple: &target.triple,
            min_os: &target.min_os,
            settings: &settings,
            toolchain_fingerprint: "test-bundle-target",
            parse_as_library: true,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        },
    )
    .map_err(|error| TestError::TargetInvalid {
        detail: error.to_string(),
    })?;
    Ok(argv)
}

/// The bundle link consult for the target through the real
/// `hbr-bundle` seam (HM-70 A2): the `.xctest` product links as
/// `MH_BUNDLE`, and an app-hosted target carries its
/// `BUNDLE_LOADER` path so two-level namespace symbol resolution
/// resolves against the host executable.
///
/// # Errors
///
/// [`TestError::TargetInvalid`] when the target fails validation or
/// the consult refuses the loader path (not a repo-relative token).
pub fn test_bundle_link_consult(target: &TestBundleTarget) -> TestResult<LoadableBundleLink> {
    target.validate()?;
    loadable_bundle_link(Product::TestBundle, target.bundle_loader.as_deref()).map_err(|error| {
        TestError::TargetInvalid {
            detail: error.to_string(),
        }
    })
}
