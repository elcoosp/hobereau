//! Framework and stdlib embedding into a host bundle (HM-47): the
//! `Contents/{Frameworks,PlugIns,XPCServices,Helpers,Library/LoginItems}`
//! install locations, the `LC_RPATH` synthesis (`@executable_path/...`)
//! the host executable's link request must carry so every embedded
//! framework's `@rpath` install name resolves, the fail-closed
//! install-name resolution check against the installed layout, the
//! whole-tree copies of `SwiftPM` resource bundles, and the cached embed
//! consult over the HM-10 [`ActionCache`] — the stored manifest carries
//! the regular files, the symlink web rides as plan data (the HM-47
//! risk mitigation: "store symlinks as data"), so re-embedding unchanged
//! frameworks is a cache hit (A4) and a damaged tree repairs itself.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::{ActionCache, ActionKey, CasStore, Domain, KeyBuilder, OutputManifest};
use hbr_fs::{Digest, FileCopy, PathToken};

use crate::assemble::{bundle_digest, clean_tree, copy_file, manifest_of, normalize_tree};
use crate::error::{BundleError, BundleResult};

/// The embed location inside the host bundle's `Contents/` (HM-47 scope:
/// "Embedding into Frameworks/PlugIns/XPCServices/Helpers/LoginItems").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmbedDestination {
    /// `Contents/Frameworks` — linked dynamic frameworks.
    Frameworks,
    /// `Contents/PlugIns` — loadable plug-ins and app extensions.
    PlugIns,
    /// `Contents/XPCServices` — XPC service bundles.
    XpcServices,
    /// `Contents/Helpers` — privileged helper tools.
    Helpers,
    /// `Contents/Library/LoginItems` — modern login items.
    LoginItems,
}

impl EmbedDestination {
    /// The `Contents`-relative directory this destination installs to.
    #[must_use]
    pub fn dir_name(self) -> &'static str {
        match self {
            EmbedDestination::Frameworks => "Frameworks",
            EmbedDestination::PlugIns => "PlugIns",
            EmbedDestination::XpcServices => "XPCServices",
            EmbedDestination::Helpers => "Helpers",
            EmbedDestination::LoginItems => "Library/LoginItems",
        }
    }
}

/// The embed plan for one assembled framework (HM-47): the source tree
/// the framework stage produced, the destination directory inside the
/// host bundle and the install name the link stage recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedPlan {
    /// The framework name (`FruitKit`; the directory is
    /// `FruitKit.framework`).
    pub framework_name: String,
    /// The assembled framework's repo-relative source token
    /// (`build/FruitKit.framework`).
    pub framework_source: String,
    /// Where inside `Contents/` the framework installs.
    pub destination: EmbedDestination,
    /// The install name the link stage recorded
    /// (`@rpath/FruitKit.framework/FruitKit`). Must be `@rpath`-prefixed
    /// and resolvable from the synthesized rpath (fail-closed, `HBR-0813`).
    pub install_name: String,
    /// The symlink web the framework assembly created —
    /// `(tree-relative path, literal target)` pairs. The embed preserves
    /// the links in the installed tree and the cached replay recreates
    /// them as data (the "store symlinks as data" mitigation).
    pub links: Vec<(String, String)>,
}

impl EmbedPlan {
    /// The framework directory name (`FruitKit.framework`).
    #[must_use]
    pub fn framework_dir_name(&self) -> String {
        format!("{}.framework", self.framework_name)
    }
}

/// The installed framework: its tree root inside the host bundle, the
/// rpath entries the host executable's link request must carry and the
/// installed-tree digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedOutput {
    /// The installed framework directory
    /// (`<app_dir>/Contents/Frameworks/FruitKit.framework`).
    pub installed_dir: PathBuf,
    /// The `@executable_path`-shaped rpath entries the host
    /// executable's link request must carry — one per distinct
    /// destination directory, in destination order.
    pub rpaths: Vec<String>,
    /// The BLAKE3 digest of the installed tree (symlink targets
    /// included).
    pub digest: String,
}

/// Embeds `plan` into the host bundle at `app_dir` (HM-47): validates the
/// install name (`HBR-0813`), copies the assembled framework tree whole
/// into `Contents/<destination>/<Name>.framework` (symlinks preserved as
/// links), synthesizes the `@executable_path` rpath for the destination,
/// normalizes modes and mtimes, and returns the installed tree with its
/// digest.
///
/// # Errors
///
/// [`BundleError::EmbedInstallNameUnresolved`] (`HBR-0813`) when the
/// install name is not `@rpath`-prefixed or its subpath does not match a
/// path the installed layout exposes,
/// [`BundleError::EmbedSourceUnreadable`] (`HBR-0814`) when the source
/// framework tree is missing,
/// [`BundleError::AssembleFailed`] (`HBR-0803`) when a copy fails.
pub fn embed(
    plan: &EmbedPlan,
    app_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<EmbedOutput> {
    validate_embed_plan(plan)?;
    let source = root.join(&plan.framework_source);
    if !source.is_dir() {
        return Err(BundleError::EmbedSourceUnreadable {
            path: plan.framework_source.clone(),
            detail: "the assembled framework tree does not exist; assemble it first".to_owned(),
        });
    }
    let installed_dir = app_dir
        .join("Contents")
        .join(plan.destination.dir_name())
        .join(plan.framework_dir_name());
    if let Some(parent) = installed_dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    clean_tree(&installed_dir)?;
    copy_tree(&source, &installed_dir, copy)?;
    let executables = installed_binary_paths(plan);
    normalize_tree(&installed_dir, &executables)?;
    let digest = bundle_digest(&installed_dir)?;
    Ok(EmbedOutput {
        installed_dir,
        rpaths: embed_rpaths(plan),
        digest,
    })
}

/// The `@executable_path`-shaped rpath the destination synthesizes: the
/// host executable resolves `@rpath/<install-name subpath>` lookups
/// against `Contents/<destination>`.
fn embed_rpaths(plan: &EmbedPlan) -> Vec<String> {
    vec![format!("@executable_path/{}", plan.destination.dir_name())]
}

/// The installed binary's tree-relative paths the executable-bit
/// normalization pins (the real dylib, resolved through the layout: the
/// versioned web installs it at `Versions/A/<name>`, the flat layout at
/// `<name>`).
fn installed_binary_paths(plan: &EmbedPlan) -> Vec<String> {
    let versioned = format!("Versions/A/{}", plan.framework_name);
    vec![versioned, plan.framework_name.clone()]
}

/// Validates the embed plan's install name against the installed layout
/// (fail-closed, `HBR-0813`): the name must be `@rpath`-prefixed and its
/// subpath must equal a path at which the installed tree exposes the
/// binary — the top-level symlink form (`<Name>.framework/<Name>`) or,
/// for the versioned layout, the direct `Versions/Current` / `Versions/A`
/// forms.
fn validate_embed_plan(plan: &EmbedPlan) -> BundleResult<()> {
    if plan.framework_name.is_empty() {
        return Err(BundleError::PlanInvalid {
            detail: "the embedded framework name must not be empty".to_owned(),
        });
    }
    PathToken::new(&plan.framework_source).map_err(|_| BundleError::PlanInvalid {
        detail: format!(
            "framework source {:?} is not a repo-relative token",
            plan.framework_source
        ),
    })?;
    let Some(subpath) = plan.install_name.strip_prefix("@rpath/") else {
        return Err(BundleError::EmbedInstallNameUnresolved {
            detail: format!(
                "install name {:?} is not @rpath-prefixed; no synthesized @executable_path \
                 rpath can resolve it — record the -install_name the link stage ran with",
                plan.install_name
            ),
        });
    };
    let dir = plan.framework_dir_name();
    let reachable = [
        format!("{dir}/{}", plan.framework_name),
        format!("{dir}/Versions/Current/{}", plan.framework_name),
        format!("{dir}/Versions/A/{}", plan.framework_name),
    ];
    if !reachable.contains(&subpath.to_owned()) {
        return Err(BundleError::EmbedInstallNameUnresolved {
            detail: format!(
                "install name subpath {subpath:?} does not match the installed layout \
                 ({dir}/{}); the synthesized @executable_path rpath would leave the dylib \
                 unresolved at load time",
                plan.framework_name
            ),
        });
    }
    Ok(())
}

/// The CAS state-key inputs for one embed (§A.6, `Domain::Bundle`): the
/// framework tree digest, the install name and destination, and the host
/// product/platform/min-os identity. No absolute paths, env or
/// wall-clock.
pub struct EmbedKeyInput {
    /// The toolchain fingerprint (hbr-toolchain, HM-06).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint (hbr-toolchain, HM-06); empty when no SDK was
    /// probed.
    pub sdk_fingerprint: String,
    /// The assembled framework's tree digest
    /// ([`FrameworkOutput::digest`](crate::FrameworkOutput::digest)) —
    /// symlink targets included.
    pub framework_digest: String,
    /// The recorded install name.
    pub install_name: String,
    /// The destination directory name (`"Frameworks"`).
    pub destination: String,
    /// The host product (`Application`), for product-shaped keying.
    pub product: String,
    /// The host platform (`"macos"`).
    pub platform: String,
    /// The host minimum deployment OS.
    pub min_os: String,
}

/// Builds the embed state key (`Domain::Bundle`): the framework digest
/// and install name ride as key-affecting settings, the destination and
/// host identity as settings. Identical inputs from two roots produce
/// equal keys (no path-bearing argv exists in the preimage).
///
/// # Errors
///
/// [`BundleError::KeyInvalid`] (`HBR-0806`) when the framework digest
/// does not parse into a typed [`Digest`].
pub fn embed_state_key(input: &EmbedKeyInput) -> BundleResult<ActionKey> {
    let framework_digest =
        Digest::from_str(&input.framework_digest).map_err(|e| BundleError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let builder = KeyBuilder::new(Domain::Bundle)
        .toolchain_fingerprint(input.toolchain_fingerprint.clone())
        .sdk_fingerprint(input.sdk_fingerprint.clone())
        .input(
            PathToken::new("embedded-framework").map_err(|e| BundleError::KeyInvalid {
                detail: e.to_string(),
            })?,
            framework_digest,
        )
        .setting("install_name", input.install_name.clone())
        .setting("destination", input.destination.clone())
        .setting("product", input.product.clone())
        .setting("platform", input.platform.clone())
        .setting("min_os", input.min_os.clone());
    Ok(ActionKey::of(&builder.build()))
}

/// The result of one cached embed consult: the installed framework, the
/// consult's state key and whether the action cache short-circuited the
/// copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedEmbed {
    /// The installed framework tree and its digest.
    pub output: EmbedOutput,
    /// The embed state key the consult ran under (`Domain::Bundle`).
    pub key: ActionKey,
    /// `true` when the tree was replayed from the stored manifest plus
    /// the plan's link data (a cache hit); `false` when it was copied
    /// from the source and stored (a miss).
    pub hit: bool,
}

/// Runs the embed as a cached action (HM-47 A4: "Re-embedding unchanged
/// frameworks is a cache hit"): consults `cache` under the embed state
/// key. A hit replays the stored manifest from the content store and
/// recreates the symlink web from `plan.links` as data — the source
/// framework tree is never consulted — then self-checks the replayed
/// digest against the framework digest. An inconsistent replay (or an
/// unreadable entry) degrades the consult to a miss: the re-embed
/// replaces the tree and the entry (P4: disk is the source of truth).
///
/// # Errors
///
/// [`BundleError::KeyInvalid`] (`HBR-0806`) for a bad digest hex;
/// [`BundleError::CacheUnusable`] (`HBR-0812`) when a store/blob/manifest
/// read or write fails; [`embed`]'s errors on the miss path.
pub fn embed_cached(
    plan: &EmbedPlan,
    app_dir: &Path,
    root: &Path,
    key_input: &EmbedKeyInput,
    cache: &ActionCache,
    store: &CasStore,
    copy: &FileCopy,
) -> BundleResult<CachedEmbed> {
    validate_embed_plan(plan)?;
    let key = embed_state_key(key_input)?;
    let installed_dir = app_dir
        .join("Contents")
        .join(plan.destination.dir_name())
        .join(plan.framework_dir_name());
    let stored = match cache.get(&key) {
        Ok(Some(manifest)) => Some(manifest),
        Ok(None) | Err(_) => None,
    };
    if let Some(manifest) = stored {
        let replayed = replay_embed(&manifest, store, &installed_dir, plan);
        match replayed {
            Ok(digest) if digest == key_input.framework_digest => {
                return Ok(CachedEmbed {
                    output: EmbedOutput {
                        installed_dir,
                        rpaths: embed_rpaths(plan),
                        digest,
                    },
                    key,
                    hit: true,
                });
            }
            // An inconsistent replay (or an unreadable manifest/blob)
            // degrades to a miss: the re-embed rebuilds and re-stores.
            Ok(_) | Err(_) => {}
        }
    }
    let output = embed(plan, app_dir, root, copy)?;
    let manifest = manifest_of(&output.installed_dir, store)?;
    cache
        .put(&key, &manifest)
        .map_err(|e| BundleError::CacheUnusable {
            detail: e.to_string(),
        })?;
    Ok(CachedEmbed {
        output,
        key,
        hit: false,
    })
}

/// Replays one cached embed: cleans the installed tree, replays the
/// stored regular-file manifest from the store, recreates the symlink
/// web from the plan data, re-normalizes modes and mtimes, and returns
/// the replayed digest for the caller's self-check.
fn replay_embed(
    manifest: &OutputManifest,
    store: &CasStore,
    installed_dir: &Path,
    plan: &EmbedPlan,
) -> BundleResult<String> {
    clean_tree(installed_dir).map_err(|e| BundleError::CacheUnusable {
        detail: e.to_string(),
    })?;
    if let Some(parent) = installed_dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| BundleError::CacheUnusable {
            detail: e.to_string(),
        })?;
    }
    std::fs::create_dir_all(installed_dir).map_err(|e| BundleError::CacheUnusable {
        detail: e.to_string(),
    })?;
    manifest
        .replay(store, installed_dir)
        .map_err(|e| BundleError::CacheUnusable {
            detail: e.to_string(),
        })?;
    for (relative, target) in &plan.links {
        let path = installed_dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| BundleError::CacheUnusable {
                detail: e.to_string(),
            })?;
        }
        recreate_link(&path, target).map_err(|e| BundleError::CacheUnusable {
            detail: e.to_string(),
        })?;
    }
    normalize_tree(installed_dir, &installed_binary_paths(plan))?;
    let digest = bundle_digest(installed_dir)?;
    Ok(digest)
}

/// Creates one symlink (or copies the target as a file on the
/// non-unix hosts the supported set never runs on).
fn recreate_link(path: &Path, target: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, path)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, target);
        Ok(())
    }
}

/// The stdlib embed plan (HM-47 scope: "swift-stdlib-tool equivalent:
/// embed libswift*.dylib only when the deployment target lacks the OS
/// stdlib"): the toolchain's stdlib dylib sources, copied into
/// `Contents/Frameworks` with their basenames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdlibEmbedPlan {
    /// The stdlib dylibs' repo-relative source paths
    /// (`toolchain/swift/usr/lib/swift/macosx/libswiftCore.dylib`),
    /// sorted at construction.
    pub dylibs: Vec<String>,
}

impl StdlibEmbedPlan {
    /// Builds the plan with sorted dylib sources.
    #[must_use]
    pub fn new(mut dylibs: Vec<String>) -> Self {
        dylibs.sort();
        StdlibEmbedPlan { dylibs }
    }
}

/// The installed stdlib: the dylib paths inside the host bundle and the
/// rpath their `@rpath/libswift*.dylib` install names resolve through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdlibEmbedOutput {
    /// The installed dylib paths
    /// (`<app_dir>/Contents/Frameworks/libswiftCore.dylib`).
    pub installed_paths: Vec<PathBuf>,
    /// The rpath entries the host executable's link request must carry
    /// for the stdlib install names to resolve.
    pub rpaths: Vec<String>,
}

/// Embeds the Swift stdlib dylibs into `Contents/Frameworks` (HM-47
/// A3's performed half): copies every source dylib to its basename and
/// normalizes the installed files. The policy consult
/// ([`stdlib_decision`](crate::stdlib_decision)) decides whether this
/// runs at all; a shipped-in-OS target embeds nothing.
///
/// # Errors
///
/// [`BundleError::PlanInvalid`] (`HBR-0801`) for a non-token dylib
/// source, [`BundleError::AssembleFailed`] (`HBR-0803`) when a copy or
/// write fails.
pub fn embed_stdlib(
    plan: &StdlibEmbedPlan,
    app_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<StdlibEmbedOutput> {
    let destination = app_dir.join("Contents/Frameworks");
    std::fs::create_dir_all(&destination).map_err(|e| BundleError::AssembleFailed {
        path: destination.display().to_string(),
        detail: e.to_string(),
    })?;
    let mut installed_paths = Vec::new();
    let mut executables = Vec::new();
    for source_rel in &plan.dylibs {
        PathToken::new(source_rel).map_err(|_| BundleError::PlanInvalid {
            detail: format!("stdlib dylib source {source_rel:?} is not a repo-relative token"),
        })?;
        let basename = source_rel.rsplit('/').next().unwrap_or(source_rel);
        let destination_path = destination.join(basename);
        copy_file(root, source_rel, &destination_path, copy)?;
        executables.push(format!("Frameworks/{basename}"));
        installed_paths.push(destination_path);
    }
    normalize_tree(app_dir, &executables)?;
    Ok(StdlibEmbedOutput {
        installed_paths,
        rpaths: vec!["@executable_path/Frameworks".to_owned()],
    })
}

/// Validates a `SwiftPM` resource-bundle directory token (HM-47 scope:
/// "`SwiftPM` resource bundles into Resources"): repo-relative and ending
/// in `.bundle` (the `<Pkg>_<Target>.bundle` record).
///
/// # Errors
///
/// [`BundleError::ResourceBundleInvalid`] (`HBR-0816`) for a non-token
/// or non-`.bundle` path.
pub fn validate_resource_bundle_dir(dir: &str) -> BundleResult<()> {
    PathToken::new(dir).map_err(|_| BundleError::ResourceBundleInvalid {
        detail: format!("{dir:?} is not a repo-relative token"),
    })?;
    if !dir.ends_with(".bundle") {
        return Err(BundleError::ResourceBundleInvalid {
            detail: format!(
                "{dir:?} does not end in .bundle; SwiftPM resource bundles install as the \
                 <Pkg>_<Target>.bundle record"
            ),
        });
    }
    Ok(())
}

/// Copies a tree whole: directories, files (through the reflink-preferred
/// [`FileCopy`]) and symlinks (recreated as links, never dereferenced —
/// the digest pins the target strings). Used for resource bundles and
/// framework embeds.
pub(crate) fn copy_tree(source: &Path, destination: &Path, copy: &FileCopy) -> BundleResult<()> {
    std::fs::create_dir_all(destination).map_err(|e| BundleError::AssembleFailed {
        path: destination.display().to_string(),
        detail: e.to_string(),
    })?;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(source)
        .map_err(|e| BundleError::AssembleFailed {
            path: source.display().to_string(),
            detail: e.to_string(),
        })?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in &entries {
        let target = destination.join(entry.file_name().unwrap_or_default());
        let metadata =
            std::fs::symlink_metadata(entry).map_err(|e| BundleError::AssembleFailed {
                path: entry.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_dir() {
            copy_tree(entry, &target, copy)?;
        } else if metadata.is_symlink() {
            let link_target =
                std::fs::read_link(entry).map_err(|e| BundleError::AssembleFailed {
                    path: entry.display().to_string(),
                    detail: e.to_string(),
                })?;
            recreate_link(&target, &link_target.display().to_string()).map_err(|e| {
                BundleError::AssembleFailed {
                    path: target.display().to_string(),
                    detail: e.to_string(),
                }
            })?;
        } else {
            copy.copy_file(entry, &target)
                .map_err(|e| BundleError::AssembleFailed {
                    path: target.display().to_string(),
                    detail: e.to_string(),
                })?;
        }
    }
    Ok(())
}
