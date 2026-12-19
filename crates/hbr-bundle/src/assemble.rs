//! Deterministic bundle assembly, the mode-and-symlink-aware sorted-walk
//! bundle state digest and the CAS `bundle`-domain state key (HM-29, §A.6).
//! Assembly is pure file orchestration: the executable and every resource
//! ride the hbr-fs materialization seam (in-process reflink, no subprocess
//! since HM-05), the Info.plist and `PkgInfo` serialize canonically, and no
//! tool is ever invoked — so a resource-only edit re-assembles the bundle
//! without re-linking (A3).
//!
//! Every file and directory in the assembled tree carries a normalized
//! mode (executable `0755`, all other files `0644`, directories `0755`)
//! and the fixed bundle clock ([`fixed_mtime`], HM-29 scope: "reflink
//! resource copies with normalized modes and fixed mtimes", A4) — never a
//! mode or timestamp inherited from a source file or the host clock.
//!
//! The bundle is a cached action (HM-29 scope): [`assemble_cached`]
//! consults the HM-10 [`ActionCache`] under the bundle state key — a miss
//! assembles and stores the output manifest, a hit replays the stored
//! manifest from the content store and re-normalizes the tree, so a damaged
//! or missing tree is repaired without re-running the pipeline.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use hbr_cas::{
    ActionCache, ActionKey, CasStore, Domain, KeyBuilder, ManifestEntry, OutputManifest,
};
use hbr_fs::{Digest, FileCopy, PathToken, walk_sorted, write_atomic};

use crate::error::{BundleError, BundleResult};
use crate::plan::BundlePlan;
use crate::platform::BundleLayout;

/// The assembled bundle: its `Contents` tree root and the state digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleOutput {
    /// The bundle directory (`<root>/build/HelloApp.app`).
    pub app_dir: PathBuf,
    /// The BLAKE3 bundle-tree digest over the sorted walk (A1).
    pub digest: String,
}

/// The result of one cached-action consult: the assembled (or replayed)
/// bundle, the consult's state key and whether the action cache short-
/// circuited the assembly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedBundle {
    /// The bundle tree and its digest.
    pub output: BundleOutput,
    /// The bundle state key the consult ran under (`Domain::Bundle`).
    pub key: ActionKey,
    /// `true` when the tree was replayed from the stored manifest (a cache
    /// hit); `false` when it was assembled and stored (a miss).
    pub hit: bool,
}

/// The fixed bundle clock, as seconds since the unix epoch: every file and
/// directory mtime in an assembled bundle is pinned here (A4). The value is
/// `2000-01-01T00:00:00Z` — a documented constant, never the host clock
/// (HM-29 risk table: "derived from the fingerprinted probe, never from the
/// host clock" applies to the identity keys; the same honesty governs the
/// clock).
pub const BUNDLE_MTIME_UNIX: i64 = 946_684_800;

/// The fixed bundle clock as a [`SystemTime`].
#[must_use]
pub fn fixed_mtime() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(BUNDLE_MTIME_UNIX.max(0).cast_unsigned())
}

/// The digest preimage separator: a domain-separated, canonical encoding
/// of one tree entry (`hbr:bundle:v1`).
const DIGEST_DOMAIN: &str = "hbr:bundle:v1";

/// The mode a bundle executable carries (A4).
const EXECUTABLE_MODE: u32 = 0o755;
/// The mode every non-executable bundle file carries (A4).
const FILE_MODE: u32 = 0o644;
/// The mode every bundle directory carries (A4).
const DIR_MODE: u32 = 0o755;

/// Assembles `plan` under `root` (HM-29): rebuilds
/// `<root>/build/<Name>.app` from scratch (idempotent: stale outputs
/// cannot leak into the digest), copies the executable to its
/// layout-dependent destination — `Contents/MacOS/<Name>` in the macOS
/// tree, `<Name>` at the bundle root in the iOS-family flat layout
/// (HM-67 A4) — and every resource to the layout's resources directory
/// via the reflink-preferred [`FileCopy`], writes the canonical Info.plist
/// and the `PkgInfo` product signature atomically, installs the
/// back-deployment dylibs into the frameworks directory and any watch
/// companion at `Watch/<companion.app>` (HM-67), normalizes every mode
/// and mtime (A4), and returns the tree digest (A1).
///
/// # Errors
///
/// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`) when required keys
/// are absent, [`BundleError::PlanInvalid`] (`HBR-0801`) for bad paths,
/// [`BundleError::ProductNotBundle`] (`HBR-0804`) for non-bundle products,
/// [`BundleError::AssembleFailed`] (`HBR-0803`) when a copy or write
/// fails, [`BundleError::TreeUnreadable`] (`HBR-0805`) when the assembled
/// tree cannot be re-read for digesting.
pub fn assemble(plan: &BundlePlan, root: &Path, copy: &FileCopy) -> BundleResult<BundleOutput> {
    // The build-dir consult (HM-71 A2): the multi-platform planner's
    // per-platform dir (`build/<platform>`) when one rides the plan, the
    // phase-1 `build/` parent otherwise.
    let build_dir = plan.build_dir.as_deref().unwrap_or("build");
    let app_dir = root.join(build_dir).join(plan.app_dir_name());
    assemble_at(plan, &app_dir, root, copy)?;
    let digest = bundle_digest(&app_dir)?;
    Ok(BundleOutput { app_dir, digest })
}

/// The layout-shared assembly core: builds the full bundle tree at
/// `app_dir` (already the final bundle directory, not the `build/`
/// parent) and normalizes it. Shared by [`assemble`] and the companion
/// recursion (HM-67).
fn assemble_at(
    plan: &BundlePlan,
    app_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    plan.validate()?;
    clean_tree(app_dir)?;
    // The bundle root itself (flat layout has no mandatory subdirs).
    std::fs::create_dir_all(app_dir).map_err(|e| BundleError::AssembleFailed {
        path: app_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    match plan.layout {
        BundleLayout::ContentsTree => create_contents_dirs(app_dir)?,
        // Flat (HM-67 A4): nothing is mandatory at the bundle root — the
        // resources, frameworks, embeds and companion directories are
        // created on demand by their installers.
        BundleLayout::Flat => {}
    }
    let (resources_dir, plist_relative, exe_relative) = match plan.layout {
        BundleLayout::ContentsTree => (
            "Contents/Resources",
            "Contents/Info.plist",
            format!("Contents/MacOS/{}", plan.name),
        ),
        // Flat (HM-67 A4): the executable, plist, PkgInfo and resources
        // sit at the bundle root; no Contents anywhere.
        BundleLayout::Flat => ("", "Info.plist", plan.name.clone()),
    };

    let exe_destination = app_dir.join(&exe_relative);
    copy_file(root, &plan.executable_source, &exe_destination, copy)?;

    // Resources sort at plan construction; the copy order is the sorted
    // order, so assembly is byte-deterministic (A1).
    for resource in &plan.resources {
        let destination = if resources_dir.is_empty() {
            app_dir.join(resource)
        } else {
            app_dir.join(resources_dir).join(resource)
        };
        let parent = destination
            .parent()
            .ok_or_else(|| BundleError::PlanInvalid {
                detail: format!("resource {resource:?} has no parent directory"),
            })?;
        std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
        copy_file(root, resource, &destination, copy)?;
    }

    // SwiftPM resource bundles (HM-47) install whole into the resources
    // directory (never flattened).
    for bundle in &plan.resource_bundles {
        let source = root.join(bundle);
        let basename = bundle.rsplit('/').next().unwrap_or(bundle);
        let destination = if resources_dir.is_empty() {
            app_dir.join(basename)
        } else {
            app_dir.join(resources_dir).join(basename)
        };
        let parent = destination
            .parent()
            .ok_or_else(|| BundleError::PlanInvalid {
                detail: format!("resource bundle {bundle:?} has no parent directory"),
            })?;
        std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
        crate::embed::copy_tree(&source, &destination, copy)?;
    }

    // Back-deployment Swift libraries (HM-67) install by basename into
    // the layout's frameworks directory; the directory is created only
    // when something installs into it.
    if !plan.backdeploy_dylibs.is_empty() {
        let frameworks = app_dir.join(frameworks_dir(plan));
        std::fs::create_dir_all(&frameworks).map_err(|e| BundleError::AssembleFailed {
            path: frameworks.display().to_string(),
            detail: e.to_string(),
        })?;
        for dylib in &plan.backdeploy_dylibs {
            let basename = dylib.rsplit('/').next().unwrap_or(dylib);
            let destination = frameworks.join(basename);
            copy_file(root, dylib, &destination, copy)?;
        }
    }
    // The watchOS companion (HM-67) assembles whole at `Watch/<c>.app` —
    // a flat watchOS bundle inside the flat iOS bundle.
    if let Some(companion) = &plan.companion {
        assemble_companion(&plan.platform, companion, app_dir, root, copy)?;
    }

    // The embedded bundles (HM-68) assemble whole at their documented
    // install paths.
    assemble_embeds(plan, app_dir, root, copy)?;

    let plist_path = app_dir.join(plist_relative);
    write_atomic(&plist_path, plan.info_plist.to_xml()?.as_bytes()).map_err(|e| {
        BundleError::AssembleFailed {
            path: plist_path.display().to_string(),
            detail: e.to_string(),
        }
    })?;

    let pkg_info_path = app_dir.join(match plan.layout {
        BundleLayout::ContentsTree => "Contents/PkgInfo",
        BundleLayout::Flat => "PkgInfo",
    });
    write_atomic(&pkg_info_path, plan.pkg_info().as_bytes()).map_err(|e| {
        BundleError::AssembleFailed {
            path: pkg_info_path.display().to_string(),
            detail: e.to_string(),
        }
    })?;

    normalize_tree(app_dir, &plan.executable_tokens())?;
    Ok(())
}

/// The bundle-relative frameworks directory for one plan's layout
/// (`"Contents/Frameworks"` in the tree, `"Frameworks"` flat).
fn frameworks_dir(plan: &BundlePlan) -> &'static str {
    match plan.layout {
        BundleLayout::ContentsTree => "Contents/Frameworks",
        BundleLayout::Flat => "Frameworks",
    }
}

/// The bundle-relative embed root for one plan's layout (`"PlugIns"` and
/// `"XPCServices"`: `Contents/`-prefixed in the tree, root-position flat;
/// HM-68).
fn embeds_root(plan: &BundlePlan, dir: &str) -> String {
    match plan.layout {
        BundleLayout::ContentsTree => format!("Contents/{dir}"),
        BundleLayout::Flat => dir.to_owned(),
    }
}

/// Installs the embedded bundles (HM-68): the `.appex` extensions under
/// the layout's `PlugIns` directory, the App Clip at `AppClips/<clip>.app`
/// and the XPC services as `<name>.xpc` under the layout's `XPCServices`
/// directory — each a full recursive [`assemble_at`], so an embed carries
/// its own normalized plist, `PkgInfo` and modes.
fn assemble_embeds(
    plan: &BundlePlan,
    app_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    if !plan.extensions.is_empty() {
        let plugins = app_dir.join(embeds_root(plan, "PlugIns"));
        std::fs::create_dir_all(&plugins).map_err(|e| BundleError::AssembleFailed {
            path: plugins.display().to_string(),
            detail: e.to_string(),
        })?;
        for extension in &plan.extensions {
            assemble_at(
                extension,
                &plugins.join(extension.app_dir_name()),
                root,
                copy,
            )?;
        }
    }
    if let Some(clip) = &plan.app_clip {
        let clips = app_dir.join("AppClips");
        std::fs::create_dir_all(&clips).map_err(|e| BundleError::AssembleFailed {
            path: clips.display().to_string(),
            detail: e.to_string(),
        })?;
        assemble_at(clip, &clips.join(clip.app_dir_name()), root, copy)?;
    }
    if !plan.xpc_services.is_empty() {
        let services = app_dir.join(embeds_root(plan, "XPCServices"));
        std::fs::create_dir_all(&services).map_err(|e| BundleError::AssembleFailed {
            path: services.display().to_string(),
            detail: e.to_string(),
        })?;
        for service in &plan.xpc_services {
            assemble_at(
                service,
                &services.join(format!("{}.xpc", service.name)),
                root,
                copy,
            )?;
        }
    }
    Ok(())
}

/// The watchOS companion install (HM-67): assembles the companion whole
/// at `Watch/<c>.app` — a flat watchOS bundle inside the flat iOS bundle.
fn assemble_companion(
    host_platform: &str,
    companion: &BundlePlan,
    app_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    let dir = crate::platform::companion_install_dir(host_platform)
        .expect("with_companion validates the iOS host");
    let companion_dir = app_dir.join(dir);
    std::fs::create_dir_all(&companion_dir).map_err(|e| BundleError::AssembleFailed {
        path: companion_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    assemble_at(
        companion,
        &companion_dir.join(companion.app_dir_name()),
        root,
        copy,
    )
}

/// The bundle-tree digest (A1: "Identical inputs produce an identical
/// bundle-tree digest (sorted walk, canonical plist serialization)", over
/// "sorted entries with mode and symlink targets" — the HM-29 scope): a
/// BLAKE3 fold over the sorted walk of the tree, one
/// `hbr:bundle:v1\n<token>\n<mode>\n<record>\n` block per file entry. The
/// mode is the entry's permission bits; the record is `file:<content
/// digest>` for a regular file and `symlink:<target>` for a link — hashed
/// by its target string, never by the bytes behind it. Two identical trees
/// — at any root, at any wall-clock time — hash identically; any byte,
/// mode or link-target change in any entry changes the digest.
///
/// Directory entries carry no record: their layout is implied by the sorted
/// tokens, their modes and mtimes are normalized at assembly (A4).
///
/// # Errors
///
/// [`BundleError::TreeUnreadable`] (`HBR-0805`) when the walk or an entry
/// read fails.
pub fn bundle_digest(app_dir: &Path) -> BundleResult<String> {
    let tokens = walk_sorted(app_dir).map_err(|e| BundleError::TreeUnreadable {
        path: app_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    let mut hasher = blake3::Hasher::new();
    for token in &tokens {
        let path = app_dir.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_dir() {
            continue;
        }
        let mode = entry_mode(&metadata);
        let record = if metadata.is_symlink() {
            let target = std::fs::read_link(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
            format!("symlink:{}", target.display())
        } else {
            let bytes = std::fs::read(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
            format!("file:{}", blake3::hash(&bytes).to_hex())
        };
        hasher.update(DIGEST_DOMAIN.as_bytes());
        hasher.update(b"\n");
        hasher.update(token.as_str().as_bytes());
        hasher.update(b"\n");
        hasher.update(format!("{mode:o}").as_bytes());
        hasher.update(b"\n");
        hasher.update(record.as_bytes());
        hasher.update(b"\n");
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// The CAS state-key inputs for one bundle (§A.6, `Domain::Bundle`): the
/// linked executable, the sorted resource digests, the `SwiftPM` resource
/// bundle digests (HM-47) and the Info.plist digest ride as
/// inputs/settings; there is deliberately no field for absolute paths,
/// env, wall-clock or identity.
pub struct BundleKeyInput {
    /// The toolchain fingerprint (hbr-toolchain, HM-06).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint (hbr-toolchain, HM-06); empty when no SDK was
    /// probed.
    pub sdk_fingerprint: String,
    /// The linked executable: `(PathToken, content digest hex)`.
    pub executable: (PathToken, String),
    /// The resources: sorted `(PathToken, content digest hex)` pairs.
    pub resources: BTreeMap<PathToken, String>,
    /// The `SwiftPM` resource bundles (HM-47): sorted `(PathToken, tree
    /// digest hex)` pairs — the whole-directory digests (symlink targets
    /// included).
    pub resource_bundles: BTreeMap<PathToken, String>,
    /// The BLAKE3 digest of the canonical Info.plist
    /// ([`InfoPlist::digest_hex`](crate::InfoPlist::digest_hex)).
    pub info_plist_digest: String,
    /// The product name (`Application`), for product-shaped keying.
    pub product: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The watchOS companion's key inputs (HM-67): a companion edit (its
    /// executable, resources or plist) must invalidate the outer bundle
    /// key — the companion rides the outer cached action, so its
    /// key-affecting digests ride the outer preimage. `None` for bundles
    /// without a companion.
    pub companion: Option<CompanionKeyInput>,
    /// The embedded bundles' key inputs (HM-68): the extensions, the App
    /// Clip and the XPC services ride the outer cached action, so every
    /// embed's key-affecting digests ride the outer preimage (a widget
    /// edit invalidates the app's bundle key).
    pub embeds: Vec<EmbeddedKeyInput>,
}

/// The key inputs of one embedded bundle (HM-68): the digests that must
/// invalidate the outer bundle state key when the embed changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedKeyInput {
    /// The embed slot token (`plugin:HelloWidget`, `app_clip:HelloClip`,
    /// `xpc:HelloService`) — disambiguates multiple embeds in the key
    /// settings.
    pub slot: String,
    /// The embed's linked executable: `(PathToken, content digest hex)` —
    /// the token is the embed's tree-relative position
    /// (`PlugIns/HelloWidget.appex/HelloWidget`).
    pub executable: (PathToken, String),
    /// The embed's resources: sorted `(PathToken, content digest hex)`
    /// pairs (embed tree-relative).
    pub resources: BTreeMap<PathToken, String>,
    /// The BLAKE3 digest of the embed's canonical Info.plist.
    pub info_plist_digest: String,
    /// The embed's product name (for product-shaped keying).
    pub product: String,
    /// The embed's canonical platform name (`"ios"`).
    pub platform: String,
}

/// The key inputs of one embedded watchOS companion (HM-67): the digests
/// that must invalidate the outer bundle state key when the companion
/// changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanionKeyInput {
    /// The companion's linked executable: `(PathToken, content digest
    /// hex)` — the token is the companion tree-relative position
    /// (`Watch/WatchApp/WatchApp`).
    pub executable: (PathToken, String),
    /// The companion's resources: sorted `(PathToken, content digest hex)`
    /// pairs (companion tree-relative).
    pub resources: BTreeMap<PathToken, String>,
    /// The BLAKE3 digest of the companion's canonical Info.plist.
    pub info_plist_digest: String,
    /// The companion's product name (for product-shaped keying; a
    /// companion is always an `Application`).
    pub product: String,
    /// The companion's canonical platform name (`"watchos"`).
    pub platform: String,
}

/// Builds the bundle state key (`hbr:v1:bundle:<blake3-hex>`, A.6): the
/// HM-09 TLV preimage with an empty argv (no tool runs), the executable and
/// resources as sorted typed input digests and the key-affecting settings
/// (`product`, `platform`, `min_os`, `info_plist`). Identical inputs from
/// two roots produce equal keys (HM-09 A2) — no root is needed because the
/// bundle preimage has no path-bearing argv to rewrite.
///
/// # Errors
///
/// [`BundleError::KeyInvalid`] (`HBR-0806`) when a digest hex does not
/// parse into a typed [`Digest`].
pub fn state_key(input: &BundleKeyInput) -> BundleResult<ActionKey> {
    let digest_of = |hex: &String| {
        Digest::from_str(hex).map_err(|e| BundleError::KeyInvalid {
            detail: e.to_string(),
        })
    };
    let mut resources = BTreeMap::new();
    for (token, hex) in &input.resources {
        resources.insert(token.clone(), digest_of(hex)?);
    }
    resources.insert(input.executable.0.clone(), digest_of(&input.executable.1)?);
    let mut builder = KeyBuilder::new(Domain::Bundle)
        .toolchain_fingerprint(input.toolchain_fingerprint.clone())
        .sdk_fingerprint(input.sdk_fingerprint.clone());
    for (token, digest) in resources {
        builder = builder.input(token, digest);
    }
    for (token, hex) in &input.resource_bundles {
        builder = builder.input(token.clone(), digest_of(hex)?);
    }
    if let Some(companion) = &input.companion {
        builder = builder.input(
            companion.executable.0.clone(),
            digest_of(&companion.executable.1)?,
        );
        for (token, hex) in &companion.resources {
            builder = builder.input(token.clone(), digest_of(hex)?);
        }
        builder = builder
            .setting("companion_product", companion.product.clone())
            .setting("companion_platform", companion.platform.clone())
            .setting("companion_plist", companion.info_plist_digest.clone());
    }
    // The embedded bundles (HM-68) ride the outer key: one typed input
    // per embed executable/resource and one setting per embed digest, so
    // an embed edit moves exactly the host's bundle key.
    for embed in &input.embeds {
        builder = builder.input(embed.executable.0.clone(), digest_of(&embed.executable.1)?);
        for (token, hex) in &embed.resources {
            builder = builder.input(token.clone(), digest_of(hex)?);
        }
        builder = builder
            .setting(
                format!("embed:{}:product", embed.slot),
                embed.product.clone(),
            )
            .setting(
                format!("embed:{}:platform", embed.slot),
                embed.platform.clone(),
            )
            .setting(
                format!("embed:{}:plist", embed.slot),
                embed.info_plist_digest.clone(),
            );
    }
    builder = builder
        .setting("product", input.product.clone())
        .setting("platform", input.platform.clone())
        .setting("min_os", input.min_os.clone())
        .setting("info_plist", input.info_plist_digest.clone());
    Ok(ActionKey::of(&builder.build()))
}

/// Runs the bundle as a cached action (HM-29 scope: "bundle is a cached
/// action"): consults `cache` under the bundle state key built from
/// `key_input`. A miss assembles ([`assemble`]), stores every tree file as
/// a CAS content blob and the [`OutputManifest`] under the key. A hit
/// replays the stored manifest through the store, re-normalizes the modes
/// and the fixed clock (A4), and re-digests the replayed tree. An unreadable
/// stored manifest degrades the consult to a miss — the re-assembly replaces
/// the entry (P4: disk is the source of truth; every doubt re-validates).
///
/// Trees containing symlink entries are assembled but never stored: the
/// manifest schema (HM-10, append-only) carries regular files only, and
/// replaying a link as a file would change the tree the digest pins. The
/// consult therefore misses every time for such a tree, honestly.
///
/// # Errors
///
/// [`BundleError::KeyInvalid`] (`HBR-0806`) for a bad digest hex;
/// [`BundleError::CacheUnusable`] (`HBR-0812`) when a store/blob/manifest
/// read or write fails; [`assemble`]'s errors on the miss path.
pub fn assemble_cached(
    plan: &BundlePlan,
    root: &Path,
    copy: &FileCopy,
    key_input: &BundleKeyInput,
    cache: &ActionCache,
    store: &CasStore,
) -> BundleResult<CachedBundle> {
    let key = state_key(key_input)?;
    let app_dir = root.join("build").join(plan.app_dir_name());
    let stored = match cache.get(&key) {
        Ok(Some(manifest)) => Some(manifest),
        // A missing manifest is a miss (the HM-10 A1 convention); an
        // unreadable one degrades to a miss and is replaced by the
        // re-assembly's put.
        Ok(None) | Err(_) => None,
    };
    if let Some(manifest) = stored {
        clean_tree(&app_dir)?;
        manifest
            .replay(store, &app_dir)
            .map_err(|e| BundleError::CacheUnusable {
                detail: e.to_string(),
            })?;
        normalize_tree(&app_dir, &plan.executable_tokens())?;
        let digest = bundle_digest(&app_dir)?;
        return Ok(CachedBundle {
            output: BundleOutput { app_dir, digest },
            key,
            hit: true,
        });
    }
    let output = assemble(plan, root, copy)?;
    if !tree_has_symlinks(&output.app_dir)? {
        let manifest = manifest_of(&output.app_dir, store)?;
        cache
            .put(&key, &manifest)
            .map_err(|e| BundleError::CacheUnusable {
                detail: e.to_string(),
            })?;
    }
    Ok(CachedBundle {
        output,
        key,
        hit: false,
    })
}

/// Builds the output manifest of an assembled tree: every regular file
/// becomes a CAS content blob plus a `(path, digest, mode)` entry.
pub(crate) fn manifest_of(app_dir: &Path, store: &CasStore) -> BundleResult<OutputManifest> {
    let tokens = walk_sorted(app_dir).map_err(|e| BundleError::TreeUnreadable {
        path: app_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    let mut manifest = OutputManifest::new();
    for token in &tokens {
        let path = app_dir.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_dir() || metadata.is_symlink() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| BundleError::TreeUnreadable {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        let digest = store
            .put_content(&bytes)
            .map_err(|e| BundleError::CacheUnusable {
                detail: e.to_string(),
            })?;
        manifest.push(ManifestEntry {
            path: token.as_str().to_owned(),
            digest,
            mode: entry_mode(&metadata),
        });
    }
    Ok(manifest)
}

/// Whether the tree carries any symlink entry (such trees are never
/// stored — see [`assemble_cached`]).
fn tree_has_symlinks(app_dir: &Path) -> BundleResult<bool> {
    let tokens = walk_sorted(app_dir).map_err(|e| BundleError::TreeUnreadable {
        path: app_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    for token in &tokens {
        let path = app_dir.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_symlink() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The unix mode of one entry (a symlink's own mode, never its target's).
#[cfg(unix)]
fn entry_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

/// On platforms without POSIX permission bits the digest record carries a
/// constant placeholder: the normalization is a POSIX property (A4), and
/// the supported hosts (Linux CI, macOS corpus) always run the unix path.
#[cfg(not(unix))]
fn entry_mode(_metadata: &std::fs::Metadata) -> u32 {
    0o644
}

/// Normalizes the assembled tree (A4): the executables named by
/// `executable_tokens` (tree-relative) to `0755`, every other file to
/// `0644`, every directory to `0755`, and every file and directory mtime
/// to the fixed bundle clock. Shared by the app assembly, the framework
/// assembly, the embeds and the stdlib install (HM-47).
pub(crate) fn normalize_tree(tree_root: &Path, executable_tokens: &[String]) -> BundleResult<()> {
    let tokens = walk_sorted(tree_root).map_err(|e| BundleError::TreeUnreadable {
        path: tree_root.display().to_string(),
        detail: e.to_string(),
    })?;
    for token in &tokens {
        let path = tree_root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_dir() {
            continue;
        }
        if metadata.is_symlink() {
            continue; // links are recorded, never rewritten
        }
        let is_executable = executable_tokens
            .iter()
            .any(|executable| token.as_str() == executable.as_str());
        apply_mode(
            &path,
            if is_executable {
                EXECUTABLE_MODE
            } else {
                FILE_MODE
            },
        )?;
        stamp_mtime(&path)?;
    }
    // Directories: deepest first, so a child stamp cannot dirty a parent
    // stamped earlier (stamp order among siblings is irrelevant — stamping
    // never touches a parent's mtime).
    let mut dirs: Vec<&PathToken> = tokens.iter().collect();
    dirs.reverse();
    for token in dirs {
        let path = tree_root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|e| BundleError::TreeUnreadable {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        if metadata.is_dir() {
            apply_mode(&path, DIR_MODE)?;
            stamp_mtime(&path)?;
        }
    }
    apply_mode(tree_root, DIR_MODE)?;
    stamp_mtime(tree_root)?;
    Ok(())
}

/// Sets the POSIX mode of `path` (A4 normalization).
#[cfg(unix)]
fn apply_mode(path: &Path, mode: u32) -> BundleResult<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| {
        BundleError::AssembleFailed {
            path: path.display().to_string(),
            detail: format!("cannot normalize the mode: {e}"),
        }
    })
}

/// Mode normalization is a POSIX property (A4); the supported hosts (Linux
/// CI, macOS corpus) always run the unix path.
#[cfg(not(unix))]
fn apply_mode(_path: &Path, _mode: u32) -> BundleResult<()> {
    Ok(())
}

/// Pins `path`'s mtime to the fixed bundle clock (A4). Files open for
/// writing (the copies are ours); directories open read-only — unix allows
/// `futimens` on an `O_RDONLY` directory handle. Directory stamping is the
/// unix path (see [`apply_mode`]).
fn stamp_mtime(path: &Path) -> BundleResult<()> {
    let open = if cfg!(unix) && path.is_dir() {
        std::fs::File::open(path)
    } else {
        std::fs::OpenOptions::new().write(true).open(path)
    };
    let file = open.map_err(|e| BundleError::AssembleFailed {
        path: path.display().to_string(),
        detail: format!("cannot open for the fixed-mtime stamp: {e}"),
    })?;
    file.set_modified(fixed_mtime())
        .map_err(|e| BundleError::AssembleFailed {
            path: path.display().to_string(),
            detail: format!("cannot pin the mtime to the fixed bundle clock: {e}"),
        })?;
    Ok(())
}

/// Removes an existing bundle tree so assembly is idempotent.
pub(crate) fn clean_tree(app_dir: &Path) -> BundleResult<()> {
    if !app_dir.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(app_dir).map_err(|e| BundleError::AssembleFailed {
        path: app_dir.display().to_string(),
        detail: format!("cannot clear a stale bundle tree: {e}"),
    })
}

/// Creates `Contents`, `Contents/MacOS` and `Contents/Resources`.
fn create_contents_dirs(app_dir: &Path) -> BundleResult<()> {
    for relative in ["Contents", "Contents/MacOS", "Contents/Resources"] {
        let dir = app_dir.join(relative);
        std::fs::create_dir_all(&dir).map_err(|e| BundleError::AssembleFailed {
            path: dir.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    Ok(())
}

/// Copies one repo-relative source file to an absolute destination via the
/// reflink-preferred helper.
pub(crate) fn copy_file(
    root: &Path,
    source_rel: &str,
    destination: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    let source = root.join(source_rel);
    copy.copy_file(&source, destination)
        .map_err(|e| BundleError::AssembleFailed {
            path: destination.display().to_string(),
            detail: e.to_string(),
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_changes_when_any_entry_changes() {
        let root = std::env::temp_dir().join(format!("hbr-bundle-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = root.join("tree");
        let nested = tree.join("a/b");
        std::fs::create_dir_all(&nested).expect("dirs");
        std::fs::write(tree.join("a/one.txt"), b"one").expect("write");
        std::fs::write(nested.join("two.txt"), b"two").expect("write");
        let first = bundle_digest(&tree).expect("digest");
        assert_eq!(first.len(), 64);

        // An unrelated file does not change the digest; a byte change does.
        std::fs::write(nested.join("three.txt"), b"three").expect("write");
        let with_extra = bundle_digest(&tree).expect("digest");
        assert_ne!(first, with_extra, "an added file changes the digest");

        // The digest is root-invariant: an identical second tree hashes
        // identically.
        let root2 = root.join("mirror");
        std::fs::create_dir_all(root2.join("a/b")).expect("dirs");
        std::fs::write(root2.join("a/one.txt"), b"one").expect("write");
        std::fs::write(root2.join("a/b/two.txt"), b"two").expect("write");
        std::fs::write(root2.join("a/b/three.txt"), b"three").expect("write");
        assert_eq!(with_extra, bundle_digest(&root2).expect("digest"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_fixed_bundle_clock_is_the_documented_constant() {
        let epoch = fixed_mtime()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("the fixed clock is after the epoch");
        assert_eq!(epoch.as_secs(), BUNDLE_MTIME_UNIX.max(0).cast_unsigned());
    }
}
