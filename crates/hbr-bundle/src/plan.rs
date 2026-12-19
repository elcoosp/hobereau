//! The [`BundlePlan`] and the [`InfoPlist`] synthesis/merge (HM-29 scope:
//! "Info.plist synthesis and merge: `INFOPLIST_FILE`, `INFOPLIST_KEY_*`,
//! generated keys …, canonical serialization, required-key validation"):
//! the canonical `Contents` layout inputs lowered FROM the
//! [`hbr_model::Target`], with the phase-1 required Info.plist key set
//! validated in one pass (A2).
//!
//! The merge precedence, lowest to highest: `INFOPLIST_FILE` entries (the
//! workspace file, read and parsed by
//! [`BundlePlan::for_target_in_workspace`]) < `INFOPLIST_KEY_*` settings <
//! generated keys (executable, name, package type, identifier, versions,
//! `LSMinimumSystemVersion`) < the [`BundleIdentity`] `DT*` keys. The
//! identity derives from the fingerprinted probe (HM-16/HM-17 outputs),
//! never from the host clock.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_fs::PathToken;
use hbr_model::{CatalystVersionMap, Destination as ModelDestination, Platform, Product, Target};

use crate::error::{BundleError, BundleResult};
use crate::platform::{
    BundleLayout, PLATFORM_OWNED_PLIST_KEYS, PlatformBundlePolicy, device_capabilities_arch,
    dt_platform_name, parse_device_family, supported_platforms_key,
};
use crate::plist::{PlistEntry, parse_info_plist_xml, render_canonical};

/// The Info.plist keys phase 1 requires for every assembled bundle (A2:
/// missing keys fail closed in ONE diagnostic listing all of them). The
/// set matches what a launchable Apple bundle needs; extensions are
/// append-only.
pub const REQUIRED_INFO_PLIST_KEYS: [&str; 6] = [
    "CFBundleExecutable",
    "CFBundleIdentifier",
    "CFBundleName",
    "CFBundlePackageType",
    "CFBundleShortVersionString",
    "CFBundleVersion",
];

/// The `DT*` Info.plist keys' source: the toolchain and SDK identity a
/// fingerprinted probe produced (HM-29 scope: "DT* keys from toolchain and
/// SDK"; the risk table pins "derived from the fingerprinted probe, never
/// from the host clock"). The caller — the graph builder or the CLI —
/// fills this from `hbr-toolchain` probe outputs; `hbr-bundle` cannot
/// depend on `hbr-toolchain` (the §A.5 DAG), so the identity rides as
/// plain probe-derived strings. An empty field omits its key (the probe
/// may not know every value); no key is ever synthesized from the host.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BundleIdentity {
    /// `DTPlatformName` (`"macos"`).
    pub platform_name: String,
    /// `DTPlatformBuild` (the platform build version, `"23A339"`).
    pub platform_build: String,
    /// `DTSDKName` (`"macosx13.0"`).
    pub sdk_name: String,
    /// `DTSDKBuild` (the SDK build version).
    pub sdk_build: String,
    /// `DTXcodeBuild` (the Xcode build string).
    pub xcode_build: String,
    /// `DTCompiler` (`"com.apple.compilers.llvm.clang.1_0"`).
    pub compiler: String,
}

impl BundleIdentity {
    /// The identity as plist entries, in key-sorted order; empty fields
    /// omit their key.
    #[must_use]
    pub fn dt_entries(&self) -> BTreeMap<String, PlistEntry> {
        let pairs = [
            ("DTCompiler", &self.compiler),
            ("DTPlatformBuild", &self.platform_build),
            ("DTPlatformName", &self.platform_name),
            ("DTSDKBuild", &self.sdk_build),
            ("DTSDKName", &self.sdk_name),
            ("DTXcodeBuild", &self.xcode_build),
        ];
        pairs
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(key, value)| (key.to_owned(), PlistEntry::String(value.clone())))
            .collect()
    }
}

/// The `CFBundlePackageType` per bundle-shaped product (§A.6 model):
/// `APPL` for application-style bundles, `FMWK` for frameworks, `BNDL`
/// for loadable bundles and test bundles, `XPC!` for app extensions
/// (HM-68: the `.appex` package signature). Static and dynamic libraries
/// carry no `Contents` layout and fail closed with `HBR-0804`.
fn package_type(product: Product) -> BundleResult<&'static str> {
    // The registry consult (HM-70 A1): the package signature is a
    // product-type record column, never a fresh branch. Non-bundle
    // products fail closed; the product set is non_exhaustive (HM-18),
    // so kinds without a registry row reject here until their owning
    // milestone teaches the bundle stage about them.
    crate::product::package_type(product)
}

/// The synthesized-and-merged Info.plist of a bundle: entries as an ordered
/// map, rendered canonically (sorted keys) at [`InfoPlist::to_xml`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct InfoPlist {
    entries: BTreeMap<String, PlistEntry>,
}

impl InfoPlist {
    /// Builds the plist from explicit entries (the merge sink).
    #[must_use]
    pub fn from_entries(entries: BTreeMap<String, PlistEntry>) -> Self {
        InfoPlist { entries }
    }

    /// The entries, in key-sorted iteration order.
    #[must_use]
    pub fn entries(&self) -> &BTreeMap<String, PlistEntry> {
        &self.entries
    }

    /// Synthesizes the plist for a canonical [`Target`]: executable, name
    /// and package type derive from the target; the bundle identifier and
    /// the version strings come from the settings stack
    /// (`INFOPLIST_KEY_CFBundleIdentifier` / `PRODUCT_BUNDLE_IDENTIFIER`,
    /// `MARKETING_VERSION`, `CURRENT_PROJECT_VERSION` — the Xcode default
    /// values `1.0`/`1` when absent), `LSMinimumSystemVersion` derives
    /// from the target's min OS, and every other `INFOPLIST_KEY_*`
    /// setting rides through as a string entry.
    ///
    /// # Errors
    ///
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) when the product has
    /// no `Contents` layout (static/dynamic libraries in phase 1).
    pub fn synthesized(target: &Target) -> BundleResult<Self> {
        Self::merged_synthesis(target, BTreeMap::new(), None)
    }

    /// Synthesizes the plist over an `INFOPLIST_FILE` entry map and a
    /// probe-derived [`BundleIdentity`]: the merge precedence is
    /// `INFOPLIST_FILE` < `INFOPLIST_KEY_*` settings < generated keys <
    /// `DT*` identity (the module docs carry the rationale).
    ///
    /// # Errors
    ///
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) when the product has
    /// no `Contents` layout.
    pub fn synthesized_from_workspace(
        target: &Target,
        plist_file_entries: BTreeMap<String, PlistEntry>,
        identity: Option<&BundleIdentity>,
    ) -> BundleResult<Self> {
        Self::merged_synthesis(target, plist_file_entries, identity)
    }

    /// The single merge pipeline every synthesis path runs.
    fn merged_synthesis(
        target: &Target,
        plist_file_entries: BTreeMap<String, PlistEntry>,
        identity: Option<&BundleIdentity>,
    ) -> BundleResult<Self> {
        let package_type = package_type(target.product)?;
        // Lowest precedence: the INFOPLIST_FILE entries (the merge base).
        let mut entries = plist_file_entries;
        // The HM-67 generation switches: the two INFOPLIST_KEY_* settings
        // that synthesize dict keys rather than riding through as strings
        // (the launch screen and the scene manifest).
        let generate_launch_screen = matches!(
            target
                .settings
                .get("INFOPLIST_KEY_UILaunchScreen_Generation")
                .map(String::as_str),
            Some("YES")
        );
        let generate_scene_manifest = matches!(
            target
                .settings
                .get("INFOPLIST_KEY_UIApplicationSceneManifest_Generation")
                .map(String::as_str),
            Some("YES")
        );
        // INFOPLIST_KEY_* settings ride through as string entries; the
        // two generation switches are consumed instead (below).
        for (setting, value) in &target.settings {
            let Some(key) = setting.strip_prefix("INFOPLIST_KEY_") else {
                continue;
            };
            if key == "UILaunchScreen_Generation" || key == "UIApplicationSceneManifest_Generation"
            {
                continue;
            }
            entries.insert(key.to_owned(), PlistEntry::String(value.clone()));
        }
        if generate_launch_screen {
            entries.insert(
                "UILaunchScreen".to_owned(),
                PlistEntry::Dictionary(BTreeMap::new()),
            );
        }
        if generate_scene_manifest {
            entries.insert(
                "UIApplicationSceneManifest".to_owned(),
                PlistEntry::Dictionary(BTreeMap::from([(
                    "UIApplicationSupportsMultipleScenes".to_owned(),
                    PlistEntry::Boolean(false),
                )])),
            );
        }
        // Generated keys win over the file and the ride-through settings:
        // the build system mandates them from the target and the settings.
        entries.insert(
            "CFBundleExecutable".to_owned(),
            PlistEntry::String(target.name.clone()),
        );
        entries.insert(
            "CFBundleName".to_owned(),
            PlistEntry::String(target.name.clone()),
        );
        entries.insert(
            "CFBundlePackageType".to_owned(),
            PlistEntry::String(package_type.to_owned()),
        );
        if let Some(identifier) = target
            .settings
            .get("INFOPLIST_KEY_CFBundleIdentifier")
            .or_else(|| target.settings.get("PRODUCT_BUNDLE_IDENTIFIER"))
            .cloned()
        {
            entries.insert(
                "CFBundleIdentifier".to_owned(),
                PlistEntry::String(identifier),
            );
        }
        entries.insert(
            "CFBundleShortVersionString".to_owned(),
            PlistEntry::String(
                target
                    .settings
                    .get("MARKETING_VERSION")
                    .cloned()
                    .unwrap_or_else(|| "1.0".to_owned()),
            ),
        );
        entries.insert(
            "CFBundleVersion".to_owned(),
            PlistEntry::String(
                target
                    .settings
                    .get("CURRENT_PROJECT_VERSION")
                    .cloned()
                    .unwrap_or_else(|| "1".to_owned()),
            ),
        );
        // The deployment-minimum key follows the platform family (HM-67):
        // macOS carries `LSMinimumSystemVersion`, the iOS family carries
        // `MinimumOSVersion` plus the platform-specific keys (the target
        // path lowers the generic device destination).
        let platform = target.primary_platform().unwrap_or(Platform::MacOs);
        insert_platform_keys(&mut entries, platform, target)?;
        // Highest precedence: the probe-derived DT* identity.
        if let Some(identity) = identity {
            for (key, value) in identity.dt_entries() {
                entries.insert(key, value);
            }
        }
        Ok(InfoPlist { entries })
    }

    /// Merges explicit overrides over the synthesized entries (explicit
    /// values win). Overrides are additive: unknown keys ride through.
    #[must_use]
    pub fn merged(mut self, overrides: BTreeMap<String, PlistEntry>) -> Self {
        for (key, value) in overrides {
            self.entries.insert(key, value);
        }
        self
    }

    /// The required keys (sorted) that are absent.
    #[must_use]
    pub fn missing_required_keys(&self) -> Vec<String> {
        REQUIRED_INFO_PLIST_KEYS
            .iter()
            .filter(|key| !self.entries.contains_key(**key))
            .map(ToString::to_string)
            .collect()
    }

    /// Fails closed (A2) when required keys are missing: ONE
    /// [`BundleError::MissingInfoPlistKeys`] listing all of them sorted.
    ///
    /// # Errors
    ///
    /// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`).
    pub fn validate(&self) -> BundleResult<()> {
        self.validate_against(&REQUIRED_INFO_PLIST_KEYS)
    }

    /// Fails closed (A2) against an explicit required set — the
    /// [`BundlePlan::validate`] consult passes the product-type
    /// registry's column (HM-70 A1); [`InfoPlist::validate`] checks the
    /// universal set.
    ///
    /// # Errors
    ///
    /// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`).
    pub fn validate_against(&self, required: &[&str]) -> BundleResult<()> {
        let missing = required
            .iter()
            .filter(|key| !self.entries.contains_key(**key))
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Ok(());
        }
        Err(BundleError::MissingInfoPlistKeys { keys: missing })
    }

    /// The canonical XML serialization (sorted keys, fixed indentation).
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] when rendering fails (writer defect).
    pub fn to_xml(&self) -> BundleResult<String> {
        render_canonical(&self.entries)
    }

    /// The BLAKE3 digest of the canonical serialization — a key-affecting
    /// input for the bundle state key (§5.2).
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] when the serialization fails.
    pub fn digest_hex(&self) -> BundleResult<String> {
        Ok(blake3::hash(self.to_xml()?.as_bytes()).to_hex().to_string())
    }
}

/// The assembly plan for one bundle-shaped product (HM-29): what goes
/// into `build/<Name>.app`, where the linked executable comes from and
/// which resources ride along. The platform decides the layout (HM-67):
/// the macOS `Contents` tree or the iOS-family flat layout — plus the
/// optional watch companion and the back-deployment Swift libraries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundlePlan {
    /// The product (bundle) name — also the executable's name under
    /// `Contents/MacOS` (Contents layout) or at the bundle root (flat).
    pub name: String,
    /// The bundle-shaped product (§5.6).
    pub product: Product,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The linked executable's repo-relative source path
    /// (`build/bin/HelloApp`).
    pub executable_source: String,
    /// Repo-relative resource paths, copied to `Contents/Resources/<rel>`
    /// (Contents layout) or `<rel>` at the bundle root (flat); sorted at
    /// construction.
    pub resources: Vec<String>,
    /// Repo-relative `SwiftPM` resource-bundle directories
    /// (`<Pkg>_<Target>.bundle`, HM-47 scope: "`SwiftPM` resource bundles
    /// into Resources"), copied whole into the resources directory
    /// (never flattened); sorted at construction.
    pub resource_bundles: Vec<String>,
    /// The synthesized-and-merged Info.plist.
    pub info_plist: InfoPlist,
    /// The layout the platform selects (HM-67): `ContentsTree` for
    /// macOS/Catalyst, `Flat` for the iOS family. Derived at
    /// construction — never set independently.
    pub layout: BundleLayout,
    /// The watchOS companion app embedded at `Watch/<name>.app` (HM-67):
    /// `Some` only on an iOS host, per [`BundlePlan::with_companion`]'s
    /// validation.
    pub companion: Option<Box<BundlePlan>>,
    /// The back-deployment Swift libraries (HM-67): repo-relative
    /// `.dylib` sources installed into the layout's frameworks directory
    /// (`Frameworks/` flat, `Contents/Frameworks/` in the tree), by
    /// basename.
    pub backdeploy_dylibs: Vec<String>,
    /// The embedded extensions (HM-68): `.appex` plans installed under
    /// the layout's `PlugIns` directory; sorted by bundle name at
    /// construction.
    pub extensions: Vec<Box<BundlePlan>>,
    /// The embedded App Clip (HM-68): the `<Name>.app` installed under
    /// `AppClips/` — `Some` only on an iOS host, one slot per app, per
    /// [`BundlePlan::with_app_clip`]'s validation.
    pub app_clip: Option<Box<BundlePlan>>,
    /// The embedded XPC services (HM-68): `<name>.xpc` service bundles
    /// installed under the layout's `XPCServices` directory; sorted by
    /// name at construction.
    pub xpc_services: Vec<Box<BundlePlan>>,
    /// The repo-relative build dir the bundle assembles into (HM-71 A2):
    /// the multi-platform planner sets one distinct dir per platform
    /// (`build/<platform>`), so a multi-platform target's products never
    /// share an output location. `None` keeps the phase-1 `build/`
    /// parent ([`assemble`](crate::assemble)'s default).
    pub build_dir: Option<String>,
}

impl BundlePlan {
    /// Lowers a canonical [`Target`] into a plan: the plist synthesizes
    /// from the target and `resources` sort deterministically.
    ///
    /// # Errors
    ///
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) for products without
    /// a `Contents` layout; [`BundleError::PlanInvalid`] (`HBR-0801`) for
    /// an empty name or an executable source that is not a valid
    /// repo-relative token; [`BundleError::PlistFileInvalid`]
    /// (`HBR-0811`) when the target carries an `INFOPLIST_FILE` setting
    /// (this root-free lowering cannot read the file — P2: never a silent
    /// skip; use [`BundlePlan::for_target_in_workspace`]).
    pub fn for_target(target: &Target, executable_source: impl Into<String>) -> BundleResult<Self> {
        if target.settings.contains_key("INFOPLIST_FILE") {
            return Err(BundleError::PlistFileInvalid {
                path: "<INFOPLIST_FILE setting>".to_owned(),
                detail: "the target carries INFOPLIST_FILE and this root-free lowering cannot                          read the file; lower it with BundlePlan::for_target_in_workspace,                          which reads the plist from the workspace root"
                    .to_owned(),
            });
        }
        let info_plist = InfoPlist::synthesized(target)?;
        Self::lower_plan(target, executable_source, info_plist)
    }

    /// Lowers a canonical [`Target`] into a plan from a workspace root:
    /// an `INFOPLIST_FILE` setting is read and parsed from
    /// `<workspace_root>/<INFOPLIST_FILE>` (a repo-relative token), the
    /// identity (when probed) supplies the `DT*` keys, and the merge runs
    /// at the documented precedence. Targets without the setting behave
    /// exactly like [`BundlePlan::for_target`] (plus the identity keys).
    ///
    /// # Errors
    ///
    /// [`BundleError::PlistFileInvalid`] (`HBR-0811`) when the
    /// `INFOPLIST_FILE` setting is not a repo-relative token, the file is
    /// unreadable, or its shape is outside the phase-1 subset;
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`),
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) as in
    /// [`BundlePlan::for_target`].
    pub fn for_target_in_workspace(
        target: &Target,
        executable_source: impl Into<String>,
        workspace_root: &Path,
        identity: Option<&BundleIdentity>,
    ) -> BundleResult<Self> {
        let mut plist_file_entries = BTreeMap::new();
        if let Some(relative) = target.settings.get("INFOPLIST_FILE") {
            let token = PathToken::new(relative).map_err(|_| BundleError::PlistFileInvalid {
                path: relative.clone(),
                detail: "INFOPLIST_FILE must be a repo-relative token".to_owned(),
            })?;
            let path = workspace_root.join(token.as_path());
            let bytes = std::fs::read(&path).map_err(|error| BundleError::PlistFileInvalid {
                path: relative.clone(),
                detail: format!("the file is unreadable: {error}"),
            })?;
            plist_file_entries = parse_info_plist_xml(&bytes).map_err(|error| match error {
                BundleError::PlistFileInvalid { detail, .. } => BundleError::PlistFileInvalid {
                    path: relative.clone(),
                    detail,
                },
                other => other,
            })?;
        }
        let info_plist =
            InfoPlist::synthesized_from_workspace(target, plist_file_entries, identity)?;
        Self::lower_plan(target, executable_source, info_plist)
    }

    /// The shared plan construction: sorted resources, the primary
    /// platform, the validated entry map.
    fn lower_plan(
        target: &Target,
        executable_source: impl Into<String>,
        info_plist: InfoPlist,
    ) -> BundleResult<Self> {
        let mut resources = target.resources.clone();
        resources.sort();
        let name = target.name.clone();
        let plan = BundlePlan::from_entries(
            name,
            target.product,
            target
                .primary_platform()
                .ok_or(BundleError::PlanInvalid {
                    detail: format!("target {} declares no platform to bundle for", target.name),
                })?
                .as_str()
                .to_owned(),
            target.min_os.clone(),
            executable_source,
            resources,
            info_plist.into_entries_map(),
        )?;
        Ok(plan)
    }

    /// Builds a plan from explicit fields (the importer/CLI path). The
    /// Info.plist entries are validated for the required set only at
    /// [`BundlePlan::validate`] (and at [`assemble`](crate::assemble)
    /// time), so partial entry maps can be built and completed later.
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) for an empty name or a
    /// non-token executable/resource path;
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) for products without
    /// a `Contents` layout.
    pub fn from_entries(
        name: impl Into<String>,
        product: Product,
        platform: impl Into<String>,
        min_os: impl Into<String>,
        executable_source: impl Into<String>,
        resources: Vec<String>,
        entries: BTreeMap<String, PlistEntry>,
    ) -> BundleResult<Self> {
        let name = name.into();
        if name.is_empty() {
            return Err(BundleError::PlanInvalid {
                detail: "the product name must not be empty".to_owned(),
            });
        }
        package_type(product)?;
        let executable_source = executable_source.into();
        PathToken::new(&executable_source).map_err(|_| BundleError::PlanInvalid {
            detail: format!("executable source {executable_source:?} is not a repo-relative token"),
        })?;
        let mut resources = resources;
        resources.sort();
        for resource in &resources {
            PathToken::new(resource).map_err(|_| BundleError::PlanInvalid {
                detail: format!("resource {resource:?} is not a repo-relative token"),
            })?;
        }
        let platform = platform.into();
        let layout = BundleLayout::for_platform_name(&platform)?;
        Ok(BundlePlan {
            name,
            product,
            platform,
            min_os: min_os.into(),
            executable_source,
            resources,
            resource_bundles: Vec::new(),
            info_plist: InfoPlist { entries },
            layout,
            companion: None,
            backdeploy_dylibs: Vec::new(),
            extensions: Vec::new(),
            app_clip: None,
            xpc_services: Vec::new(),
            build_dir: None,
        })
    }

    /// Replaces the bundle's build dir (HM-71 A2): the repo-relative
    /// parent directory the bundle assembles into
    /// (`build/<platform>`), distinct across a multi-platform target's
    /// plans so no two products share an output location.
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) when the dir is not a
    /// valid repo-relative token.
    pub fn with_build_dir(mut self, dir: impl Into<String>) -> BundleResult<Self> {
        let dir = dir.into();
        PathToken::new(&dir).map_err(|_| BundleError::PlanInvalid {
            detail: format!("build dir {dir:?} is not a repo-relative token"),
        })?;
        self.build_dir = Some(dir);
        Ok(self)
    }

    /// Replaces the `SwiftPM` resource-bundle directory list (HM-47): every
    /// entry must be a repo-relative `.bundle` token (the
    /// `<Pkg>_<Target>.bundle` `SwiftPM` record, `HBR-0816` otherwise); the
    /// list sorts at construction.
    ///
    /// # Errors
    ///
    /// [`BundleError::ResourceBundleInvalid`] (`HBR-0816`).
    pub fn with_resource_bundles(mut self, dirs: Vec<String>) -> BundleResult<Self> {
        for dir in &dirs {
            crate::embed::validate_resource_bundle_dir(dir)?;
        }
        let mut dirs = dirs;
        dirs.sort();
        self.resource_bundles = dirs;
        Ok(self)
    }

    /// Lowers a canonical [`Target`] into a plan for one destination
    /// (HM-67): the synthesized plist (as in
    /// [`BundlePlan::for_target_in_workspace`], with the same
    /// `INFOPLIST_FILE` handling) is then carried through the platform
    /// bundle policy — the destination-owned keys
    /// (`CFBundleSupportedPlatforms`, `DTPlatformName`, `MinimumOSVersion`,
    /// `UIDeviceFamily`, `UIRequiredDeviceCapabilities`) are replaced with
    /// the policy's per-destination values, so a simulator build spells
    /// `iPhoneSimulator` and carries no device-capabilities key. An
    /// `INFOPLIST_FILE` setting is read from `workspace_root` exactly as
    /// in [`BundlePlan::for_target_in_workspace`].
    ///
    /// # Errors
    ///
    /// [`BundleError::CompanionInvalid`] (`HBR-0817`) for the Mac
    /// Catalyst destination (HM-71 owns its bundle policy);
    /// [`BundleError::DeviceFamilyInvalid`] (`HBR-0818`) for an
    /// unparsable `TARGETED_DEVICE_FAMILY`; [`BundleError::PlistFileInvalid`]
    /// (`HBR-0811`), [`BundleError::ProductNotBundle`] (`HBR-0804`) and
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) as in the target paths.
    pub fn for_destination(
        target: &Target,
        destination: ModelDestination,
        executable_source: impl Into<String>,
        workspace_root: &Path,
        identity: Option<&BundleIdentity>,
    ) -> BundleResult<Self> {
        let policy = PlatformBundlePolicy::new(
            destination,
            target.min_os.clone(),
            target
                .settings
                .get("TARGETED_DEVICE_FAMILY")
                .map(String::as_str),
        )?;
        Self::lowered_for_policy(target, executable_source, workspace_root, identity, &policy)
    }

    /// Lowers a canonical [`Target`] into a plan for the Mac Catalyst
    /// destination (HM-71): the same destination-aware lowering as
    /// [`BundlePlan::for_destination`], with the Catalyst bundle policy —
    /// the `LSMinimumSystemVersion` consults the SDK-supplied
    /// [`CatalystVersionMap`] for the macOS row of the target's iOS
    /// deployment minimum (A3: SDK data, never a constant) and
    /// `MinimumOSVersion` keeps the iOS value. The Contents-tree layout
    /// follows the macOS-family convention.
    ///
    /// # Errors
    ///
    /// [`BundleError::CatalystVersionMapIncomplete`] (`HBR-0829`) when
    /// the map carries no row for the target's iOS deployment minimum;
    /// [`BundleError::DeviceFamilyInvalid`] (`HBR-0818`),
    /// [`BundleError::PlistFileInvalid`] (`HBR-0811`),
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) and
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) as in the target paths.
    pub fn for_catalyst(
        target: &Target,
        executable_source: impl Into<String>,
        workspace_root: &Path,
        identity: Option<&BundleIdentity>,
        version_map: &CatalystVersionMap,
    ) -> BundleResult<Self> {
        let policy = PlatformBundlePolicy::new_catalyst(
            ModelDestination::for_platform(Platform::Catalyst),
            target.min_os.clone(),
            target
                .settings
                .get("TARGETED_DEVICE_FAMILY")
                .map(String::as_str),
            version_map,
        )?;
        Self::lowered_for_policy(target, executable_source, workspace_root, identity, &policy)
    }

    /// The shared destination-aware lowering: the workspace plist read,
    /// the policy's platform-owned keys merged over the synthesized
    /// plist, the plan lowered and named after the policy's platform.
    fn lowered_for_policy(
        target: &Target,
        executable_source: impl Into<String>,
        workspace_root: &Path,
        identity: Option<&BundleIdentity>,
        policy: &PlatformBundlePolicy,
    ) -> BundleResult<Self> {
        let mut plist_file_entries = BTreeMap::new();
        if let Some(relative) = target.settings.get("INFOPLIST_FILE") {
            let token = PathToken::new(relative).map_err(|_| BundleError::PlistFileInvalid {
                path: relative.clone(),
                detail: "INFOPLIST_FILE must be a repo-relative token".to_owned(),
            })?;
            let path = workspace_root.join(token.as_path());
            let bytes = std::fs::read(&path).map_err(|error| BundleError::PlistFileInvalid {
                path: relative.clone(),
                detail: format!("the file is unreadable: {error}"),
            })?;
            plist_file_entries = parse_info_plist_xml(&bytes).map_err(|error| match error {
                BundleError::PlistFileInvalid { detail, .. } => BundleError::PlistFileInvalid {
                    path: relative.clone(),
                    detail,
                },
                other => other,
            })?;
        }
        let info_plist =
            InfoPlist::synthesized_from_workspace(target, plist_file_entries, identity)?
                .with_platform_keys(policy.plist_entries());
        let mut plan = Self::lower_plan(target, executable_source, info_plist)?;
        plan.platform = policy.destination().platform.as_str().into();
        Ok(plan)
    }
}

/// One platform's slice of a multi-platform target's bundle plan (HM-71
/// A2): the canonical platform, the distinct build dir the bundle
/// assembles into (`build/<platform>`), and the per-platform plan.
#[derive(Clone, Debug)]
pub struct PlatformBundlePlan {
    /// The canonical platform this plan bundles for (one entry per
    /// supported platform, in `Target::multi_platform_set` order).
    pub platform: Platform,
    /// The repo-relative build dir this platform's bundle assembles into
    /// — distinct across the plan set, so no two products collide.
    pub build_dir: String,
    /// The per-platform bundle plan (the executable source rides the
    /// platform's link output convention `build/<platform>/bin/<name>`).
    pub plan: BundlePlan,
}

/// The per-platform collision guard (`HBR-0828`): two slices deriving
/// the same (build dir, bundle dir) pair refuse, never overwrite each
/// other's product.
pub(crate) fn refuse_platform_plan_collisions(plans: &[PlatformBundlePlan]) -> BundleResult<()> {
    for (index, slice) in plans.iter().enumerate() {
        for previous in &plans[..index] {
            if previous.build_dir == slice.build_dir
                && previous.plan.app_dir_name() == slice.plan.app_dir_name()
            {
                return Err(BundleError::PlatformPlanCollision {
                    detail: format!(
                        "the {} and {} products both assemble at {}/{}",
                        previous.platform.as_str(),
                        slice.platform.as_str(),
                        slice.build_dir,
                        slice.plan.app_dir_name(),
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Plans one bundle per supported platform (HM-71 A2): the planner
/// consults [`Target::multi_platform_set`] (the declared platforms,
/// duplicates collapsed, the `SUPPORTS_MACCATALYST` expansion) and
/// lowers the target once per platform — each plan carries its own
/// destination, its own executable source (`build/<platform>/bin/<name>`,
/// the platform's link output) and its own `build/<platform>/` bundle
/// dir, so the per-platform products never share an output location.
/// The Catalyst slice consults the SDK-supplied [`CatalystVersionMap`]
/// for its `LSMinimumSystemVersion` (A3) — `None` or an unrecorded
/// minimum refuses `HBR-0829`, never a constant guess.
///
/// # Errors
///
/// [`BundleError::PlanInvalid`] (`HBR-0801`) when the target declares
/// no platform to bundle for or a build dir is not a repo-relative
/// token; [`BundleError::PlatformPlanCollision`] (`HBR-0828`) when two
/// slices derive the same output location (a defensive guard — the
/// canonical platform names are distinct);
/// [`BundleError::CatalystVersionMapIncomplete`] (`HBR-0829`) on the
/// missing Catalyst row; the destination-aware plan errors as in
/// [`BundlePlan::for_destination`].
///
/// # Panics
///
/// Never: the per-platform destinations are the model's total
/// `Destination::for_platform` consult and the plist synthesis
/// constructs only from recorded data.
pub fn bundle_plans_per_platform(
    target: &Target,
    version_map: Option<&CatalystVersionMap>,
    workspace_root: &Path,
) -> BundleResult<Vec<PlatformBundlePlan>> {
    let set = target.multi_platform_set();
    if set.is_empty() {
        return Err(BundleError::PlanInvalid {
            detail: format!("target {} declares no platform to bundle for", target.name),
        });
    }
    let mut plans: Vec<PlatformBundlePlan> = Vec::with_capacity(set.len());
    for platform in &set {
        let slice = Target {
            platforms: vec![*platform],
            ..target.clone()
        };
        let executable_source = format!("build/{}/bin/{}", platform.as_str(), target.name);
        let plan = if *platform == Platform::Catalyst {
            let map = version_map.ok_or_else(|| BundleError::CatalystVersionMapIncomplete {
                detail: "no SDK-supplied map was probed; the Catalyst \
                         LSMinimumSystemVersion has no SDK-data answer"
                    .to_owned(),
            })?;
            BundlePlan::for_catalyst(&slice, executable_source, workspace_root, None, map)?
        } else {
            BundlePlan::for_destination(
                &slice,
                ModelDestination::for_platform(*platform),
                executable_source,
                workspace_root,
                None,
            )?
        };
        let build_dir = format!("build/{}", platform.as_str());
        let plan = plan.with_build_dir(&build_dir)?;
        plans.push(PlatformBundlePlan {
            platform: *platform,
            build_dir,
            plan,
        });
    }
    refuse_platform_plan_collisions(&plans)?;
    Ok(plans)
}

impl InfoPlist {
    /// Replaces the platform-owned plist keys with `entries` (the
    /// destination-aware path): each owned key is removed first, so a
    /// simulator build drops the device-only
    /// `UIRequiredDeviceCapabilities` the target-path synthesis wrote.
    #[must_use]
    pub(crate) fn with_platform_keys(mut self, entries: BTreeMap<String, PlistEntry>) -> Self {
        for key in PLATFORM_OWNED_PLIST_KEYS {
            self.entries.remove(key);
        }
        for (key, value) in entries {
            self.entries.insert(key, value);
        }
        self
    }
}

/// The deployment-minimum and platform-specific keys of one target's
/// primary platform (HM-67): macOS and Catalyst carry
/// `LSMinimumSystemVersion`; the iOS family carries `MinimumOSVersion`
/// plus the platform keys derived from the generic device destination
/// (the destination-aware constructor replaces them per destination).
///
/// # Errors
///
/// [`BundleError::DeviceFamilyInvalid`] (`HBR-0818`) for an unparsable
/// `TARGETED_DEVICE_FAMILY`; [`BundleError::PlanInvalid`] (`HBR-0801`)
/// when the generic destination derivation fails.
fn insert_platform_keys(
    entries: &mut BTreeMap<String, PlistEntry>,
    platform: Platform,
    target: &Target,
) -> BundleResult<()> {
    match platform {
        Platform::MacOs | Platform::Catalyst => {
            entries.insert(
                "LSMinimumSystemVersion".to_owned(),
                PlistEntry::String(target.min_os.clone()),
            );
            Ok(())
        }
        Platform::Ios | Platform::TvOs | Platform::WatchOs | Platform::VisionOs => {
            entries.insert(
                "MinimumOSVersion".to_owned(),
                PlistEntry::String(target.min_os.clone()),
            );
            let family = if let Some(value) = target.settings.get("TARGETED_DEVICE_FAMILY") {
                parse_device_family(value)?
            } else {
                let default = crate::platform::default_targeted_device_family(platform);
                parse_device_family(default).expect("the platform default parses")
            };
            entries.insert("UIDeviceFamily".to_owned(), family);
            let destination =
                ModelDestination::generic(platform).map_err(|error| BundleError::PlanInvalid {
                    detail: error.to_string(),
                })?;
            entries.insert(
                "DTPlatformName".to_owned(),
                PlistEntry::String(dt_platform_name(destination).to_owned()),
            );
            entries.insert(
                "CFBundleSupportedPlatforms".to_owned(),
                PlistEntry::Array(vec![supported_platforms_key(destination).to_owned()]),
            );
            entries.insert(
                "UIRequiredDeviceCapabilities".to_owned(),
                PlistEntry::Array(vec![device_capabilities_arch(platform).as_str().to_owned()]),
            );
            Ok(())
        }
    }
}

impl BundlePlan {
    /// Embeds a watchOS companion app (HM-67): the companion plan must be
    /// an `Application`-shaped watchOS bundle with no companion of its
    /// own, and the host must be an iOS application — anything else fails
    /// closed with `HBR-0817`. The companion installs at
    /// `Watch/<companion.app>` (the Xcode companion layout).
    ///
    /// # Errors
    ///
    /// [`BundleError::CompanionInvalid`] for a non-iOS host, a non-iOS
    /// application host product, a non-watchOS companion platform, a
    /// non-application companion, or an already-nested companion.
    pub fn with_companion(mut self, companion: BundlePlan) -> BundleResult<Self> {
        let refuse = |detail| BundleError::CompanionInvalid { detail };
        if self.platform != "ios" {
            return Err(refuse(format!(
                "the host platform is {:?}; a watch companion embeds only into an iOS app",
                self.platform
            )));
        }
        if self.product != Product::Application {
            let product = self.product;
            return Err(refuse(format!(
                "the host product is {product}; a watch companion embeds only into an \
                 application"
            )));
        }
        if companion.platform != "watchos" {
            return Err(refuse(format!(
                "the companion platform is {:?}; a companion is a watchOS app",
                companion.platform
            )));
        }
        if companion.product != Product::Application {
            let product = companion.product;
            return Err(refuse(format!(
                "the companion product is {product}; a companion is an application"
            )));
        }
        if self.companion.is_some() {
            return Err(refuse(
                "the host already embeds a companion; one slot per app".to_owned(),
            ));
        }
        if companion.companion.is_some() {
            return Err(refuse(
                "the companion carries its own companion; companions do not nest".to_owned(),
            ));
        }
        self.companion = Some(Box::new(companion));
        Ok(self)
    }

    /// Sets the back-deployment Swift libraries (HM-67): every path must
    /// be a repo-relative `.dylib` token (the staged toolchain dylib,
    /// `HBR-0819` otherwise); the list sorts at construction.
    ///
    /// # Errors
    ///
    /// [`BundleError::BackdeployDylibInvalid`] for a non-token path or a
    /// non-`.dylib` suffix.
    pub fn with_backdeploy_dylibs(mut self, dylibs: Vec<String>) -> BundleResult<Self> {
        for dylib in &dylibs {
            let token = PathToken::new(dylib).map_err(|_| BundleError::BackdeployDylibInvalid {
                detail: format!("the path {dylib:?} is not a repo-relative token"),
            })?;
            if Path::new(dylib).extension().and_then(|e| e.to_str()) != Some("dylib") {
                return Err(BundleError::BackdeployDylibInvalid {
                    detail: format!(
                        "the path {token} does not end in .dylib; a back-deployment library \
                         is a dylib file"
                    ),
                });
            }
        }
        let mut dylibs = dylibs;
        dylibs.sort();
        self.backdeploy_dylibs = dylibs;
        Ok(self)
    }

    /// Embeds an extension (HM-68): the embed must be an
    /// `AppExtension`-shaped bundle on the host's platform carrying no
    /// embeds of its own, its `CFBundleIdentifier` must be prefixed by
    /// the host's (A2, fail-closed), and the host must be an application.
    /// The extension installs at the layout's `PlugIns` directory
    /// (`Contents/PlugIns/` in the tree, `PlugIns/` flat); the list sorts
    /// by bundle name at construction.
    ///
    /// # Errors
    ///
    /// [`BundleError::ExtensionInvalid`] (`HBR-0820`) for a refused
    /// shape; [`BundleError::IdentifierPrefixInvalid`] (`HBR-0822`) when
    /// the prefix rule fails.
    pub fn with_extension(mut self, extension: BundlePlan) -> BundleResult<Self> {
        crate::extension::validate_extension_embed(self.product, &self.platform, &extension)?;
        crate::extension::validate_identifier_prefix(
            crate::extension::bundle_identifier_of(self.info_plist.entries()),
            crate::extension::bundle_identifier_of(extension.info_plist.entries()),
        )?;
        self.extensions.push(Box::new(extension));
        self.extensions.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(self)
    }

    /// Embeds the App Clip (HM-68): the clip must be an
    /// `Application`-shaped iOS bundle on an iOS application host, its
    /// identifier must be prefixed by the host's (the documented App Clip
    /// identifier rule), and the host must carry no clip yet — one slot
    /// per app. The clip installs at `AppClips/<clip>.app`.
    ///
    /// # Errors
    ///
    /// [`BundleError::AppClipInvalid`] (`HBR-0823`) for a refused shape
    /// or a second slot; [`BundleError::IdentifierPrefixInvalid`]
    /// (`HBR-0822`) when the prefix rule fails.
    pub fn with_app_clip(mut self, clip: BundlePlan) -> BundleResult<Self> {
        crate::extension::validate_app_clip_embed(self.product, &self.platform, &clip)?;
        if self.app_clip.is_some() {
            return Err(BundleError::AppClipInvalid {
                detail: "the host already embeds an App Clip; one slot per app".to_owned(),
            });
        }
        crate::extension::validate_identifier_prefix(
            crate::extension::bundle_identifier_of(self.info_plist.entries()),
            crate::extension::bundle_identifier_of(clip.info_plist.entries()),
        )?;
        self.app_clip = Some(Box::new(clip));
        Ok(self)
    }

    /// Embeds an XPC service (HM-68): the service must be a
    /// `Bundle`-shaped bundle on the host's platform carrying no embeds
    /// of its own, and the host must be an application. The service
    /// installs at the layout's `XPCServices` directory
    /// (`Contents/XPCServices/<name>.xpc` in the tree,
    /// `XPCServices/<name>.xpc` flat); the list sorts by name at
    /// construction.
    ///
    /// # Errors
    ///
    /// [`BundleError::XpcServiceInvalid`] (`HBR-0824`) for a refused
    /// shape.
    pub fn with_xpc_service(mut self, service: BundlePlan) -> BundleResult<Self> {
        crate::extension::validate_xpc_service_embed(self.product, &self.platform, &service)?;
        self.xpc_services.push(Box::new(service));
        self.xpc_services.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(self)
    }

    /// Names the extension point (HM-68): consults the catalog
    /// (`HBR-0821` canary for an unknown identifier) and synthesizes the
    /// `NSExtension` dict into the plan's plist — the catalog is the
    /// source of truth, so a generated `NSExtension` replaces any
    /// `NSExtension` the `INFOPLIST_FILE` tier carried (additional
    /// attributes ride the file's other keys). Only an
    /// `AppExtension`-shaped plan names a point.
    ///
    /// # Errors
    ///
    /// [`BundleError::ExtensionInvalid`] (`HBR-0820`) when the plan is
    /// not an extension; [`BundleError::ExtensionPointUnknown`]
    /// (`HBR-0821`) for an identifier outside the catalog.
    pub fn with_extension_point(mut self, identifier: &str) -> BundleResult<Self> {
        if self.product != Product::AppExtension {
            return Err(BundleError::ExtensionInvalid {
                detail: format!(
                    "the product is {}; only an AppExtension plan names an extension point",
                    self.product
                ),
            });
        }
        let point = crate::extension::extension_point(identifier)?;
        for (key, value) in crate::extension::nsextension_entries(point) {
            self.info_plist.entries.insert(key, value);
        }
        Ok(self)
    }

    /// The tree-relative executable tokens the mode normalization pins to
    /// `0755` (A4): the plan's own executable at its layout position plus
    /// every embedded bundle's executable inside its install directory
    /// (the `Watch/` companion, the `PlugIns/` extensions, the
    /// `AppClips/` App Clip and the `XPCServices/` services).
    #[must_use]
    pub fn executable_tokens(&self) -> Vec<String> {
        let mut tokens = vec![match self.layout {
            BundleLayout::ContentsTree => format!("Contents/MacOS/{}", self.name),
            BundleLayout::Flat => self.name.clone(),
        }];
        let embeds_root = |dir: &str| match self.layout {
            BundleLayout::ContentsTree => format!("Contents/{dir}"),
            BundleLayout::Flat => dir.to_owned(),
        };
        if let Some(companion) = &self.companion {
            let dir = crate::platform::companion_install_dir(&self.platform).unwrap_or("Watch");
            for token in companion.executable_tokens() {
                tokens.push(format!("{dir}/{}/{token}", companion.app_dir_name()));
            }
        }
        for extension in &self.extensions {
            // The registry consult (HM-70 A1): the embed directory is
            // the record's install column (AppExtension: `PlugIns`).
            let dir = crate::product::install_dir(extension.product).unwrap_or("PlugIns");
            let plugins = embeds_root(dir);
            for token in extension.executable_tokens() {
                tokens.push(format!("{plugins}/{}/{token}", extension.app_dir_name()));
            }
        }
        if let Some(clip) = &self.app_clip {
            for token in clip.executable_tokens() {
                tokens.push(format!("AppClips/{}/{token}", clip.app_dir_name()));
            }
        }
        let services = embeds_root("XPCServices");
        for service in &self.xpc_services {
            for token in service.executable_tokens() {
                tokens.push(format!("{services}/{}.xpc/{token}", service.name));
            }
        }
        tokens
    }

    /// The bundle directory name (`HelloApp.app`, `HelloWidget.appex`).
    ///
    /// # Panics
    ///
    /// Only for a plan constructed directly with a non-bundle product
    /// (construction paths validate through
    /// [`BundleError::ProductNotBundle`] first).
    #[must_use]
    pub fn app_dir_name(&self) -> String {
        // The registry consult (HM-70 A1): the wrapper extension is a
        // product-type record column.
        let extension = crate::product::wrapper_extension(self.product)
            .unwrap_or_else(|error| unreachable!("non-bundle products are rejected at                                                      construction: {error}"));
        format!("{}.{}", self.name, extension)
    }

    /// The `PkgInfo` contents (`"<CFBundlePackageType>????\n"`, the 8-byte
    /// Apple signature plus a trailing newline): `APPL????` for
    /// application-shaped products, `FMWK????` for frameworks, `BNDL????`
    /// for loadable bundles and test bundles.
    ///
    /// # Panics
    ///
    /// Only for a plan constructed directly with a non-bundle product
    /// (construction paths validate through
    /// [`BundleError::ProductNotBundle`] first, as in
    /// [`BundlePlan::app_dir_name`]).
    #[must_use]
    pub fn pkg_info(&self) -> String {
        let kind = match package_type(self.product) {
            Ok(kind) => kind,
            Err(error) => unreachable!("plan construction validates the product: {error}"),
        };
        format!("{kind}????\n")
    }

    /// Validates the plan end-to-end: bundle-shaped product, executable
    /// and resource paths, resource-bundle directories (HM-47), and the
    /// required Info.plist keys (A2).
    ///
    /// # Errors
    ///
    /// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`),
    /// [`BundleError::PlanInvalid`] (`HBR-0801`),
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) or
    /// [`BundleError::ResourceBundleInvalid`] (`HBR-0816`).
    pub fn validate(&self) -> BundleResult<()> {
        package_type(self.product)?;
        PathToken::new(&self.executable_source).map_err(|_| BundleError::PlanInvalid {
            detail: format!(
                "executable source {:?} is not a repo-relative token",
                self.executable_source
            ),
        })?;
        for resource in &self.resources {
            PathToken::new(resource).map_err(|_| BundleError::PlanInvalid {
                detail: format!("resource {resource:?} is not a repo-relative token"),
            })?;
        }
        for bundle in &self.resource_bundles {
            crate::embed::validate_resource_bundle_dir(bundle)?;
        }
        for dylib in &self.backdeploy_dylibs {
            let token = PathToken::new(dylib).map_err(|_| BundleError::BackdeployDylibInvalid {
                detail: format!("the path {dylib:?} is not a repo-relative token"),
            })?;
            if Path::new(dylib).extension().and_then(|e| e.to_str()) != Some("dylib") {
                return Err(BundleError::BackdeployDylibInvalid {
                    detail: format!(
                        "the path {token} does not end in .dylib; a back-deployment library \
                         is a dylib file"
                    ),
                });
            }
        }
        if let Some(companion) = &self.companion {
            // The same refusals with_companion enforces, re-checked so a
            // hand-built plan cannot bypass the builder.
            if self.platform != "ios" {
                return Err(BundleError::CompanionInvalid {
                    detail: format!(
                        "the host platform is {:?}; a watch companion embeds only into an \
                         iOS app",
                        self.platform
                    ),
                });
            }
            if companion.platform != "watchos" || companion.companion.is_some() {
                return Err(BundleError::CompanionInvalid {
                    detail: "a companion is a flat watchOS app; companions do not nest".to_owned(),
                });
            }
            companion.validate()?;
        }
        crate::extension::validate_embeds(self)?;
        // The registry consult (HM-70 A1): the required key set is the
        // product-type record column (the universal six for wrapped
        // products, parity-checked in tests/hm70_pins.rs).
        let required = crate::product::required_plist_keys(self.product);
        self.info_plist.validate_against(required)
    }
}

impl InfoPlist {
    /// Consumes the plist into its entry map (the [`BundlePlan`]
    /// construction path).
    fn into_entries_map(self) -> BTreeMap<String, PlistEntry> {
        self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_model::Platform;

    #[test]
    fn synthesis_fills_derivable_keys_and_settings_ride_through() {
        let target = Target {
            name: "HelloApp".to_owned(),
            product: Product::Application,
            platforms: vec![Platform::MacOs],
            headers: Vec::new(),
            phases: Vec::new(),
            build_rules: Vec::new(),
            provenance: None,
            min_os: "13.0".to_owned(),
            sources: Vec::new(),
            resources: Vec::new(),
            deps: Vec::new(),
            settings: BTreeMap::from([
                (
                    "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                    "dev.elcoosp.hello".to_owned(),
                ),
                ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ]),
        };
        let plist = InfoPlist::synthesized(&target).expect("synthesizes");
        let entries = plist.entries();
        assert_eq!(
            entries.get("CFBundleExecutable"),
            Some(&PlistEntry::String("HelloApp".to_owned()))
        );
        assert_eq!(
            entries.get("CFBundlePackageType"),
            Some(&PlistEntry::String("APPL".to_owned()))
        );
        assert_eq!(
            entries.get("CFBundleIdentifier"),
            Some(&PlistEntry::String("dev.elcoosp.hello".to_owned()))
        );
        assert_eq!(
            entries.get("CFBundleShortVersionString"),
            Some(&PlistEntry::String("1.2.0".to_owned()))
        );
        assert_eq!(
            entries.get("CFBundleVersion"),
            Some(&PlistEntry::String("1".to_owned())),
            "CURRENT_PROJECT_VERSION defaults to the Xcode default"
        );
        assert_eq!(plist.missing_required_keys(), Vec::<String>::new());
    }

    #[test]
    fn non_bundle_products_fail_closed() {
        let target = Target {
            name: "Core".to_owned(),
            product: Product::StaticLib,
            platforms: vec![Platform::MacOs],
            headers: Vec::new(),
            phases: Vec::new(),
            build_rules: Vec::new(),
            provenance: None,
            min_os: "13.0".to_owned(),
            sources: Vec::new(),
            resources: Vec::new(),
            deps: Vec::new(),
            settings: BTreeMap::new(),
        };
        let error = InfoPlist::synthesized(&target).expect_err("static lib has no Contents");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0804");
    }

    #[test]
    fn merge_overrides_win_and_required_keys_stay_visible() {
        let base = InfoPlist::from_entries(BTreeMap::from([
            (
                "CFBundleExecutable".to_owned(),
                PlistEntry::String("HelloApp".to_owned()),
            ),
            (
                "CFBundleName".to_owned(),
                PlistEntry::String("HelloApp".to_owned()),
            ),
        ]));
        let merged = base.merged(BTreeMap::from([(
            "CFBundleName".to_owned(),
            PlistEntry::String("Renamed".to_owned()),
        )]));
        assert_eq!(
            merged.entries().get("CFBundleName"),
            Some(&PlistEntry::String("Renamed".to_owned()))
        );
        let missing = merged.missing_required_keys();
        assert!(missing.contains(&"CFBundleVersion".to_owned()));
        assert!(missing.contains(&"CFBundleIdentifier".to_owned()));
    }

    #[test]
    fn app_dir_names_follow_the_product_suffixes() {
        let plan_for = |product| {
            BundlePlan::from_entries(
                "Demo",
                product,
                "macos",
                "13.0",
                "build/bin/Demo",
                Vec::new(),
                BTreeMap::new(),
            )
            .expect("plan")
            .app_dir_name()
        };
        assert_eq!(plan_for(Product::Application), "Demo.app");
        assert_eq!(plan_for(Product::Framework), "Demo.framework");
        assert_eq!(plan_for(Product::Bundle), "Demo.bundle");
        assert_eq!(plan_for(Product::TestBundle), "Demo.xctest");
    }

    #[test]
    fn the_platform_plan_collision_guard_refuses_hbr_0828() {
        let plan = || {
            BundlePlan::from_entries(
                "Demo",
                Product::Application,
                "macos",
                "13.0",
                "build/bin/Demo",
                Vec::new(),
                BTreeMap::new(),
            )
            .expect("plan")
        };
        let colliding = vec![
            PlatformBundlePlan {
                platform: Platform::Ios,
                build_dir: "build/ios".to_owned(),
                plan: plan(),
            },
            PlatformBundlePlan {
                platform: Platform::MacOs,
                build_dir: "build/ios".to_owned(),
                plan: plan(),
            },
        ];
        let error = refuse_platform_plan_collisions(&colliding)
            .expect_err("two products in one build dir collide");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0828");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("the ios and macos products"),
            "the refusal names both colliding platforms"
        );
        let distinct = vec![PlatformBundlePlan {
            platform: Platform::Ios,
            build_dir: "build/ios".to_owned(),
            plan: plan(),
        }];
        refuse_platform_plan_collisions(&distinct).expect("one plan never collides");
    }
}
