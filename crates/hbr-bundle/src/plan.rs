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
use hbr_model::{Product, Target};

use crate::error::{BundleError, BundleResult};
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
/// for loadable bundles and test bundles. Static and dynamic libraries
/// carry no `Contents` layout and fail closed with `HBR-0804`.
fn package_type(product: Product) -> BundleResult<&'static str> {
    match product {
        Product::Application | Product::AppExtension => Ok("APPL"),
        Product::Framework => Ok("FMWK"),
        Product::Bundle | Product::TestBundle => Ok("BNDL"),
        // Non-bundle products fail closed; the product set is
        // non_exhaustive (HM-18), so new kinds reject here until their
        // owning milestone teaches the bundle stage about them.
        _ => Err(BundleError::ProductNotBundle {
            product: product.to_string(),
        }),
    }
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
        // INFOPLIST_KEY_* settings ride through as string entries.
        for (setting, value) in &target.settings {
            let Some(key) = setting.strip_prefix("INFOPLIST_KEY_") else {
                continue;
            };
            entries.insert(key.to_owned(), PlistEntry::String(value.clone()));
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
        entries.insert(
            "LSMinimumSystemVersion".to_owned(),
            PlistEntry::String(target.min_os.clone()),
        );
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
        let missing = self.missing_required_keys();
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
/// into `build/<Name>.app/Contents`, where the linked executable comes
/// from and which resources ride along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundlePlan {
    /// The product (bundle) name — also the executable's name under
    /// `Contents/MacOS`.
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
    /// Repo-relative resource paths, copied to `Contents/Resources/<rel>`;
    /// sorted at construction.
    pub resources: Vec<String>,
    /// Repo-relative `SwiftPM` resource-bundle directories
    /// (`<Pkg>_<Target>.bundle`, HM-47 scope: "`SwiftPM` resource bundles
    /// into Resources"), copied whole into
    /// `Contents/Resources/<basename>` (never flattened); sorted at
    /// construction.
    pub resource_bundles: Vec<String>,
    /// The synthesized-and-merged Info.plist.
    pub info_plist: InfoPlist,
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
        Ok(BundlePlan {
            name,
            product,
            platform: platform.into(),
            min_os: min_os.into(),
            executable_source,
            resources,
            resource_bundles: Vec::new(),
            info_plist: InfoPlist { entries },
        })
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

    /// The bundle directory name (`HelloApp.app`).
    ///
    /// # Panics
    ///
    /// Only for a plan constructed directly with a non-bundle product
    /// (construction paths validate through
    /// [`BundleError::ProductNotBundle`] first).
    #[must_use]
    pub fn app_dir_name(&self) -> String {
        match self.product {
            Product::Application | Product::AppExtension => format!("{}.app", self.name),
            Product::Framework => format!("{}.framework", self.name),
            Product::Bundle => format!("{}.bundle", self.name),
            Product::TestBundle => format!("{}.xctest", self.name),
            _ => unreachable!("non-bundle products are rejected at construction"),
        }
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
        self.info_plist.validate()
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
}
