//! The [`BundlePlan`] and the [`InfoPlist`] synthesis/merge
//! (docs/ARCHITECTURE.md §12 HM-11): the canonical `Contents` layout inputs
//! lowered FROM the [`hbr_model::Target`], with the phase-1 required Info.plist
//! key set validated in one pass (A2).

use std::collections::BTreeMap;

use hbr_fs::PathToken;
use hbr_model::{Product, Target};

use crate::error::{BundleError, BundleResult};
use crate::plist::{PlistEntry, render_canonical};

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

/// The `CFBundlePackageType` per bundle-shaped product (§5.6): `APPL` for
/// application-style bundles, `FMWK` for frameworks, `BNDL` for loadable
/// bundles and test bundles. Static and dynamic libraries carry no
/// `Contents` layout and fail closed with `HBR-0804`.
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
    /// values `1.0`/`1` when absent), and every other `INFOPLIST_KEY_*`
    /// setting rides through as a string entry.
    ///
    /// # Errors
    ///
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`) when the product has
    /// no `Contents` layout (static/dynamic libraries in phase 1).
    pub fn synthesized(target: &Target) -> BundleResult<Self> {
        let package_type = package_type(target.product)?;
        let mut entries = BTreeMap::new();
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
        for (setting, value) in &target.settings {
            let Some(key) = setting.strip_prefix("INFOPLIST_KEY_") else {
                continue;
            };
            entries.insert(key.to_owned(), PlistEntry::String(value.clone()));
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

/// The assembly plan for one bundle-shaped product (§12 HM-11): what goes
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
    /// repo-relative token.
    pub fn for_target(target: &Target, executable_source: impl Into<String>) -> BundleResult<Self> {
        let info_plist = InfoPlist::synthesized(target)?;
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
            info_plist: InfoPlist { entries },
        })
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

    /// Validates the plan end-to-end: bundle-shaped product, executable
    /// and resource paths, and the required Info.plist keys (A2).
    ///
    /// # Errors
    ///
    /// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`),
    /// [`BundleError::PlanInvalid`] (`HBR-0801`) or
    /// [`BundleError::ProductNotBundle`] (`HBR-0804`).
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
