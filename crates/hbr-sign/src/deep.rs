//! The deep-signing pass (HM-82): sign nested code inside-out —
//! frameworks, dylibs, extensions and XPC services first, then the app —
//! with a per-component signing cache keyed by content digest and
//! identity, and the journal proof that changing one resource re-signs
//! only the owning chain.
//!
//! Plan pins, quoted verbatim from `milestones/HM-82.md`:
//!
//! > **A1** "Signing order is dependencies-first and deterministic
//! > (graph test)."
//! > **A3** "Changing one resource re-signs only the owning bundle chain
//! > (journal proof)."
//!
//! The order is derived from the bundle tree itself (the discovered
//! component graph, children before parents, siblings sorted by path), so
//! it is deterministic without any state. The cache key of each component
//! covers every file under its root except its own `_CodeSignature` — a
//! child's re-sealed blob is content under the parent, so any descendant
//! re-seal automatically invalidates every ancestor key: the owning chain
//! re-signs, nothing else does.

use std::collections::BTreeMap;
use std::path::Path;

use blake3::Hasher as Blake3;
use sha2::{Digest, Sha256};

use hbr_events::{CacheTier, Event, EventSink};
use hbr_fs::walk_sorted;

use crate::blob::{CSSLOT_CODEDIRECTORY, SuperBlob};
use crate::code_resources::{NestedCode, ResourceEntry, render as render_code_resources};
use crate::error::{SignError, SignResult};
use crate::hex;
use crate::reseal::{plist_string, reseal_with_nested};
use crate::signer::{AdhocSigner, Signer, SigningIdentity};

/// The identity tag the ad-hoc deep seal rides (the cache-key identity
/// half; identity signing carries its own tag when it lands).
pub const ADHOC_IDENTITY_TAG: &str = "ad-hoc";

/// The journal action domain of the deep seal (the A.6 closed list's
/// `sign` domain).
const SIGN_DOMAIN: &str = "sign";

/// The kind of a discovered code component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentKind {
    /// A versioned or flat `.framework` (its binary plus its own
    /// `CodeResources`).
    Framework,
    /// A bare `.dylib` (a sealed executable, no `CodeResources`).
    Dylib,
    /// A `.appex` extension bundle (`Contents` layout, sealed like an app).
    AppExtension,
    /// An `.xpc` service bundle (`Contents` layout, sealed like an app).
    XpcService,
    /// The app bundle itself (the last component of the order).
    App,
}

impl ComponentKind {
    /// The stable wire text of the kind (reports and journal context).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Framework => "framework",
            Self::Dylib => "dylib",
            Self::AppExtension => "appex",
            Self::XpcService => "xpc",
            Self::App => "app",
        }
    }
}

/// One discovered code component of the bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepComponent {
    /// The component kind.
    pub kind: ComponentKind,
    /// The bundle-root-relative path (e.g.
    /// `Contents/Frameworks/FruitKit.framework`).
    pub rel: String,
}

impl DeepComponent {
    /// The nesting depth of the component (path segment count): the
    /// dependencies-first order is deeper-first.
    fn depth(&self) -> usize {
        self.rel.split('/').count()
    }
}

/// Discovers the code components of an assembled bundle: nested
/// frameworks (both the macOS versioned layout and the flat iOS-family
/// layout), bare dylibs under the framework directories, extensions
/// (`PlugIns/*.appex`) and XPC services (`Contents/XPCServices/*.xpc`,
/// `PlugIns/*.xpc`), plus the app itself. Symlinks are never followed
/// (the `hbr-fs` walk records them), so the versioned framework's
/// top-level symlink web yields no phantom components.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] when the tree cannot be walked.
pub fn discover_components(app_dir: &Path) -> SignResult<Vec<DeepComponent>> {
    let tokens = walk_sorted(app_dir).map_err(|error| SignError::InputsUnreadable {
        path: app_dir.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut components = Vec::new();
    for token in &tokens {
        let rel = token.as_str();
        if rel.split('/').any(|segment| segment == "_CodeSignature") {
            continue;
        }
        if is_component_root(app_dir, rel) {
            components.push(DeepComponent {
                kind: component_kind(rel),
                rel: rel.to_owned(),
            });
        }
    }
    components.push(DeepComponent {
        kind: ComponentKind::App,
        rel: String::new(),
    });
    Ok(components)
}

/// The path's lowercase bundle suffix (`.framework`, `.appex`, `.xpc`,
/// `.app`, `.dylib`), read through `Path::extension` so the comparison
/// rides the path API. The suffixes are case-sensitive: Apple's bundle
/// conventions and the assembly write them lowercase.
fn bundle_suffix(rel: &str) -> Option<&str> {
    Path::new(rel)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|extension| matches!(*extension, "framework" | "appex" | "xpc" | "app" | "dylib"))
}

/// Whether the relative path names a code-component root: a real
/// directory carrying a code-bundle suffix, or a real `.dylib` file.
/// Symlinks are excluded (never followed).
fn is_component_root(app_dir: &Path, rel: &str) -> bool {
    let path = app_dir.join(rel);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if metadata.is_symlink() {
        return false;
    }
    if bundle_suffix(rel) == Some("dylib") {
        return metadata.is_file();
    }
    // Any walked bundle suffix is a nested component (the app itself is
    // added separately with the empty rel, so every walked `.app` is a
    // helper nested inside it).
    bundle_suffix(rel).is_some_and(|suffix| suffix != "dylib") && metadata.is_dir()
}

/// Classifies a component root by its suffix.
fn component_kind(rel: &str) -> ComponentKind {
    match bundle_suffix(rel) {
        Some("framework") => ComponentKind::Framework,
        Some("dylib") => ComponentKind::Dylib,
        Some("appex") => ComponentKind::AppExtension,
        Some("xpc") => ComponentKind::XpcService,
        _ => ComponentKind::App,
    }
}

/// The dependencies-first signing order: children before parents (a
/// child's sealed bytes are content under the parent, so the parent's
/// `CodeResources` can only be rendered after the child re-seals),
/// siblings sorted by their path. Pure over the discovered components,
/// so the order is deterministic for a given tree (A1).
#[must_use]
pub fn signing_order(components: &[DeepComponent]) -> Vec<DeepComponent> {
    let mut ordered = components.to_vec();
    ordered.sort_by(|left, right| {
        right
            .depth()
            .cmp(&left.depth())
            .then_with(|| left.rel.cmp(&right.rel))
    });
    ordered
}

/// The per-component record of a deep seal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentSeal {
    /// The component's bundle-root-relative path (empty for the app).
    pub rel: String,
    /// The component kind.
    pub kind: ComponentKind,
    /// What the pass did: re-sealed (cache miss or an ancestor-relevant
    /// change) or hit the cache.
    pub outcome: SealOutcome,
    /// The SHA-256 hex of the component's sealed blob (the app carries
    /// its reseal report's blob digest).
    pub blob_sha256: String,
    /// The SHA-256 hex of the component's `CodeResources` bytes
    /// (`None` for bare dylibs).
    pub code_resources_sha256: Option<String>,
}

/// What one component's deep-seal step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealOutcome {
    /// The component re-sealed (its cache key missed).
    Resealed,
    /// The component's cache key hit; nothing was written.
    CacheHit,
}

/// The deep-seal report: the order and per-component outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepSealReport {
    /// The components, in the order they were sealed (dependencies-first).
    pub components: Vec<ComponentSeal>,
}

/// The per-component signing cache: keyed by the component's seal-input
/// content digest (every file under its root except its own
/// `_CodeSignature`) and the signing identity. A child's re-sealed blob
/// is content under the parent's root, so a descendant re-seal
/// invalidates every ancestor key (A3: the owning chain re-signs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeepSealCache {
    entries: BTreeMap<(String, String), String>,
}

impl DeepSealCache {
    /// The cached blob digest for a content digest + identity pair.
    pub fn get(&self, inputs_digest: &str, identity: &str) -> Option<&str> {
        self.entries
            .get(&(inputs_digest.to_owned(), identity.to_owned()))
            .map(String::as_str)
    }

    /// Records a component's sealed blob digest under its cache key.
    pub fn insert(&mut self, inputs_digest: &str, identity: &str, blob_sha256: &str) {
        self.entries.insert(
            (inputs_digest.to_owned(), identity.to_owned()),
            blob_sha256.to_owned(),
        );
    }
}

/// The deep-seal options: the embedded provisioning profile copy and the
/// journal sink.
#[derive(Clone, Copy, Default)]
pub struct DeepSealOptions<'a> {
    /// The profile bytes copied to `Contents/embedded.mobileprovision`
    /// before the app seals (so the copy is hashed by the app's
    /// `CodeResources` like real codesign copies). `None` copies nothing.
    pub embedded_profile: Option<&'a [u8]>,
    /// The journal sink for the A3 proof (`ActionStart`/`ActionEnd` per
    /// re-sealed component, `CacheHit` per skipped one). `None` journals
    /// nothing.
    pub journal: Option<&'a dyn EventSink>,
}

/// Deep-seals an assembled bundle inside-out: every discovered component
/// in [`signing_order`] order, each through its layout-appropriate seal,
/// with the per-component cache and the optional journal. The app itself
/// participates in the cache like any component.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] when any component's inputs cannot be
/// read; the component-specific seal errors ride the existing reseal
/// diagnostics (`HBR-0807`…`HBR-0810`, `HBR-1403`).
pub fn deep_reseal(
    app_dir: &Path,
    cache: &mut DeepSealCache,
    options: DeepSealOptions<'_>,
) -> SignResult<DeepSealReport> {
    let components = discover_components(app_dir)?;
    let ordered = signing_order(&components);
    if let Some(profile) = options.embedded_profile {
        write_embedded_profile(app_dir, profile)?;
    }
    let children = component_children(&components);
    let mut cdhashes: BTreeMap<String, [u8; 20]> = BTreeMap::new();
    let mut sealed = Vec::with_capacity(ordered.len());
    for component in &ordered {
        let nested = nested_codes_for(app_dir, component, &children, &cdhashes)?;
        sealed.push(seal_component(app_dir, component, &nested, cache, options)?);
        cdhashes.insert(component.rel.clone(), component_cdhash(app_dir, component)?);
    }
    Ok(DeepSealReport { components: sealed })
}

/// Copies the embedded provisioning profile into the app's
/// `Contents/embedded.mobileprovision` (the macOS `Contents` layout).
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] when the write fails.
fn write_embedded_profile(app_dir: &Path, profile: &[u8]) -> SignResult<()> {
    let path = app_dir.join("Contents").join("embedded.mobileprovision");
    hbr_fs::write_atomic(&path, profile).map_err(|error| SignError::InputsUnreadable {
        path: "Contents/embedded.mobileprovision".to_owned(),
        detail: error.to_string(),
    })
}

/// Seals one component: computes the seal-input cache key, hits the cache
/// (journalling `CacheHit`) or re-seals through the layout-appropriate
/// path (journalling `ActionStart`/`ActionEnd`).
fn seal_component(
    app_dir: &Path,
    component: &DeepComponent,
    nested: &[NestedCode],
    cache: &mut DeepSealCache,
    options: DeepSealOptions<'_>,
) -> SignResult<ComponentSeal> {
    let root = if component.rel.is_empty() {
        app_dir.to_path_buf()
    } else {
        app_dir.join(&component.rel)
    };
    let inputs_digest = seal_inputs_digest(&root)?;
    let key = sign_action_key(&inputs_digest, ADHOC_IDENTITY_TAG);
    if let Some(cached) = cache.get(&inputs_digest, ADHOC_IDENTITY_TAG) {
        if let Some(journal) = options.journal {
            journal.emit(Event::CacheHit {
                action_id: component.rel.clone(),
                key: key.clone(),
                tier: CacheTier::Local,
                cost_ms: None,
            });
        }
        return Ok(ComponentSeal {
            rel: component.rel.clone(),
            kind: component.kind,
            outcome: SealOutcome::CacheHit,
            blob_sha256: cached.to_owned(),
            code_resources_sha256: None,
        });
    }
    if let Some(journal) = options.journal {
        journal.emit(Event::ActionStart {
            action_id: component.rel.clone(),
            domain: SIGN_DOMAIN.to_owned(),
            key: key.clone(),
            deps: Vec::new(),
        });
    }
    let seal = match component.kind {
        ComponentKind::App | ComponentKind::AppExtension | ComponentKind::XpcService => {
            let report = reseal_with_nested(&root, nested)?;
            ComponentSeal {
                rel: component.rel.clone(),
                kind: component.kind,
                outcome: SealOutcome::Resealed,
                blob_sha256: report.blob_sha256,
                code_resources_sha256: Some(report.code_resources_sha256),
            }
        }
        ComponentKind::Framework => {
            let report = reseal_framework(&root, nested)?;
            ComponentSeal {
                rel: component.rel.clone(),
                kind: component.kind,
                outcome: SealOutcome::Resealed,
                blob_sha256: report.blob_sha256,
                code_resources_sha256: report.code_resources_sha256,
            }
        }
        ComponentKind::Dylib => {
            let report = seal_dylib(&root)?;
            ComponentSeal {
                rel: component.rel.clone(),
                kind: component.kind,
                outcome: SealOutcome::Resealed,
                blob_sha256: report,
                code_resources_sha256: None,
            }
        }
    };
    if let Some(journal) = options.journal {
        journal.emit(Event::ActionEnd {
            action_id: component.rel.clone(),
            domain: SIGN_DOMAIN.to_owned(),
            key,
            dur_ms: 0,
        });
    }
    cache.insert(&inputs_digest, ADHOC_IDENTITY_TAG, &seal.blob_sha256);
    Ok(seal)
}

/// The per-component seal-input digest: BLAKE3 over every walked file
/// under the component root except its own `_CodeSignature` directories
/// (the pre-seal state, so the key is content-addressed and stable when
/// nothing changed). This intentionally INCLUDES nested components'
/// sealed outputs: a child re-seal changes the parent's key. Sealed
/// Mach-O images hash only their code extent (`[0, code_len)`, the
/// region `embedded::resolve` reports): the extent is stable across a
/// seal, so a sealed tree keys identically to its pre-seal state and the
/// second run hits the cache.
fn seal_inputs_digest(root: &Path) -> SignResult<String> {
    let tokens = walk_sorted(root).map_err(|error| SignError::InputsUnreadable {
        path: root.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut hasher = Blake3::new();
    for token in &tokens {
        let rel = token.as_str();
        if rel.split('/').any(|segment| segment == "_CodeSignature") {
            continue;
        }
        let path = root.join(rel);
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            return Err(SignError::InputsUnreadable {
                path: rel.to_owned(),
                detail: "the seal-input file is unreadable".to_owned(),
            });
        };
        if metadata.is_symlink() {
            // The versioned framework's symlink web is structure, not
            // content: it carries no digest weight.
            continue;
        }
        if metadata.is_dir() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| SignError::InputsUnreadable {
            path: rel.to_owned(),
            detail: error.to_string(),
        })?;
        hasher.update(rel.as_bytes());
        hasher.update(b"\n");
        hasher.update(seal_input_bytes(&bytes)?);
        hasher.update(b"\n");
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// The digest weight of one seal-input file: a Mach-O image contributes
/// its code extent (stable across the seal), everything else its raw
/// bytes.
fn seal_input_bytes(bytes: &[u8]) -> SignResult<&[u8]> {
    let is_macho = bytes.len() >= 4 && bytes[..4] == [0xCF, 0xFA, 0xED, 0xFE];
    if is_macho {
        let region = crate::embedded::resolve(bytes)?;
        return Ok(&bytes[..region.code_len as usize]);
    }
    Ok(bytes)
}

/// Builds the journal action key (`hbr:v1:sign:<blake3-hex>`, A.6) from
/// the seal-input digest and the identity tag: both halves ride the hash
/// so a re-sign under a different identity never hits the old entry.
#[must_use]
pub fn sign_action_key(inputs_digest: &str, identity: &str) -> String {
    let mut hasher = Blake3::new();
    hasher.update(inputs_digest.as_bytes());
    hasher.update(b"\n");
    hasher.update(identity.as_bytes());
    format!("hbr:v1:{SIGN_DOMAIN}:{}", hasher.finalize().to_hex())
}

/// The framework seal report (the dylib seal carries only the blob digest).
struct FrameworkSeal {
    blob_sha256: String,
    code_resources_sha256: Option<String>,
}

/// The framework bundle's layout paths: the binary, the `Info.plist` and
/// the version root the `CodeResources` manifest is relative to (empty
/// for the flat iOS-family layout, `Versions/A` for the versioned macOS
/// layout — the directory real `codesign` places `_CodeSignature` in).
struct FrameworkPaths {
    binary_rel: String,
    info_rel: String,
    version_root: String,
}

/// Seals a framework: the binary (versioned `Versions/A/<name>` or flat
/// `<name>`) through the ad-hoc signer, its own `CodeResources` over the
/// resources the framework carries (everything except the binary and
/// any `_CodeSignature`; `Info.plist` is a plain resource here, as real
/// `codesign` writes it), written to the version root's
/// `_CodeSignature/CodeResources` (`Versions/A/_CodeSignature` for the
/// versioned layout). Nested components ride `files2` as `cdhash` +
/// `requirement` entries.
fn reseal_framework(framework_dir: &Path, nested: &[NestedCode]) -> SignResult<FrameworkSeal> {
    let paths = framework_paths(framework_dir)?;
    let info_plist = std::fs::read(framework_dir.join(&paths.info_rel)).map_err(|error| {
        SignError::InputsUnreadable {
            path: paths.info_rel.clone(),
            detail: error.to_string(),
        }
    })?;
    let identifier = plist_string(&info_plist, "CFBundleIdentifier").unwrap_or_else(|| {
        // codesign derives the identifier from the executable name when
        // the framework carries no `CFBundleIdentifier`.
        paths
            .binary_rel
            .rsplit('/')
            .next()
            .unwrap_or("framework")
            .to_owned()
    });
    let binary = std::fs::read(framework_dir.join(&paths.binary_rel)).map_err(|error| {
        SignError::InputsUnreadable {
            path: paths.binary_rel.clone(),
            detail: error.to_string(),
        }
    })?;

    let entries = framework_resource_entries(framework_dir, &paths, nested)?;
    let resources_xml = render_code_resources(&entries, nested)?;
    let identity = SigningIdentity {
        identifier: identifier.clone(),
        info_plist: info_plist.clone(),
        requirements: crate::blob::empty_requirements(),
        code_resources: Some(resources_xml.clone().into_bytes()),
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    };
    let output = AdhocSigner.seal(&binary, &identity)?;

    let version_dir = if paths.version_root.is_empty() {
        framework_dir.to_path_buf()
    } else {
        framework_dir.join(&paths.version_root)
    };
    let resources_path = version_dir.join("_CodeSignature");
    std::fs::create_dir_all(&resources_path).map_err(|error| SignError::InputsUnreadable {
        path: paths.version_root.clone(),
        detail: error.to_string(),
    })?;
    hbr_fs::write_atomic(
        &resources_path.join("CodeResources"),
        resources_xml.as_bytes(),
    )
    .map_err(|error| SignError::InputsUnreadable {
        path: format!("{}/_CodeSignature/CodeResources", paths.version_root),
        detail: error.to_string(),
    })?;
    hbr_fs::write_atomic(&framework_dir.join(&paths.binary_rel), &output.sealed).map_err(
        |error| SignError::InputsUnreadable {
            path: paths.binary_rel.clone(),
            detail: error.to_string(),
        },
    )?;

    Ok(FrameworkSeal {
        blob_sha256: output.blob_sha256,
        code_resources_sha256: Some(hex(&Sha256::digest(resources_xml.as_bytes()))),
    })
}

/// Locates the framework's binary, `Info.plist` and version root for
/// both layouts: versioned (`Versions/A/<name>`,
/// `Versions/A/Resources/Info.plist`, `Versions/A`) or flat
/// (`<name>`, `Resources/Info.plist`, the framework root).
fn framework_paths(framework_dir: &Path) -> SignResult<FrameworkPaths> {
    let name = framework_dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".framework"))
        .ok_or_else(|| SignError::InputsUnreadable {
            path: framework_dir.display().to_string(),
            detail: "the framework directory does not carry the .framework suffix".to_owned(),
        })?
        .to_owned();
    let versioned_binary = format!("Versions/A/{name}");
    if framework_dir.join(&versioned_binary).exists() {
        return Ok(FrameworkPaths {
            binary_rel: versioned_binary,
            info_rel: "Versions/A/Resources/Info.plist".to_owned(),
            version_root: "Versions/A".to_owned(),
        });
    }
    let flat_binary = name.clone();
    if framework_dir.join(&flat_binary).exists() {
        let info_rel = if framework_dir.join("Resources").is_dir() {
            "Resources/Info.plist".to_owned()
        } else {
            "Info.plist".to_owned()
        };
        return Ok(FrameworkPaths {
            binary_rel: flat_binary,
            info_rel,
            version_root: String::new(),
        });
    }
    Err(SignError::InputsUnreadable {
        path: framework_dir.display().to_string(),
        detail: format!("no {name} binary in the versioned or flat layout"),
    })
}

/// Walks the framework's version root and hashes every resource its
/// `CodeResources` covers: everything except the binary, any
/// `_CodeSignature` directory and the nested component subtrees (which
/// ride the `files2` cdhash entries instead).
fn framework_resource_entries(
    framework_dir: &Path,
    paths: &FrameworkPaths,
    nested: &[NestedCode],
) -> SignResult<Vec<ResourceEntry>> {
    let assets_root = if paths.version_root.is_empty() {
        framework_dir.to_path_buf()
    } else {
        framework_dir.join(&paths.version_root)
    };
    let binary_rel = paths
        .binary_rel
        .strip_prefix(&format!("{}/", paths.version_root))
        .unwrap_or(&paths.binary_rel);
    let tokens = walk_sorted(&assets_root).map_err(|error| SignError::InputsUnreadable {
        path: assets_root.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut entries = Vec::new();
    for token in &tokens {
        let rel = token.as_str();
        if rel == binary_rel || rel.split('/').any(|segment| segment == "_CodeSignature") {
            continue;
        }
        if nested.iter().any(|code| {
            rel == code.rel
                || rel
                    .strip_prefix(code.rel.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        }) {
            continue;
        }
        let path = assets_root.join(rel);
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            return Err(SignError::InputsUnreadable {
                path: rel.to_owned(),
                detail: "the framework resource is unreadable".to_owned(),
            });
        };
        if metadata.is_symlink() || metadata.is_dir() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| SignError::InputsUnreadable {
            path: rel.to_owned(),
            detail: error.to_string(),
        })?;
        entries.push(ResourceEntry {
            rel: rel.to_owned(),
            sha1: crate::code_resources::sha1(&bytes),
            sha256: Sha256::digest(&bytes).into(),
        });
    }
    Ok(entries)
}

/// Seals a bare dylib: the ad-hoc blob over the image, no
/// `CodeResources`. The identifier is the file stem (what codesign
/// derives when no Info.plist exists).
fn seal_dylib(dylib_path: &Path) -> SignResult<String> {
    let name = dylib_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("dylib")
        .to_owned();
    let identifier = name
        .strip_prefix("lib")
        .unwrap_or(&name)
        .strip_suffix(".dylib")
        .unwrap_or(&name)
        .to_owned();
    let image = std::fs::read(dylib_path).map_err(|error| SignError::InputsUnreadable {
        path: name,
        detail: error.to_string(),
    })?;
    let identity = SigningIdentity {
        identifier: identifier.clone(),
        info_plist: Vec::new(),
        requirements: crate::blob::empty_requirements(),
        code_resources: None,
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    };
    let output = AdhocSigner.seal(&image, &identity)?;
    hbr_fs::write_atomic(dylib_path, &output.sealed).map_err(|error| {
        SignError::InputsUnreadable {
            path: identifier,
            detail: error.to_string(),
        }
    })?;
    Ok(output.blob_sha256)
}

/// The component root path of a discovered component.
fn component_root(app_dir: &Path, component: &DeepComponent) -> std::path::PathBuf {
    if component.rel.is_empty() {
        app_dir.to_path_buf()
    } else {
        app_dir.join(&component.rel)
    }
}

/// The nearest enclosing component of every non-app component: the
/// longest component path that is a strict path prefix (the app, `""`,
/// is the root for the top-level components).
fn component_children(components: &[DeepComponent]) -> BTreeMap<String, Vec<String>> {
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for component in components {
        if component.rel.is_empty() {
            continue;
        }
        let parent = components
            .iter()
            .filter(|candidate| !candidate.rel.is_empty())
            .filter(|candidate| {
                component.rel.starts_with(&format!("{}/", candidate.rel))
                    && candidate.rel.len() < component.rel.len()
            })
            .max_by_key(|candidate| candidate.rel.len())
            .map_or("", |candidate| candidate.rel.as_str());
        children
            .entry(parent.to_owned())
            .or_default()
            .push(component.rel.clone());
    }
    children
}

/// The nested-code `files2` entries of one component: each direct child
/// component with the `CDHash` of its sealed signature, keyed relative to
/// the component's `CodeResources` root (`Contents`-relative for the
/// bundle layouts, version-root-relative for a framework).
fn nested_codes_for(
    app_dir: &Path,
    component: &DeepComponent,
    children: &BTreeMap<String, Vec<String>>,
    cdhashes: &BTreeMap<String, [u8; 20]>,
) -> SignResult<Vec<NestedCode>> {
    let Some(child_rels) = children.get(&component.rel) else {
        return Ok(Vec::new());
    };
    let root = component_root(app_dir, component);
    let prefix = match component.kind {
        ComponentKind::App => "Contents/".to_owned(),
        ComponentKind::AppExtension | ComponentKind::XpcService => {
            format!("{}/Contents/", component.rel)
        }
        ComponentKind::Framework => {
            let paths = framework_paths(&root)?;
            if paths.version_root.is_empty() {
                format!("{}/", component.rel)
            } else {
                format!("{}/{}/", component.rel, paths.version_root)
            }
        }
        ComponentKind::Dylib => return Ok(Vec::new()),
    };
    let mut nested = Vec::with_capacity(child_rels.len());
    for child_rel in child_rels {
        let rel = child_rel
            .strip_prefix(&prefix)
            .ok_or_else(|| SignError::InputsUnreadable {
                path: child_rel.clone(),
                detail: format!("nested component outside its parent's {prefix} root"),
            })?
            .to_owned();
        let cdhash =
            cdhashes
                .get(child_rel)
                .copied()
                .ok_or_else(|| SignError::MalformedSignature {
                    detail: format!("no sealed cdhash for nested component {child_rel}"),
                })?;
        nested.push(NestedCode { rel, cdhash });
    }
    Ok(nested)
}

/// The `CDHash` of a sealed component (`[0, 20)` of the SHA-256 digest of
/// its `CodeDirectory` blob), read back from the sealed executable.
fn component_cdhash(app_dir: &Path, component: &DeepComponent) -> SignResult<[u8; 20]> {
    let root = component_root(app_dir, component);
    match component.kind {
        ComponentKind::Dylib => {
            let image = std::fs::read(&root).map_err(|error| SignError::InputsUnreadable {
                path: component.rel.clone(),
                detail: error.to_string(),
            })?;
            sealed_image_cdhash(&image)
        }
        ComponentKind::Framework => {
            let paths = framework_paths(&root)?;
            let image = std::fs::read(root.join(&paths.binary_rel)).map_err(|error| {
                SignError::InputsUnreadable {
                    path: paths.binary_rel.clone(),
                    detail: error.to_string(),
                }
            })?;
            sealed_image_cdhash(&image)
        }
        _ => {
            let info_rel = "Contents/Info.plist";
            let info = std::fs::read(root.join(info_rel)).map_err(|error| {
                SignError::InputsUnreadable {
                    path: info_rel.to_owned(),
                    detail: error.to_string(),
                }
            })?;
            let executable = plist_string(&info, "CFBundleExecutable").ok_or_else(|| {
                SignError::InputsUnreadable {
                    path: info_rel.to_owned(),
                    detail: "no CFBundleExecutable key".to_owned(),
                }
            })?;
            let exe_rel = format!("Contents/MacOS/{executable}");
            let image = std::fs::read(root.join(&exe_rel)).map_err(|error| {
                SignError::InputsUnreadable {
                    path: exe_rel.clone(),
                    detail: error.to_string(),
                }
            })?;
            sealed_image_cdhash(&image)
        }
    }
}

/// The `CDHash` of a sealed image: the first 20 bytes of the SHA-256
/// digest of its embedded `CodeDirectory` blob.
fn sealed_image_cdhash(image: &[u8]) -> SignResult<[u8; 20]> {
    let region = crate::embedded::resolve(image)?;
    let start = region.code_len as usize;
    let length =
        crate::blob::read_be32(image, start + 4).ok_or_else(|| SignError::MalformedSignature {
            detail: "the signature region carries no SuperBlob header".to_owned(),
        })? as usize;
    let blob = image
        .get(start..start + length)
        .ok_or_else(|| SignError::MalformedSignature {
            detail: "the signature region lands past the sealed image".to_owned(),
        })?;
    let superblob = SuperBlob::parse(blob)?;
    let directory =
        superblob
            .slot(CSSLOT_CODEDIRECTORY)
            .ok_or_else(|| SignError::MalformedSignature {
                detail: "the sealed image carries no CodeDirectory slot".to_owned(),
            })?;
    let digest = Sha256::digest(directory);
    let mut cdhash = [0_u8; 20];
    cdhash.copy_from_slice(&digest[..20]);
    Ok(cdhash)
}
