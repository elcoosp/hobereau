//! The settings-driven swiftc argv synthesis (HM-25 scope: "Driver mode
//! policy: batch mode for debug, WMO for release; -num-threads.
//! output-file-map generation … deterministic and tokenized.
//! -emit-module, -emit-objc-header, -module-name, -parse-as-library,
//! -target, -sdk, -F/-I, -swift-version, language modes, strict
//! concurrency, -index-store-path, -file-prefix-map, -debug-prefix-map.
//! Implicit module cache redirected to a `modcache/<toolchain-fp>` dir.
//! Swift diagnostics parsed with spans") and the module product bundle —
//! the CAS payload of one module compile.
//!
//! Like the clang synthesis ([`crate::clang`]) this is a pure function
//! over the *expanded* build settings (the caller composes the
//! `hbr-model` settings stack per HM-19; the `SwiftPM` lowering bakes the
//! tools-version default `SWIFT_VERSION` into the target's settings per
//! HM-21, which is the "tools-version defaults" of HM-25 A4). The executed
//! argv is repo-relative — the driver runs every tool with `cwd =` the
//! worktree root — so the checkout path appears only inside the two
//! prefix-map flags (A2/A3). Unknown setting values fail closed with
//! `HBR-0612` (§1 non-goals: never silently skip).
//!
//! FENCE (HM-25): no explicit modules, macros or file-level incrementality
//! (HM-42/44/46). The `-emit-module` capability of the scope rides the
//! module interface entry of the output-file-map (a separate `-emit-module`
//! invocation would drop the objects) and the existing explicit-module
//! factory ([`crate::swift_module_actions`], HM-09); both are untouched
//! seams, not new HM-25 surface.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_model::Product;

use crate::clang::words;
use crate::error::{CompileError, CompileResult};

/// One swiftc compile plan: the inputs the argv synthesis needs beyond the
/// worktree root and the probed SDK root. Pure data — see
/// [`swift_compile_argv`].
#[derive(Clone, Copy)]
pub struct SwiftCompilePlan<'a> {
    /// The module (target) name (`-module-name`).
    pub module_name: &'a str,
    /// The module output dir the `output-file-map` and the `ObjC` interface
    /// header ride (HM-71 A2): `build/<platform>/<module>` under the
    /// multi-platform planner, `build/<module>` in the phase-1 layout.
    /// The argv's `-output-file-map` and `-emit-objc-header-path` are the
    /// same function of this dir as the declared action outputs.
    pub module_dir: &'a str,
    /// Every source of the module (the output-file-map and the argv's
    /// inputs), repo-relative.
    pub sources: &'a [String],
    /// The deployment triple (`-target`; HM-67 A1: the destination
    /// derivation; the legacy stem when no destination rides).
    pub triple: &'a str,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: &'a str,
    /// The expanded key-affecting build settings for this compile.
    pub settings: &'a BTreeMap<String, String>,
    /// The toolchain fingerprint (the implicit module cache directory is
    /// fingerprint-scoped: `<build>/modcache/<fp>`).
    pub toolchain_fingerprint: &'a str,
    /// Library products parse as library (`-parse-as-library`).
    pub parse_as_library: bool,
    /// Whole-module compile parallelism (`-num-threads`); `None` omits the
    /// flag.
    pub num_threads: Option<usize>,
    /// The swiftc driver's parallel job count (`-j`): a batch-mode module
    /// compile fans its frontend jobs over this many slots. `None` leaves
    /// the driver default.
    pub jobs: Option<usize>,
    /// The build is explicit-module (HM-42, A4): the argv references NO
    /// implicit module cache — the flag pair is omitted so the invocation
    /// cannot read or write the implicit cache.
    pub explicit_modules: bool,
    /// The `ObjC` bridging header the module loads (`-import-objc-header`,
    /// repo-relative; HM-43) — its digest rides the action's key inputs so
    /// a bridging-header edit moves the swift module's key. `None` compiles
    /// without a bridging header.
    pub bridging_header: Option<&'a str>,
    /// The built macro plugins the compile loads (`-load-plugin-executable
    /// <path>#<module>`, HM-44 A1). Empty compiles without them.
    pub macro_plugins: &'a [crate::macros::MacroPluginInput],
    /// The toolchain-provided plugins the compile loads through the
    /// external-plugin seam (`-external-plugin-path <path>#<module>`,
    /// HM-44 A4). Empty compiles without them.
    pub toolchain_plugins: &'a [crate::macros::ToolchainPlugin],
}

/// The normalized swift language mode (`4`, `4.2`, `5`, `6`).
pub(crate) fn language_mode(settings: &BTreeMap<String, String>) -> CompileResult<String> {
    let Some(value) = settings.get("SWIFT_VERSION") else {
        // The compiler's tools-version default: mode 5 (the lowering bakes
        // `SWIFT_VERSION` from the tools version, so absence means the
        // model says nothing — the compiler default applies, HM-25 A4).
        return Ok("5".to_owned());
    };
    match value.as_str() {
        "4" | "4.0" => Ok("4".to_owned()),
        "4.2" => Ok("4.2".to_owned()),
        "5" | "5.0" | "5.1" | "5.2" | "5.3" | "5.4" | "5.5" | "5.6" | "5.7" | "5.8" | "5.9"
        | "5.10" => Ok("5".to_owned()),
        "6" | "6.0" | "6.1" | "6.2" | "6.3" => Ok("6".to_owned()),
        _ => Err(CompileError::SwiftSettingInvalid {
            setting: "SWIFT_VERSION".to_owned(),
            value: value.clone(),
        }),
    }
}

/// The strict-concurrency level from the model: the `SWIFT_STRICT_CONCURRENCY`
/// setting when set; the Swift 6 mode default (`complete`) when the derived
/// language mode is 6; `None` otherwise (mode 5 compiles without the flag).
pub(crate) fn strict_concurrency(
    settings: &BTreeMap<String, String>,
    mode: &str,
) -> CompileResult<Option<String>> {
    match settings.get("SWIFT_STRICT_CONCURRENCY") {
        Some(level) if matches!(level.as_str(), "minimal" | "targeted" | "complete") => {
            Ok(Some(level.clone()))
        }
        Some(level) => Err(CompileError::SwiftSettingInvalid {
            setting: "SWIFT_STRICT_CONCURRENCY".to_owned(),
            value: level.clone(),
        }),
        None if mode == "6" => Ok(Some("complete".to_owned())),
        None => Ok(None),
    }
}

/// The optimization level from the model (`SWIFT_OPTIMIZATION_LEVEL`):
/// `-Onone` (or absence) is the debug default, `-O`/`-Osize`/`-Ounchecked`
/// the release set. Unknown values fail closed.
pub(crate) fn optimization(settings: &BTreeMap<String, String>) -> CompileResult<Option<&String>> {
    match settings.get("SWIFT_OPTIMIZATION_LEVEL") {
        Some(level) if matches!(level.as_str(), "-Onone" | "-O" | "-Osize" | "-Ounchecked") => {
            Ok(Some(level))
        }
        Some(level) => Err(CompileError::SwiftSettingInvalid {
            setting: "SWIFT_OPTIMIZATION_LEVEL".to_owned(),
            value: level.clone(),
        }),
        None => Ok(None),
    }
}

/// The driver-mode flag (HM-25 scope: "Driver mode policy: batch mode for
/// debug, WMO for release"): `SWIFT_COMPILATION_MODE` overrides; absent,
/// the optimization policy applies — `-Onone`/absent rides batch mode
/// (debug), `-O*` rides whole-module optimization (release).
pub(crate) fn driver_mode(
    settings: &BTreeMap<String, String>,
) -> CompileResult<Option<&'static str>> {
    match settings.get("SWIFT_COMPILATION_MODE").map(String::as_str) {
        Some("wholemodule") => Ok(Some("-wmo")),
        Some("incremental") => Ok(Some("-enable-batch-mode")),
        Some("singlefile") => Ok(None),
        Some(mode) => Err(CompileError::SwiftSettingInvalid {
            setting: "SWIFT_COMPILATION_MODE".to_owned(),
            value: mode.to_owned(),
        }),
        None => Ok(match optimization(settings)?.map(String::as_str) {
            Some("-Onone") | None => Some("-enable-batch-mode"),
            Some(_) => Some("-wmo"),
        }),
    }
}

/// Whether the swift driver mode is whole-module optimization: `swiftc`
/// ignores the output-file-map's per-source object entries in WMO and
/// writes one module object instead, so the caller declares the single
/// explicit `-o` output the argv passes.
pub(crate) fn whole_module(settings: &BTreeMap<String, String>) -> CompileResult<bool> {
    Ok(driver_mode(settings)? == Some("-wmo"))
}

/// The prefix-aware interface header path (HM-71 A2): the same layout
/// under `module_dir` (`build/<platform>/<module>`), matching the
/// per-platform plan's module dir.
fn objc_header_path_in(module_dir: &str, header_name: &str) -> String {
    format!("{module_dir}/{header_name}")
}

/// The prefix-aware consult (HM-71 A2): the header path under
/// `module_dir`, the same function of the settings as the phase-1 form.
pub(crate) fn objc_interface_header_path_in(
    module_dir: &str,
    settings: &BTreeMap<String, String>,
) -> Option<String> {
    settings
        .get("SWIFT_OBJC_INTERFACE_HEADER_NAME")
        .filter(|name| !name.is_empty())
        .map(|name| objc_header_path_in(module_dir, name))
}

/// The C++ interop flags (HM-43 A4: "C++ interop flags propagate across
/// module boundaries per Swift's rules"): `SWIFT_OBJC_INTEROP_MODE=objcxx`
/// rides `-cxx-interoperability-mode=default`, and the target's
/// `CLANG_CXX_LANGUAGE_STANDARD` propagates through `-Xcc -std=` so the
/// swift importer parses C++ with the same standard the clang TUs of the
/// target compile with. `objc` (or absence) adds no flag; an unknown mode
/// fails closed.
fn cxx_interop_flags(settings: &BTreeMap<String, String>) -> CompileResult<Vec<String>> {
    match settings.get("SWIFT_OBJC_INTEROP_MODE").map(String::as_str) {
        None | Some("objc") => Ok(Vec::new()),
        Some("objcxx") => {
            let mut flags = vec!["-cxx-interoperability-mode=default".to_owned()];
            if let Some(standard) = settings.get("CLANG_CXX_LANGUAGE_STANDARD") {
                flags.push("-Xcc".to_owned());
                flags.push(format!("-std={standard}"));
            }
            Ok(flags)
        }
        Some(mode) => Err(CompileError::SwiftSettingInvalid {
            setting: "SWIFT_OBJC_INTEROP_MODE".to_owned(),
            value: mode.to_owned(),
        }),
    }
}

/// The deterministic implicit module-cache directory for one toolchain
/// fingerprint (HM-25 scope: "Implicit module cache redirected to
/// `<cache>/modcache/<toolchain-fp>/`"), repo-relative under the build
/// tree so the path is hermetic and identical at every checkout root.
#[must_use]
pub fn module_cache_path(toolchain_fingerprint: &str) -> String {
    format!("build/modcache/{toolchain_fingerprint}")
}

/// `true` when the product compiles with `-parse-as-library`: libraries
/// (static, dynamic, framework) carry no `main.swift` semantics;
/// executables, applications, bundles and test bundles do.
#[must_use]
pub const fn parse_as_library(product: Product) -> bool {
    matches!(
        product,
        Product::StaticLib | Product::DynamicLib | Product::Framework
    )
}

/// Whether the swift compile passes `-parse-as-library` for a target's
/// sources: libraries always do; an executable target does when it carries
/// no `main.swift` (the `SwiftPM` rule — an `@main` type needs the flag, a
/// top-level `main.swift` entry point must not get it).
#[must_use]
pub fn parses_as_library(product: Product, sources: &[String]) -> bool {
    parse_as_library(product)
        || (product == Product::Application
            && !sources
                .iter()
                .any(|source| source == "main.swift" || source.ends_with("/main.swift")))
}

/// Synthesizes the full swiftc invocation argv for one compile plan (HM-25
/// scope, catalog-driven since HM-45). The argv is repo-relative (the
/// driver runs with `cwd =` the worktree root), in the documented order:
/// module identity, the settings-catalog block (language mode, strict
/// concurrency, optimization, driver mode, debug information, testability,
/// active conditions, coverage, sanitizers, index store — the
/// [`crate::FLAGS_TABLE`] swift rows, values failing closed), target, SDK,
/// C++ interop (HM-43), C-family defines forwarded to the Clang importer
/// (`-Xcc -D…`), framework and include search paths, verbatim flag
/// group, the bridging header (HM-43), compile parallelism, module-cache
/// redirect, prefix maps, dependency emission, the output-file-map, the
/// objc interface header, the explicit-module flags, the macro plugin
/// edges (HM-44), and the sources.
///
/// The probed SDK root rides `-sdk` with its absolute path — it sits
/// outside the worktree root, so [`crate::swiftc_action`] strips the pair
/// from the KEY argv and the SDK identity is carried by the key's
/// `sdk_fingerprint` instead (the same contract the link stage applies to
/// `-syslibroot`; §5.2 preimage rules).
///
/// # Errors
///
/// [`CompileError::SwiftSettingInvalid`] (`HBR-0612`) when a swift setting
/// carries a value outside its documented set (`SWIFT_VERSION`,
/// `SWIFT_STRICT_CONCURRENCY`, `SWIFT_OPTIMIZATION_LEVEL`,
/// `SWIFT_COMPILATION_MODE`); [`CompileError::SettingValueInvalid`]
/// (`HBR-0620`) for any other catalog setting value outside its documented
/// set (`DEBUG_INFORMATION_FORMAT`, `ENABLE_*`, sanitizers).
pub fn swift_compile_argv(
    root: &Path,
    sdk_root: Option<&Path>,
    plan: SwiftCompilePlan<'_>,
) -> CompileResult<Vec<String>> {
    let settings = plan.settings;
    let mut argv = vec![
        "swiftc".to_owned(),
        "-module-name".to_owned(),
        plan.module_name.to_owned(),
    ];
    // Swift's `package` access level needs the package identity: SwiftPM
    // always passes `-package-name <identity>`; the importer carries the
    // package name in the setting (the HM-55 corpus hit the missing flag
    // on SwiftUIX's `package` declarations).
    if let Some(package_name) = settings
        .get("SWIFT_PACKAGE_NAME")
        .map(String::as_str)
        .filter(|name| !name.trim().is_empty())
    {
        argv.push("-package-name".to_owned());
        argv.push(package_name.to_owned());
    }
    if plan.parse_as_library {
        argv.push("-parse-as-library".to_owned());
    }
    // The settings-catalog block (HM-45): the FLAGS_TABLE swift rows, in
    // table order — language mode, strict concurrency (mode-6 default),
    // optimization, driver mode (optimization-derived), debug information,
    // testability, active conditions, coverage, sanitizers, index store.
    argv.extend(crate::flags::swift_catalog_flags(
        settings,
        plan.module_name,
    )?);
    argv.push("-target".to_owned());
    argv.push(plan.triple.to_owned());
    if let Some(sdk) = sdk_root {
        argv.push("-sdk".to_owned());
        argv.push(sdk.display().to_string());
    }
    // C++ interop (HM-43 A4): the mode flag and the `-Xcc -std=` standard
    // propagation, per Swift's rules — fail closed on an unknown mode.
    argv.extend(cxx_interop_flags(settings)?);
    // SwiftPM forwards the target's C-family preprocessor definitions to
    // the Clang importer (`-Xcc -D<define>`): an imported header may gate
    // declarations on such a define (sentry-cocoa's `#if SWIFT_PACKAGE`
    // wrapper declarations).
    for definition in words(settings.get("GCC_PREPROCESSOR_DEFINITIONS")) {
        argv.push("-Xcc".to_owned());
        argv.push(format!("-D{definition}"));
    }
    for path in words(settings.get("FRAMEWORK_SEARCH_PATHS")) {
        argv.push(format!("-F{path}"));
    }
    for path in words(settings.get("HEADER_SEARCH_PATHS")) {
        argv.push(format!("-I{path}"));
    }
    argv.extend(words(settings.get("OTHER_SWIFT_FLAGS")));
    if let Some(header) = plan.bridging_header {
        argv.push("-import-objc-header".to_owned());
        argv.push(header.to_owned());
    }
    if let Some(threads) = plan.num_threads {
        argv.push("-num-threads".to_owned());
        argv.push(threads.to_string());
    }
    if let Some(jobs) = plan.jobs {
        argv.push(format!("-j{jobs}"));
    }
    // A4 (HM-42): an explicit-module build performs zero reads and writes
    // in the implicit module cache — the argv never references it.
    if !plan.explicit_modules {
        argv.push("-module-cache-path".to_owned());
        argv.push(module_cache_path(plan.toolchain_fingerprint));
    }
    // The prefix maps are the only elements allowed to carry the checkout
    // path: they exist to erase it from the tool's path handling (A2/A3).
    // swiftc's driver takes each prefix map as its own option plus a
    // value argument (`-file-prefix-map old=new`); the joined
    // `-file-prefix-map=old=new` spelling is an unknown argument.
    argv.push("-file-prefix-map".to_owned());
    argv.push(format!("{}=@repo", root.display()));
    argv.push("-debug-prefix-map".to_owned());
    argv.push(format!("{}=@repo", root.display()));
    // `-emit-module` is what makes swiftc write the `swiftmodule` entry
    // the output-file-map names: without it the driver emits only the
    // object and the `.d` and the compile's module output never lands.
    argv.push("-emit-module".to_owned());
    argv.push("-emit-module-path".to_owned());
    argv.push(format!(
        "{}/{}.swiftmodule",
        plan.module_dir, plan.module_name
    ));
    // `-c`: compile to objects only. With `-emit-module` alone the
    // driver makes a module-only job and writes no `.o`.
    argv.push("-c".to_owned());
    argv.push("-emit-dependencies".to_owned());
    argv.push("-output-file-map".to_owned());
    argv.push(format!("{}/output-file-map.json", plan.module_dir));
    // WMO emits ONE object for the whole module and swift-driver ignores
    // the output-file-map's per-source object entries (it defaults to
    // `<module>.o` in the cwd): pass the explicit module object path so
    // the object lands in the deterministic `build/<module>/` layout.
    if whole_module(settings)? {
        argv.push("-o".to_owned());
        argv.push(format!("{}/{}.o", plan.module_dir, plan.module_name));
    }
    if let Some(header) = objc_interface_header_path_in(plan.module_dir, settings) {
        argv.push("-emit-objc-header".to_owned());
        argv.push("-emit-objc-header-path".to_owned());
        argv.push(header);
    }
    // HM-44 A1: the trusted macro plugins ride `-load-plugin-executable`
    // (repo-relative executable `#` module). HM-44 A4: the
    // toolchain-discovered plugins ride `-external-plugin-path` (absolute
    // toolchain paths; the key side drops the pair — their identity rides
    // the toolchain fingerprint).
    for plugin in plan.macro_plugins {
        argv.push("-load-plugin-executable".to_owned());
        argv.push(format!("{}#{}", plugin.executable, plugin.module));
    }
    for plugin in plan.toolchain_plugins {
        argv.push("-external-plugin-path".to_owned());
        argv.push(format!("{}#{}", plugin.path.display(), plugin.name));
    }
    Ok(argv)
}

/// The CAS payload of one module compile (HM-25): the canonical bundle of
/// the module's declared products — every object plus the module
/// interface — so a multi-output compile caches under its single action
/// key without losing any product, and cache-hit consumers (the link
/// stage's per-object digests) extract exactly the bytes each product had.
///
/// Encoding v1: `u32 LE` entry count, then per entry in sorted path order
/// `u32 LE` path length, path bytes, `u32 LE` content length, content
/// bytes. Sorting makes the encoding a pure function of the products;
/// decoding is total: a truncated, overlong or empty payload fails closed
/// with `HBR-0613` (a lying or poisoned payload never decodes into
/// half a module).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleProduct {
    /// The products, sorted by repo-relative path.
    entries: Vec<(String, Vec<u8>)>,
}

impl ModuleProduct {
    /// An empty bundle.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts one product, keeping the list sorted by path (a repeated
    /// path replaces its bytes deterministically).
    pub fn push(&mut self, path: impl Into<String>, bytes: Vec<u8>) {
        let path = path.into();
        match self.entries.binary_search_by(|probe| probe.0.cmp(&path)) {
            Ok(index) => self.entries[index] = (path, bytes),
            Err(index) => self.entries.insert(index, (path, bytes)),
        }
    }

    /// The products, sorted by repo-relative path.
    #[must_use]
    pub fn entries(&self) -> &[(String, Vec<u8>)] {
        &self.entries
    }

    /// One product's bytes, by its repo-relative path.
    #[must_use]
    pub fn entry(&self, path: &str) -> Option<&[u8]> {
        self.entries
            .binary_search_by(|probe| probe.0.as_str().cmp(path))
            .ok()
            .map(|index| self.entries[index].1.as_slice())
    }

    /// Encodes the bundle (encoding v1; see the type docs).
    ///
    /// # Panics
    ///
    /// Only if a path or entry count exceeds `u32::MAX`, which no
    /// addressable module product reaches.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(
            &u32::try_from(self.entries.len())
                .expect("entry count fits")
                .to_le_bytes(),
        );
        for (path, bytes) in &self.entries {
            out.extend_from_slice(
                &u32::try_from(path.len())
                    .expect("path length fits")
                    .to_le_bytes(),
            );
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(
                &u32::try_from(bytes.len())
                    .expect("content length fits")
                    .to_le_bytes(),
            );
            out.extend_from_slice(bytes);
        }
        out
    }

    /// Decodes a bundle, failing closed (HBR-0613) on a truncated, overlong
    /// or empty payload.
    ///
    /// # Errors
    ///
    /// [`CompileError::ModuleProductInvalid`] when the payload is not a
    /// well-formed encoding v1 bundle with at least one entry.
    pub fn decode(bytes: &[u8]) -> CompileResult<Self> {
        let mut cursor = 0usize;
        let read_u32 = |cursor: &mut usize| -> CompileResult<u32> {
            let slice = bytes.get(*cursor..*cursor + 4).ok_or_else(|| {
                CompileError::ModuleProductInvalid {
                    detail: "payload ends inside a length field".to_owned(),
                }
            })?;
            *cursor += 4;
            let raw = [slice[0], slice[1], slice[2], slice[3]];
            Ok(u32::from_le_bytes(raw))
        };
        let count = read_u32(&mut cursor)?;
        if count == 0 {
            return Err(CompileError::ModuleProductInvalid {
                detail: "payload carries zero entries".to_owned(),
            });
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let path_length = read_u32(&mut cursor)? as usize;
            let path = bytes.get(cursor..cursor + path_length).ok_or_else(|| {
                CompileError::ModuleProductInvalid {
                    detail: "payload ends inside a path field".to_owned(),
                }
            })?;
            cursor += path_length;
            let path = String::from_utf8(path.to_vec()).map_err(|e| {
                CompileError::ModuleProductInvalid {
                    detail: format!("entry path is not UTF-8: {e}"),
                }
            })?;
            let content_length = read_u32(&mut cursor)? as usize;
            let content = bytes
                .get(cursor..cursor + content_length)
                .ok_or_else(|| CompileError::ModuleProductInvalid {
                    detail: "payload ends inside a content field".to_owned(),
                })?
                .to_vec();
            cursor += content_length;
            entries.push((path, content));
        }
        if cursor != bytes.len() {
            return Err(CompileError::ModuleProductInvalid {
                detail: format!("payload carries {} trailing bytes", bytes.len() - cursor),
            });
        }
        Ok(ModuleProduct { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_mode_normalizes_the_documented_versions_and_fails_closed() {
        let settings =
            |value: &str| BTreeMap::from([("SWIFT_VERSION".to_owned(), value.to_owned())]);
        assert_eq!(language_mode(&settings("6.0")).expect("6.0"), "6");
        assert_eq!(language_mode(&settings("6")).expect("6"), "6");
        assert_eq!(language_mode(&settings("5.0")).expect("5.0"), "5");
        assert_eq!(language_mode(&settings("5.9")).expect("5.9"), "5");
        assert_eq!(language_mode(&settings("4.2")).expect("4.2"), "4.2");
        assert_eq!(language_mode(&settings("4.0")).expect("4.0"), "4");
        assert_eq!(language_mode(&BTreeMap::new()).expect("absent"), "5");
        let error = language_mode(&settings("3.0")).expect_err("3.0 fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0612");
        let error = language_mode(&settings("banana")).expect_err("banana fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0612");
    }

    #[test]
    fn executable_targets_parse_as_library_unless_they_carry_main_swift() {
        let client = vec!["Sources/App/Client.swift".to_owned()];
        let main = vec!["Sources/App/main.swift".to_owned()];
        assert!(parses_as_library(Product::StaticLib, &client));
        assert!(
            parses_as_library(Product::Application, &client),
            "an @main executable parses as a library (SwiftPM's rule)"
        );
        assert!(
            !parses_as_library(Product::Application, &main),
            "a top-level main.swift executable keeps top-level code"
        );
        assert!(!parses_as_library(Product::TestBundle, &client));
    }

    #[test]
    fn module_cache_path_is_fingerprint_scoped_and_repo_relative() {
        let path = module_cache_path("abc123");
        assert_eq!(path, "build/modcache/abc123");
        assert!(!path.starts_with('/'));
    }
}
