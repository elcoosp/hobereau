//! The [`LinkRequest`], its typed [`LinkFlags`]/[`LinkLibrary`]/
//! [`SearchPath`] surface, the output kinds and the shared ld64-shaped
//! argv builder (docs/ARCHITECTURE.md §5.5, HM-26).
//!
//! The argv is **root-independent** (A3): every worktree path is
//! repo-relative — the tool driver runs with the worktree root as cwd —
//! and the only out-of-root element is the `-syslibroot` SDK pair, whose
//! identity rides the key's `sdk_fingerprint` (the same contract the
//! compile stage applies to `-sdk`/`-isysroot`). Element order is the
//! canonical order documented on [`build_ld64_argv`]; the committed
//! golden (`tests/goldens/ld64_argv_v1.txt`) pins it.

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;

use crate::error::{LinkError, LinkResult};

/// The §5.5 output kinds: `MH_EXECUTE | MH_DYLIB | MH_BUNDLE | -r`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// `MH_EXECUTE`: a runnable executable.
    Execute,
    /// `MH_DYLIB`: a dynamic library (`-dylib`).
    Dylib,
    /// `MH_BUNDLE`: a loadable bundle (`-bundle`).
    Bundle,
    /// A relocatable object (`-r`).
    Relocatable,
}

impl OutputKind {
    /// The ld64 flag selecting this kind; `None` for executables (the ld
    /// default).
    #[must_use]
    pub const fn flag(self) -> Option<&'static str> {
        match self {
            OutputKind::Execute => None,
            OutputKind::Dylib => Some("-dylib"),
            OutputKind::Bundle => Some("-bundle"),
            OutputKind::Relocatable => Some("-r"),
        }
    }
}

/// One ld input: a repo-relative [`PathToken`] plus its content digest
/// (§5.5: "objects/archives (PathTokens+digests)").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkInput {
    /// The repo-relative input path.
    pub token: PathToken,
    /// The input's BLAKE3 digest (content identity, not a stat triple).
    pub digest: String,
}

/// One typed library reference (HM-26 scope: "libs (dylib, tbd, framework
/// weak/needed/reexport/hidden, static)").
///
/// The argv spellings are the real ld64 flags, verified against
/// `apple-oss-distributions/ld64` `src/ld/Options.cpp`:
/// `-l`, `-weak-l`, `-needed-l`, `-hidden-l`, `-reexport-l` (dylib
/// name forms), `-framework`, `-weak_framework`, `-needed_framework`,
/// `-reexport_framework` (framework forms), and plain file arguments for
/// tbd stubs and explicit static archives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkLibrary {
    /// `-l<name>`: a dylib reference (needed is the ld default).
    Dylib {
        /// The `-l` name (`System` for `-lSystem`).
        name: String,
    },
    /// `-weak-l<name>`: a weakly-imported dylib.
    DylibWeak {
        /// The `-l` name.
        name: String,
    },
    /// `-needed-l<name>`: a dylib that must load even if unused.
    DylibNeeded {
        /// The `-l` name.
        name: String,
    },
    /// `-hidden-l<name>`: a dylib hidden from re-export.
    DylibHidden {
        /// The `-l` name.
        name: String,
    },
    /// `-reexport-l<name>`: a dylib whose symbols re-export.
    DylibReexport {
        /// The `-l` name.
        name: String,
    },
    /// A text-based stub (`.tbd`) referenced by a repo-relative token —
    /// ld64 links tbd files passed as plain file arguments.
    Tbd {
        /// The stub's repo-relative token.
        token: PathToken,
    },
    /// An explicit static archive referenced by a repo-relative token
    /// (archives that need digest keying ride
    /// [`LinkRequest::inputs`] instead).
    Static {
        /// The archive's repo-relative token.
        token: PathToken,
    },
    /// `-framework <name>`: a framework reference (needed is the default).
    Framework {
        /// The framework name (without the `.framework` suffix).
        name: String,
    },
    /// `-weak_framework <name>`.
    FrameworkWeak {
        /// The framework name.
        name: String,
    },
    /// `-needed_framework <name>`.
    FrameworkNeeded {
        /// The framework name.
        name: String,
    },
    /// `-reexport_framework <name>`.
    FrameworkReexport {
        /// The framework name.
        name: String,
    },
    /// A hidden framework. ld64 has **no** flag for this kind — the kind
    /// is modeled (the request can carry it) and the backend refuses it
    /// with [`LinkError::LibraryKindUnsupported`] (`HBR-0708`) and a fix
    /// string, never silently dropping it (P2).
    FrameworkHidden {
        /// The framework name.
        name: String,
    },
}

impl LinkLibrary {
    /// The model name of this kind, for diagnostics and the journal.
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            LinkLibrary::Dylib { .. } => "dylib",
            LinkLibrary::DylibWeak { .. } => "dylib_weak",
            LinkLibrary::DylibNeeded { .. } => "dylib_needed",
            LinkLibrary::DylibHidden { .. } => "dylib_hidden",
            LinkLibrary::DylibReexport { .. } => "dylib_reexport",
            LinkLibrary::Tbd { .. } => "tbd",
            LinkLibrary::Static { .. } => "static",
            LinkLibrary::Framework { .. } => "framework",
            LinkLibrary::FrameworkWeak { .. } => "framework_weak",
            LinkLibrary::FrameworkNeeded { .. } => "framework_needed",
            LinkLibrary::FrameworkReexport { .. } => "framework_reexport",
            LinkLibrary::FrameworkHidden { .. } => "framework_hidden",
        }
    }

    /// The argv elements this reference synthesizes (empty for kinds the
    /// backend refuses — check [`LinkLibrary::FrameworkHidden`] before
    /// calling, or use [`build_ld64_argv`], which refuses with
    /// `HBR-0708`).
    #[must_use]
    pub fn argv(self) -> Vec<String> {
        match self {
            LinkLibrary::Dylib { name } => vec![format!("-l{name}")],
            LinkLibrary::DylibWeak { name } => vec![format!("-weak-l{name}")],
            LinkLibrary::DylibNeeded { name } => vec![format!("-needed-l{name}")],
            LinkLibrary::DylibHidden { name } => vec![format!("-hidden-l{name}")],
            LinkLibrary::DylibReexport { name } => vec![format!("-reexport-l{name}")],
            LinkLibrary::Tbd { token } | LinkLibrary::Static { token } => {
                vec![token.as_path().display().to_string()]
            }
            LinkLibrary::Framework { name } => vec!["-framework".to_owned(), name],
            LinkLibrary::FrameworkWeak { name } => {
                vec!["-weak_framework".to_owned(), name]
            }
            LinkLibrary::FrameworkNeeded { name } => {
                vec!["-needed_framework".to_owned(), name]
            }
            LinkLibrary::FrameworkReexport { name } => {
                vec!["-reexport_framework".to_owned(), name]
            }
            // ld64 has no hidden-framework flag (verified against ld64's
            // Options.cpp); `build_ld64_argv` refuses the kind with a fix
            // string before any argv is built, so synthesis never reaches
            // this arm.
            LinkLibrary::FrameworkHidden { .. } => Vec::new(),
        }
    }
}

/// Which search path list a [`SearchPath`] extends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchPathKind {
    /// The dylib/archive search path (`-L`).
    Library,
    /// The framework search path (`-F`).
    Framework,
}

/// One repo-relative search path entry (HM-26 scope: "search paths").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchPath {
    /// Which list the entry extends.
    pub kind: SearchPathKind,
    /// The directory's repo-relative token.
    pub token: PathToken,
}

/// The validated linker flag set (§5.5: typed `LinkFlags`, HM-26). Flags
/// enter the system as strings and are parsed into typed fields; unknown
/// flags are refused with a fix string, never silently dropped (A1).
///
/// argv synthesis emits the set flags in a fixed documented order (see
/// [`LinkFlags::argv_elements`]); the committed golden pins it. HM-49 A3
/// adds `-force_load`, the one value-taking flag in the table: it needs
/// the archive path as the next flag-list element (the real
/// `OTHER_LDFLAGS` shape — the flag and its path are two entries).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkFlags {
    dead_strip: bool,
    objc: bool,
    all_load: bool,
    force_load: Vec<PathToken>,
}

impl LinkFlags {
    /// The known-flag table (the ld64 flags the model reaches; HM-49 A3
    /// adds the value-taking `-force_load`). Extending it with a typed
    /// field is the documented fix path for new flags (A1).
    pub const KNOWN: [&'static str; 4] = ["-dead_strip", "-ObjC", "-all_load", "-force_load"];

    /// The empty flag set.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Parses `values` into the typed fields. Duplicate known flags are
    /// idempotent; `-force_load` consumes the next element as its archive
    /// path (HM-49 A3).
    ///
    /// # Errors
    ///
    /// [`LinkError::UnknownFlag`] (`HBR-0702`) when a flag is outside
    /// [`LinkFlags::KNOWN`]; the remediation carries the fix string (A1).
    /// [`LinkError::FlagValueMissing`] (`HBR-0725`) when `-force_load`
    /// arrives without the path element that follows it, or the path does
    /// not validate as a repo-relative token.
    pub fn parse(values: &[String]) -> LinkResult<Self> {
        let mut flags = Self::empty();
        let mut index = 0;
        while index < values.len() {
            match values[index].as_str() {
                "-dead_strip" => flags.dead_strip = true,
                "-ObjC" => flags.objc = true,
                "-all_load" => flags.all_load = true,
                "-force_load" => {
                    let path =
                        values
                            .get(index + 1)
                            .ok_or_else(|| LinkError::FlagValueMissing {
                                flag: "-force_load".to_owned(),
                                detail: "the flag list ends after -force_load".to_owned(),
                            })?;
                    let token = PathToken::new(path).map_err(|e| LinkError::FlagValueMissing {
                        flag: "-force_load".to_owned(),
                        detail: format!("{path:?} does not validate as a repo-relative token: {e}"),
                    })?;
                    flags.force_load.push(token);
                    index += 1; // the path element is consumed with the flag
                }
                other => {
                    return Err(LinkError::UnknownFlag {
                        flag: other.to_owned(),
                        fix: format!(
                            "use a flag from hbr-link's known-flag table ({}) or extend the \
                             table with a typed entry; unknown flags are refused, never \
                             silently dropped",
                            Self::KNOWN.join(", ")
                        ),
                    });
                }
            }
            index += 1;
        }
        Ok(flags)
    }

    /// `true` when `-dead_strip` is set (HM-26 scope: `dead_strip`).
    #[must_use]
    pub const fn dead_strip(&self) -> bool {
        self.dead_strip
    }

    /// `true` when `-ObjC` is set.
    #[must_use]
    pub const fn objc(&self) -> bool {
        self.objc
    }

    /// `true` when `-all_load` is set.
    #[must_use]
    pub const fn all_load(&self) -> bool {
        self.all_load
    }

    /// The `-force_load` archive paths (HM-49 A3), in canonical
    /// (lexicographic) order — the same content-derived tie-break the
    /// canonical input order uses, so permuting the declaration order of
    /// the flags list cannot move the argv.
    #[must_use]
    pub fn force_load(&self) -> Vec<PathToken> {
        let mut arcs = self.force_load.clone();
        arcs.sort_by_key(|token| token.as_path().display().to_string());
        arcs
    }

    /// The argv elements for the set flags, in the canonical fixed order
    /// (golden stability): `-dead_strip`, `-ObjC`, `-all_load`, then one
    /// `-force_load <path>` pair per requested archive (HM-49 A3).
    #[must_use]
    pub fn argv_elements(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.dead_strip {
            out.push("-dead_strip".to_owned());
        }
        if self.objc {
            out.push("-ObjC".to_owned());
        }
        if self.all_load {
            out.push("-all_load".to_owned());
        }
        for token in self.force_load() {
            out.push("-force_load".to_owned());
            out.push(token.as_path().display().to_string());
        }
        out
    }

    /// `true` when no flags are set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.dead_strip && !self.objc && !self.all_load && self.force_load.is_empty()
    }

    /// A copy with `-ObjC` requested (the propagation merge, HM-49 A3).
    #[must_use]
    pub fn with_objc(mut self) -> Self {
        self.objc = true;
        self
    }

    /// A copy with `-all_load` requested (the propagation merge, HM-49
    /// A3).
    #[must_use]
    pub fn with_all_load(mut self) -> Self {
        self.all_load = true;
        self
    }

    /// A copy with one `-force_load` archive path added (the propagation
    /// merge, HM-49 A3); duplicates of the same path collapse.
    #[must_use]
    pub fn with_force_load(mut self, token: PathToken) -> Self {
        if !self.force_load.contains(&token) {
            self.force_load.push(token);
        }
        self
    }
}

/// One link invocation (§5.5, HM-26): the output kind and arch,
/// objects/archives as `(PathToken, digest)` inputs, the typed library
/// references, search paths, the SDK root, platform + minos, rpaths,
/// install name, exports, order file, map and dependency-info outputs,
/// the typed [`LinkFlags`] and the output path.
///
/// Every worktree path is **repo-relative**: the request is portable
/// across checkout roots, the argv built from it is root-independent (A3)
/// and the key built from it needs no absolute path (A2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRequest {
    /// What the linker produces.
    pub output_kind: OutputKind,
    /// The target architecture (`"arm64"` in phase 1, §1).
    pub arch: String,
    /// The ordered object/archive inputs (order is semantically
    /// meaningful: symbol resolution follows argv order, so the key
    /// carries the digests in order — A2).
    pub inputs: Vec<LinkInput>,
    /// The typed library references.
    pub libraries: Vec<LinkLibrary>,
    /// The `-L`/`-F` search paths.
    pub search_paths: Vec<SearchPath>,
    /// The SDK root for `-syslibroot`, when a SDK was probed. The path is
    /// absolute and outside the worktree; it rides the executed argv and
    /// the key's `sdk_fingerprint`, never the key argv (§5.2).
    pub sdk_root: Option<PathBuf>,
    /// The toolchain root (`XcodeDefault.xctoolchain`), when a toolchain
    /// was probed. The path is absolute and outside the worktree; like
    /// [`LinkRequest::sdk_root`] it rides the executed argv only — the
    /// Swift runtime `-L` pairs derived from it are dropped from the key
    /// argv, and toolchain identity rides the key's
    /// `toolchain_fingerprint` (§5.2). The executable link needs the
    /// toolchain's `usr/lib/swift/macosx` on the search path for the
    /// Swift compatibility archives and the auto-linked runtime.
    pub toolchain_root: Option<PathBuf>,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The runtime search paths (`-rpath`); load-path strings such as
    /// `@loader_path/../Frameworks`. Out-of-root absolute paths are
    /// refused at key time (`HBR-0709`) — nothing non-hermetic enters a
    /// keyed preimage (§6.3).
    pub rpaths: Vec<String>,
    /// The dylib install name (`-install_name`, e.g. `@rpath/libFoo.dylib`
    /// — a load-path string, not a filesystem path).
    pub install_name: Option<String>,
    /// The exported-symbols list (`-exported_symbols_list`), repo-relative.
    pub exports: Option<PathToken>,
    /// The symbol order file (`-order_file`), repo-relative.
    pub order_file: Option<PathToken>,
    /// The map output (`-map`), repo-relative.
    pub map: Option<PathBuf>,
    /// The dependency-info output (`-dependency_info`), repo-relative.
    pub dependency_info: Option<PathBuf>,
    /// The output path, repo-relative.
    pub output: PathBuf,
    /// The validated typed flags.
    pub flags: LinkFlags,
    /// The per-platform link flags the policy derived (HM-67:
    /// [`crate::platform_flags`]): the canonical ld64 elements
    /// (`-fixup_chains` at-or-above the platform's chained-fixups floor
    /// or for `arm64e`), emitted after the typed flags and before
    /// `-install_name`. Content-derived (platform, `min_os`, arch) — never
    /// a path — so the argv stays root-independent (A3) and the key
    /// preimage carries them.
    pub platform_flags: Vec<String>,
    /// Mergeable libraries were requested for this link (HM-49: the
    /// merged-binary workflow). Phase 1's backend capability table does
    /// not carry the capability — both backends refuse the request typed
    /// (`HBR-0728`, [`crate::mergeable_decision`]) — and the table
    /// widens only with a real-tool probe (C.7: never a faked result).
    pub mergeable_libraries: bool,
    /// The loadable-bundle host (`-bundle_loader <path>`, HM-70 A2): the
    /// executable the bundle links against for two-level namespace
    /// symbol resolution, repo-relative, when a host is declared. The
    /// consult lives in `hbr-bundle`
    /// (`hbr_bundle::loadable_bundle_link`, HM-70 A2); the pair rides the
    /// tokenized argv (element 6.5), so the key carries it. The pgrd
    /// lowering defers it with the config tail (ADR-0022).
    pub bundle_loader: Option<PathBuf>,
    /// The requested `Info.plist` section embed (`-sectcreate __TEXT
    /// __info_plist <path>`, HM-70 A4): the command-line tool's plist
    /// rides inside the binary, repo-relative. Requested only — an
    /// absent field emits no `-sectcreate` (A4: the section never
    /// appears by default). The consult lives in `hbr-bundle`
    /// (`hbr_bundle::cli_info_plist_section`); the triplet rides the
    /// tokenized argv (element 6.6), so the key carries it. The pgrd
    /// lowering defers it with the config tail (ADR-0022).
    pub sectcreate_plist: Option<PathBuf>,
}

impl LinkRequest {
    /// Validates the request before any tool runs.
    ///
    /// # Errors
    ///
    /// [`LinkError::RequestInvalid`] (`HBR-0701`) when there are no
    /// inputs or the output path is empty.
    pub fn validate(&self) -> LinkResult<()> {
        if self.inputs.is_empty() {
            return Err(LinkError::RequestInvalid {
                detail: "the request carries no object/archive inputs".to_owned(),
            });
        }
        if self.output.as_os_str().is_empty() {
            return Err(LinkError::RequestInvalid {
                detail: "the output path is empty".to_owned(),
            });
        }
        if self
            .bundle_loader
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(LinkError::RequestInvalid {
                detail: "the declared bundle loader path is empty".to_owned(),
            });
        }
        if self
            .sectcreate_plist
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(LinkError::RequestInvalid {
                detail: "the requested Info.plist section path is empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// Builds the ld64-shaped argv (§2: "hobereau builds ld64-style argv and
/// hands it to `pgr`") in the **canonical order**, root-independent (A3):
///
/// 1. the tool;
/// 2. `-o <output>` (repo-relative, so drivers can address outputs);
/// 3. `-arch <arch>`;
/// 4. `-platform_version <platform> <min_os> <min_os>`;
/// 5. `-syslibroot <sdk>` when the request carries a SDK root (the only
///    out-of-root element — SDK identity rides the key's
///    `sdk_fingerprint`, so the pair is dropped from the key argv);
///    directly after it, a Catalyst request (HM-71 A1) emits the
///    iOSSupport `-F`/`-L` SDK-search pairs, dropped from the key argv
///    by the same contract;
/// 6. the output-kind flag (`-dylib`/`-bundle`/`-r`; executables need
///    none);
///    After the output-kind flag: `-bundle_loader <path>` when the
///    request declares a loadable bundle host (HM-70 A2), then the
///    `-sectcreate __TEXT __info_plist <path>` triplet when the request
///    asks for the `Info.plist` section (HM-70 A4) — both repo-relative
///    and key-affecting;
/// 7. the typed flags in the fixed order `-dead_strip`, `-ObjC`,
///    `-all_load`; (7.5) the per-platform policy flags (HM-67,
///    `crate::platform_flags`), request order;
/// 8. `-install_name <name>` when set;
/// 9. one `-rpath <path>` per rpath, request order;
/// 10. `-L<dir>` for every library search path, then `-F<dir>` for every
///     framework search path (joined forms, request order within each
///     kind);
/// 11. the object/archive inputs, request order (repo-relative);
/// 12. the library references, request order (each kind's real ld64
///     spelling);
/// 13. `-order_file <path>` when set;
/// 14. `-exported_symbols_list <path>` when set;
/// 15. `-map <path>` when set;
/// 16. `-dependency_info <path>` when set.
///
/// The committed golden `tests/goldens/ld64_argv_v1.txt` pins the order
/// across refactors (A3).
///
/// # Errors
///
/// [`LinkError::LibraryKindUnsupported`] (`HBR-0708`) when the request
/// carries a [`LinkLibrary::FrameworkHidden`] reference: ld64 has no
/// flag for the kind, so it is refused with a fix string instead of
/// being silently dropped.
pub fn build_ld64_argv(tool: &Path, req: &LinkRequest) -> LinkResult<Vec<String>> {
    let mut argv = vec![
        tool.display().to_string(),
        "-o".to_owned(),
        req.output.display().to_string(),
        "-arch".to_owned(),
        req.arch.clone(),
        // The SDK version rides the platform pair; phase 1 pins it to the
        // deployment minimum (§1: macOS arm64 only).
        "-platform_version".to_owned(),
        req.platform.clone(),
        req.min_os.clone(),
        req.min_os.clone(),
    ];
    if let Some(sdk) = &req.sdk_root {
        argv.push("-syslibroot".to_owned());
        argv.push(sdk.display().to_string());
        // The Catalyst iOSSupport overlay (HM-71 A1): SDK-absolute
        // `-F`/`-L` value pairs, directly after the syslib root — the
        // key argv drops the named pairs (SDK identity rides the
        // fingerprint, never the paths).
        if req.platform == "ios-macabi" {
            for (subpath, kind) in crate::platform::IOSSUPPORT_SEARCH_PATHS {
                argv.push(match kind {
                    SearchPathKind::Framework => "-F".to_owned(),
                    SearchPathKind::Library => "-L".to_owned(),
                });
                argv.push(sdk.join(subpath).display().to_string());
            }
        }
    }
    // The Swift runtime search paths (HM-55 link lane): the toolchain's
    // platform Swift runtime directory (the compatibility archives and
    // auto-linked runtime stubs) and the SDK's `usr/lib/swift` (the
    // runtime tbd stubs). Both are out-of-root absolute directories, so
    // they ride `-L` value pairs — dropped from the key argv by the same
    // `-L` drop contract as the Catalyst overlay (toolchain/SDK identity
    // rides the fingerprints). Without them the executable link of a
    // Swift target cannot resolve `swiftCore`/`libSystem` symbols.
    if let Some(subdir) = crate::platform::swift_runtime_subdir(&req.platform)
        && let Some(toolchain) = &req.toolchain_root
    {
        argv.push("-L".to_owned());
        argv.push(
            toolchain
                .join("usr/lib/swift")
                .join(subdir)
                .display()
                .to_string(),
        );
    }
    if let Some(sdk) = &req.sdk_root {
        argv.push("-L".to_owned());
        argv.push(sdk.join("usr/lib/swift").display().to_string());
    }
    if let Some(kind) = req.output_kind.flag() {
        argv.push(kind.to_owned());
    }
    // The loadable-bundle host (element 6.5, HM-70 A2): repo-relative,
    // so the pair stays in the key argv.
    if let Some(loader) = &req.bundle_loader {
        argv.push("-bundle_loader".to_owned());
        argv.push(loader.display().to_string());
    }
    // The requested Info.plist section (element 6.6, HM-70 A4): the
    // canonical `-sectcreate` triplet, repo-relative, only when the
    // request asks for it.
    if let Some(plist) = &req.sectcreate_plist {
        argv.push("-sectcreate".to_owned());
        argv.push("__TEXT".to_owned());
        argv.push("__info_plist".to_owned());
        argv.push(plist.display().to_string());
    }
    argv.extend(req.flags.argv_elements().iter().map(ToString::to_string));
    // The HM-67 per-platform policy flags (element 7.5): derived by the
    // caller's platform_flags consult, content-only, request order.
    argv.extend(req.platform_flags.iter().cloned());
    if let Some(install_name) = &req.install_name {
        argv.push("-install_name".to_owned());
        argv.push(install_name.clone());
    }
    for rpath in &req.rpaths {
        argv.push("-rpath".to_owned());
        argv.push(rpath.clone());
    }
    for path in &req.search_paths {
        if path.kind == SearchPathKind::Library {
            argv.push(format!("-L{}", path.token.as_path().display()));
        }
    }
    for path in &req.search_paths {
        if path.kind == SearchPathKind::Framework {
            argv.push(format!("-F{}", path.token.as_path().display()));
        }
    }
    for input in &req.inputs {
        argv.push(input.token.as_path().display().to_string());
    }
    for library in &req.libraries {
        if let LinkLibrary::FrameworkHidden { name } = library {
            return Err(LinkError::LibraryKindUnsupported {
                kind: LinkLibrary::FrameworkHidden { name: name.clone() }
                    .kind()
                    .to_owned(),
                fix: "ld64 has no flag for hidden frameworks: reference the framework binary \
                      by path as a static-library token, use a -hidden-l dylib reference, or \
                      drive the peregrine backend (HM-27); the kind is refused, never \
                      silently dropped"
                    .to_owned(),
            });
        }
        argv.extend(library.clone().argv());
    }
    if let Some(order_file) = &req.order_file {
        argv.push("-order_file".to_owned());
        argv.push(order_file.as_path().display().to_string());
    }
    if let Some(exports) = &req.exports {
        argv.push("-exported_symbols_list".to_owned());
        argv.push(exports.as_path().display().to_string());
    }
    if let Some(map) = &req.map {
        argv.push("-map".to_owned());
        argv.push(map.display().to_string());
    }
    if let Some(dependency_info) = &req.dependency_info {
        argv.push("-dependency_info".to_owned());
        argv.push(dependency_info.display().to_string());
    }
    Ok(argv)
}

/// The key-side view of an executed argv: drops the value pairs of the
/// named flags (§5.2; the [`KeyRewriter`](hbr_cas::KeyRewriter) rejects
/// out-of-root absolute paths, so `-syslibroot` rides out of the KEY argv
/// and SDK identity is carried by the key's `sdk_fingerprint`).
#[must_use]
pub fn key_argv(argv: &[String], value_flags: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut skip = false;
    for element in argv {
        if skip {
            skip = false;
            continue;
        }
        if value_flags.contains(&element.as_str()) {
            skip = true;
            continue;
        }
        out.push(element.clone());
    }
    out
}

/// Builds the peregrine argv for one request (HM-27): the ld64-shaped
/// body ([`build_ld64_argv`], elements 1-16) followed by the peregrine
/// tail in the documented order, so an unconfigured request renders the
/// exact ld64-shaped argv (the two backends share the request surface):
///
/// 17. `-cache <dir>` when the peregrine cache lane is configured (the
///     HM-27 scope: under `<cache>/pgr-cache`, repo-relative);
/// 18. `-verify` when the strict verifier gate is on (the output is
///     never created when the gate fails);
/// 19. the bare `--time-json` flag when the per-pass wall report is
///     collected (the REAL flag carries no value: the report rides
///     STDOUT as one JSON line, parsed into `link_phase` events,
///     HM-27 A4 — the recorded-truth stamp);
/// 20. `--trace <path>` when the Chrome-trace timeline is collected.
///
/// Every option path is repo-relative (the caller resolves them against
/// the worktree root), so the argv stays root-independent (A3).
///
/// # Errors
///
/// The [`build_ld64_argv`] refusals (an un-synthesizable library kind).
pub fn build_pgr_argv(
    tool: &Path,
    req: &LinkRequest,
    options: &crate::peregrine::PgrLinkOptions,
) -> LinkResult<Vec<String>> {
    let mut argv = build_ld64_argv(tool, req)?;
    if let Some(cache_dir) = &options.cache_dir {
        argv.push("-cache".to_owned());
        argv.push(cache_dir.display().to_string());
    }
    if options.verify_gate {
        argv.push("-verify".to_owned());
    }
    if options.time_json {
        argv.push("--time-json".to_owned());
    }
    if let Some(trace) = &options.trace {
        argv.push("--trace".to_owned());
        argv.push(trace.display().to_string());
    }
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> LinkRequest {
        LinkRequest {
            output_kind: OutputKind::Dylib,
            arch: "arm64".to_owned(),
            inputs: vec![LinkInput {
                token: PathToken::new("build/obj/a.o").expect("valid token"),
                digest: "0".repeat(64),
            }],
            libraries: vec![LinkLibrary::Dylib {
                name: "System".to_owned(),
            }],
            search_paths: Vec::new(),
            sdk_root: Some(PathBuf::from("/fake/sdk")),
            toolchain_root: None,
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            rpaths: Vec::new(),
            install_name: Some("@rpath/liba.dylib".to_owned()),
            exports: None,
            order_file: None,
            map: None,
            dependency_info: None,
            output: PathBuf::from("build/liba.dylib"),
            flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
            platform_flags: Vec::new(),
            mergeable_libraries: false,
            bundle_loader: None,
            sectcreate_plist: None,
        }
    }

    #[test]
    fn argv_is_ld64_shaped_and_deterministic() {
        let req = request();
        let argv = build_ld64_argv(Path::new("/fake/ld"), &req).expect("synthesizes");
        assert_eq!(
            argv,
            vec![
                "/fake/ld",
                "-o",
                "build/liba.dylib",
                "-arch",
                "arm64",
                "-platform_version",
                "macos",
                "13.0",
                "13.0",
                "-syslibroot",
                "/fake/sdk",
                "-L",
                "/fake/sdk/usr/lib/swift",
                "-dylib",
                "-dead_strip",
                "-install_name",
                "@rpath/liba.dylib",
                "build/obj/a.o",
                "-lSystem",
            ],
            "§2/§5.5: ld64-style argv in the canonical order, root-independent"
        );
    }

    #[test]
    fn output_kinds_map_to_their_flags() {
        assert_eq!(OutputKind::Execute.flag(), None);
        assert_eq!(OutputKind::Dylib.flag(), Some("-dylib"));
        assert_eq!(OutputKind::Bundle.flag(), Some("-bundle"));
        assert_eq!(OutputKind::Relocatable.flag(), Some("-r"));
    }

    #[test]
    fn validation_rejects_empty_requests() {
        let mut req = request();
        req.inputs.clear();
        let error = req.validate().expect_err("no inputs");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0701");
        req.inputs = vec![LinkInput {
            token: PathToken::new("a.o").expect("token"),
            digest: "0".repeat(64),
        }];
        req.output = PathBuf::new();
        let error = req.validate().expect_err("empty output");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0701");
    }

    #[test]
    fn unknown_flags_are_refused_and_known_flags_parse_idempotently() {
        let error = LinkFlags::parse(&["-frobnicate".to_owned()]).expect_err("unknown flag");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0702");
        let flags = LinkFlags::parse(&[
            "-dead_strip".to_owned(),
            "-dead_strip".to_owned(),
            "-all_load".to_owned(),
        ])
        .expect("known flags parse");
        assert!(flags.dead_strip() && flags.all_load() && !flags.objc());
        assert_eq!(
            flags.argv_elements(),
            vec!["-dead_strip".to_owned(), "-all_load".to_owned()],
            "the canonical fixed flag order"
        );
        assert!(LinkFlags::empty().is_empty());
    }

    #[test]
    fn every_typed_library_synthesizes_its_real_ld64_form() {
        let cases: [(LinkLibrary, Vec<&str>); 10] = [
            (
                LinkLibrary::DylibWeak {
                    name: "w".to_owned(),
                },
                vec!["-weak-lw"],
            ),
            (
                LinkLibrary::DylibNeeded {
                    name: "n".to_owned(),
                },
                vec!["-needed-ln"],
            ),
            (
                LinkLibrary::DylibHidden {
                    name: "h".to_owned(),
                },
                vec!["-hidden-lh"],
            ),
            (
                LinkLibrary::DylibReexport {
                    name: "r".to_owned(),
                },
                vec!["-reexport-lr"],
            ),
            (
                LinkLibrary::Framework {
                    name: "F".to_owned(),
                },
                vec!["-framework", "F"],
            ),
            (
                LinkLibrary::FrameworkWeak {
                    name: "F".to_owned(),
                },
                vec!["-weak_framework", "F"],
            ),
            (
                LinkLibrary::FrameworkNeeded {
                    name: "F".to_owned(),
                },
                vec!["-needed_framework", "F"],
            ),
            (
                LinkLibrary::FrameworkReexport {
                    name: "F".to_owned(),
                },
                vec!["-reexport_framework", "F"],
            ),
            (
                LinkLibrary::Tbd {
                    token: PathToken::new("stubs/Foo.tbd").expect("token"),
                },
                vec!["stubs/Foo.tbd"],
            ),
            (
                LinkLibrary::Static {
                    token: PathToken::new("vendor/libz.a").expect("token"),
                },
                vec!["vendor/libz.a"],
            ),
        ];
        for (library, expected) in cases {
            assert_eq!(library.clone().argv(), expected, "{}", library.kind());
        }
    }

    #[test]
    fn hidden_frameworks_are_refused_at_argv_time() {
        let mut req = request();
        req.libraries.push(LinkLibrary::FrameworkHidden {
            name: "Secret".to_owned(),
        });
        let error = build_ld64_argv(Path::new("/fake/ld"), &req).expect_err("refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0708");
        assert!(
            !error.diagnostic().remediation().is_empty(),
            "the refusal carries a fix string"
        );
    }

    #[test]
    fn key_argv_drops_the_named_value_pairs() {
        let argv = vec![
            "ld".to_owned(),
            "-o".to_owned(),
            "build/bin/app".to_owned(),
            "-syslibroot".to_owned(),
            "/sdk".to_owned(),
            "-lSystem".to_owned(),
        ];
        assert_eq!(
            key_argv(&argv, &["-syslibroot"]),
            vec!["ld", "-o", "build/bin/app", "-lSystem"],
            "the SDK pair rides out of the key argv"
        );
    }
}
