//! The platform bundle policy (HM-67): the data-driven tables that lower
//! one [`Destination`](hbr_model::Destination) into the bundle shapes the
//! iOS family needs — the flat vs `Contents` layout decision, the
//! platform-specific Info.plist keys (`UIDeviceFamily`,
//! `MinimumOSVersion`, `UIRequiredDeviceCapabilities`,
//! `CFBundleSupportedPlatforms`, `DTPlatformName`), the frameworks
//! directory and the watch-companion install directory.
//!
//! Every table is data (the HM-67 risk mitigation: "per-platform plist
//! rules are numerous — data-driven tables from SDK settings"); nothing
//! is host- or clock-derived. The device/simulator distinction rides the
//! [`Destination`], so one policy consult covers both. Mac Catalyst's
//! bundle policy is HM-71's row and refuses typed here (`HBR-0817`
//! family conventions: unknown and unowned inputs never guess).

use std::collections::BTreeMap;

use hbr_model::{Arch, CatalystVersionMap, Destination, Environment, Platform};

use crate::error::{BundleError, BundleResult};
use crate::plist::PlistEntry;

/// The bundle layout a platform assembles into (HM-67 A4: "iOS bundles
/// are flat and contain no macOS-style Contents tree").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleLayout {
    /// The macOS/Catalyst `Contents/{MacOS,Resources}` tree.
    ContentsTree,
    /// The iOS-family flat layout: the executable, `Info.plist`,
    /// `PkgInfo`, resources and `Frameworks/` all sit at the bundle root.
    Flat,
}

impl BundleLayout {
    /// The layout for one canonical platform.
    #[must_use]
    pub const fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::MacOs | Platform::Catalyst => BundleLayout::ContentsTree,
            Platform::Ios | Platform::TvOs | Platform::WatchOs | Platform::VisionOs => {
                BundleLayout::Flat
            }
        }
    }

    /// The layout for one canonical platform name (`Platform::from_name`
    /// resolution; an unknown name is the caller's plan error, so the
    /// caller validates before consulting).
    ///
    /// # Errors
    ///
    /// [`BundleError::PlanInvalid`] when the name is not a canonical
    /// platform name.
    pub fn for_platform_name(name: &str) -> BundleResult<Self> {
        let platform = Platform::from_name(name).map_err(|error| BundleError::PlanInvalid {
            detail: error.to_string(),
        })?;
        Ok(Self::for_platform(platform))
    }
}

/// The `CFBundleSupportedPlatforms` / `DTPlatformName` SDK spellings per
/// (platform, environment) — the values a real SDK's `SDK_DIR`/
/// `SUPPORTED_PLATFORMS` carry. Catalyst rides the macOS table (its
/// bundle policy is HM-71's row; the Destination constructor refuses the
/// unadmitted pairs anyway).
fn sdk_spelling(destination: Destination) -> &'static str {
    destination.sdk_name()
}

/// The `DTPlatformName` value per destination (`"iphoneos"`,
/// `"iphonesimulator"`, …; macOS spells it `"macos"`).
#[must_use]
pub fn dt_platform_name(destination: Destination) -> &'static str {
    match (destination.platform, destination.environment) {
        (Platform::MacOs, _) => "macos",
        _ => sdk_spelling(destination),
    }
}

/// The `CFBundleSupportedPlatforms` value per destination. Catalyst rides
/// the macOS spelling (`Destination::new` refuses every unadmitted pair,
/// so the catch-all arm is only reached by admitted inputs).
#[must_use]
pub fn supported_platforms_key(destination: Destination) -> &'static str {
    match (destination.platform, destination.environment) {
        (Platform::Ios, Environment::Device) => "iPhoneOS",
        (Platform::Ios, Environment::Simulator) => "iPhoneSimulator",
        (Platform::TvOs, Environment::Device) => "AppleTVOS",
        (Platform::TvOs, Environment::Simulator) => "AppleTVSimulator",
        (Platform::WatchOs, Environment::Device) => "WatchOS",
        (Platform::WatchOs, Environment::Simulator) => "WatchSimulator",
        (Platform::VisionOs, Environment::Device) => "XROS",
        (Platform::VisionOs, Environment::Simulator) => "XRSimulator",
        _ => "MacOSX",
    }
}

/// The default `TARGETED_DEVICE_FAMILY` per platform (`""` = macOS and
/// Catalyst carry no `UIDeviceFamily` key). The setting overrides the
/// default when present.
#[must_use]
pub fn default_targeted_device_family(platform: Platform) -> &'static str {
    match platform {
        Platform::Ios => "1,2",
        Platform::TvOs => "3",
        Platform::WatchOs => "4",
        Platform::VisionOs => "6",
        Platform::MacOs | Platform::Catalyst => "",
    }
}

/// The `UIRequiredDeviceCapabilities` arch for a DEVICE build per
/// platform — the destination's primary device arch from the HM-66
/// derivation table (`watchos` → `arm64_32`, the rest `arm64`).
#[must_use]
pub fn device_capabilities_arch(platform: Platform) -> Arch {
    Destination::generic(platform).map_or(Arch::Arm64, |destination| destination.archs()[0])
}

/// Parses a `TARGETED_DEVICE_FAMILY` setting value (`"1,2"`) into the
/// `UIDeviceFamily` integer array. Unparsable components fail closed
/// with `HBR-0818` (typed, never a silent coercion).
///
/// # Errors
///
/// [`BundleError::DeviceFamilyInvalid`] for an empty value or a
/// non-numeric component.
pub fn parse_device_family(value: &str) -> BundleResult<PlistEntry> {
    if value.trim().is_empty() {
        return Err(BundleError::DeviceFamilyInvalid {
            detail: "the value must not be empty".to_owned(),
        });
    }
    let mut family = Vec::new();
    for component in value.split(',') {
        let component = component.trim();
        let parsed = component
            .parse::<i64>()
            .map_err(|_| BundleError::DeviceFamilyInvalid {
                detail: format!("component {component:?} is not an integer"),
            })?;
        family.push(parsed);
    }
    Ok(PlistEntry::IntegerArray(family))
}

/// One platform bundle policy consult: the derived bundle shape and
/// plist keys for one destination. Construct through
/// [`PlatformBundlePolicy::new`] (the macOS + iOS family) or
/// [`PlatformBundlePolicy::new_catalyst`] (the HM-71 Catalyst consult);
/// consult through [`PlatformBundlePolicy::plist_entries`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformBundlePolicy {
    destination: Destination,
    layout: BundleLayout,
    min_os: String,
    device_family: Option<PlistEntry>,
    /// The Catalyst plan's SDK-derived `LSMinimumSystemVersion` (HM-71
    /// A3): the macOS row the supplied version map records for the iOS
    /// deployment minimum. `None` off Catalyst.
    catalyst_ls_min: Option<String>,
}

impl PlatformBundlePolicy {
    /// Consults the policy for one destination: `targeted_device_family`
    /// is the target's `TARGETED_DEVICE_FAMILY` setting when present
    /// (`None` lowers the platform default). Catalyst consults fail
    /// closed (`HBR-0817` convention: the Catalyst bundle policy is
    /// HM-71's row — never a macOS-shaped guess).
    ///
    /// # Errors
    ///
    /// [`BundleError::CompanionInvalid`] convention: a Catalyst
    /// destination refuses with the typed bundle diagnostic naming HM-71;
    /// [`BundleError::DeviceFamilyInvalid`] when the setting is
    /// unparsable.
    ///
    /// # Panics
    ///
    /// Only if the platform's own default device family were unparsable,
    /// which cannot happen: the defaults are code constants that
    /// [`parse_device_family`] accepts.
    pub fn new(
        destination: Destination,
        min_os: impl Into<String>,
        targeted_device_family: Option<&str>,
    ) -> BundleResult<Self> {
        if destination.platform == Platform::Catalyst {
            return Err(BundleError::CompanionInvalid {
                detail: "the Mac Catalyst bundle policy consults through \
                         PlatformBundlePolicy::new_catalyst with the SDK-supplied version \
                         map (HM-71); refuse, never a macOS-shaped guess"
                    .to_owned(),
            });
        }
        let device_family = if let Some(value) = targeted_device_family {
            Some(parse_device_family(value)?)
        } else {
            let default = default_targeted_device_family(destination.platform);
            if default.is_empty() {
                None
            } else {
                Some(parse_device_family(default).expect("the platform default parses"))
            }
        };
        Ok(PlatformBundlePolicy {
            destination,
            layout: BundleLayout::for_platform(destination.platform),
            min_os: min_os.into(),
            device_family,
            catalyst_ls_min: None,
        })
    }

    /// Consults the policy for one Mac Catalyst destination (HM-71): the
    /// Contents-tree layout and the Catalyst plist keys — the
    /// `LSMinimumSystemVersion` is the macOS row the SDK-supplied
    /// [`CatalystVersionMap`] records for the plan's iOS deployment
    /// minimum (A3: SDK data, never a built-in constant), and
    /// `MinimumOSVersion` keeps the iOS value. The consult fails closed
    /// at construction (`HBR-0829`) when no map is supplied or the map
    /// carries no row for the minimum — an unrecorded pair never guesses.
    ///
    /// # Errors
    ///
    /// [`BundleError::CatalystVersionMapIncomplete`] (`HBR-0829`) when
    /// the destination is not Catalyst (the map consult is
    /// Catalyst-only; build the other platforms through
    /// [`PlatformBundlePolicy::new`]) or the map lacks the row for
    /// `min_os`; [`BundleError::DeviceFamilyInvalid`] when a
    /// ride-through `TARGETED_DEVICE_FAMILY` setting is unparsable.
    pub fn new_catalyst(
        destination: Destination,
        min_os: impl Into<String>,
        targeted_device_family: Option<&str>,
        version_map: &CatalystVersionMap,
    ) -> BundleResult<Self> {
        if destination.platform != Platform::Catalyst {
            return Err(BundleError::CatalystVersionMapIncomplete {
                detail: format!(
                    "{} is not the Catalyst destination; consult the platform policy \
                     through PlatformBundlePolicy::new",
                    destination.platform
                ),
            });
        }
        let min_os = min_os.into();
        let ls_min = version_map.ios_to_macos(&min_os).ok_or_else(|| {
            BundleError::CatalystVersionMapIncomplete {
                detail: format!(
                    "the SDK-supplied map records no macOS row for the iOS deployment \
                     minimum {min_os}"
                ),
            }
        })?;
        let device_family = if let Some(value) = targeted_device_family {
            Some(parse_device_family(value)?)
        } else {
            // Catalyst's default family is empty: a Catalyst app carries
            // no UIDeviceFamily (the macOS-family convention).
            None
        };
        Ok(PlatformBundlePolicy {
            destination,
            layout: BundleLayout::for_platform(destination.platform),
            catalyst_ls_min: Some(ls_min.to_owned()),
            min_os,
            device_family,
        })
    }

    /// The destination the policy consults for (the lowering reads the
    /// platform/environment pair to name the plan's platform).
    #[must_use]
    pub const fn destination(&self) -> &Destination {
        &self.destination
    }

    /// The layout this destination assembles into.
    #[must_use]
    pub const fn layout(&self) -> BundleLayout {
        self.layout
    }

    /// The bundle-relative frameworks directory the layout installs
    /// dylibs into (`"Contents/Frameworks"` for the Contents tree,
    /// `"Frameworks"` flat).
    #[must_use]
    pub const fn frameworks_dir(&self) -> &'static str {
        match self.layout {
            BundleLayout::ContentsTree => "Contents/Frameworks",
            BundleLayout::Flat => "Frameworks",
        }
    }

    /// The bundle-relative directory a watch companion app installs into:
    /// `Some("Watch")` on an iOS host, `None` elsewhere (tvOS, watchOS
    /// and visionOS apps carry no companion slot).
    #[must_use]
    pub fn companion_dir(&self) -> Option<&'static str> {
        match self.destination.platform {
            Platform::Ios => Some("Watch"),
            _ => None,
        }
    }

    /// The bundle-relative directory an embed destination installs into
    /// for this plan's layout (HM-68): `Contents/PlugIns` in the macOS
    /// tree, `PlugIns` flat — and the `XPCServices` spelling likewise.
    /// The Helpers/LoginItems destinations keep their macOS tree
    /// spellings (the flat iOS family lowers them with their owning
    /// milestone).
    #[must_use]
    pub const fn embed_dir(&self, destination: crate::embed::EmbedDestination) -> &'static str {
        use crate::embed::EmbedDestination as Dest;
        match destination {
            Dest::Frameworks => match self.layout {
                BundleLayout::ContentsTree => "Contents/Frameworks",
                BundleLayout::Flat => "Frameworks",
            },
            Dest::PlugIns => match self.layout {
                BundleLayout::ContentsTree => "Contents/PlugIns",
                BundleLayout::Flat => "PlugIns",
            },
            Dest::XpcServices => match self.layout {
                BundleLayout::ContentsTree => "Contents/XPCServices",
                BundleLayout::Flat => "XPCServices",
            },
            Dest::Helpers => "Contents/Helpers",
            Dest::LoginItems => "Contents/Library/LoginItems",
        }
    }

    /// The platform-owned Info.plist entries for this destination (HM-67
    /// scope: "platform-specific DT keys, `UIDeviceFamily`,
    /// `MinimumOSVersion`, `UIRequiredDeviceCapabilities`,
    /// `CFBundleSupportedPlatforms`"): the caller merges them over the
    /// synthesized plist with the platform-owned-key replacement so a
    /// simulator build drops the device-only capabilities key. macOS
    /// consults return no entries — the macOS synthesis owns its keys.
    ///
    /// The Catalyst version-map consult (HM-71 A3): the plan's
    /// `LSMinimumSystemVersion` is the macOS row the SDK-supplied map
    /// records for the plan's iOS deployment minimum — the mapping is
    /// SDK data, never a built-in constant. `MinimumOSVersion` keeps the
    /// iOS value.
    ///
    /// # Errors
    ///
    /// [`BundleError::DeviceFamilyInvalid`] when a ride-through setting
    /// is unparsable (surfaced from the constructor).
    ///
    /// # Panics
    ///
    /// Never for a plan built through the public constructors: the
    /// Catalyst consult's mapped row is recorded by [`Self::new_catalyst`]
    /// (HM-71 A3), so the `expect` below documents an invariant that the
    /// constructors enforce rather than a reachable panic.
    #[must_use]
    pub fn plist_entries(&self) -> BTreeMap<String, PlistEntry> {
        let mut entries = BTreeMap::new();
        if self.destination.platform == Platform::MacOs {
            return entries;
        }
        // The Catalyst consult (HM-71): the synthesized
        // `LSMinimumSystemVersion` carries the target's iOS deployment
        // minimum — the plan's macOS floor is the SDK-supplied map's row
        // for it (A3), recorded at `new_catalyst` construction.
        if self.destination.platform == Platform::Catalyst {
            let ls_min = self.catalyst_ls_min.as_ref().expect(
                "a Catalyst policy is constructed only through new_catalyst, which \
                 records the mapped row",
            );
            entries.insert(
                "LSMinimumSystemVersion".to_owned(),
                PlistEntry::String(ls_min.clone()),
            );
        }
        // `MinimumOSVersion` is the iOS-family spelling (macOS carries
        // `LSMinimumSystemVersion` from the synthesis); on Catalyst it
        // keeps the iOS value beside the mapped macOS floor.
        entries.insert(
            "MinimumOSVersion".to_owned(),
            PlistEntry::String(self.min_os.clone()),
        );
        entries.insert(
            "CFBundleSupportedPlatforms".to_owned(),
            PlistEntry::Array(vec![supported_platforms_key(self.destination).to_owned()]),
        );
        entries.insert(
            "DTPlatformName".to_owned(),
            PlistEntry::String(dt_platform_name(self.destination).to_owned()),
        );
        if let Some(family) = &self.device_family {
            entries.insert("UIDeviceFamily".to_owned(), family.clone());
        }
        if self.destination.environment == Environment::Device {
            entries.insert(
                "UIRequiredDeviceCapabilities".to_owned(),
                PlistEntry::Array(vec![
                    device_capabilities_arch(self.destination.platform)
                        .as_str()
                        .to_owned(),
                ]),
            );
        }
        entries
    }
}

/// The platform-owned plist keys a destination-aware plan replaces
/// (removing the target-path synthesis first, then inserting the
/// policy's): the simulator and device spellings must never blend.
pub(crate) const PLATFORM_OWNED_PLIST_KEYS: [&str; 5] = [
    "CFBundleSupportedPlatforms",
    "DTPlatformName",
    "MinimumOSVersion",
    "UIDeviceFamily",
    "UIRequiredDeviceCapabilities",
];

/// The bundle-relative directory a watch companion installs into for a
/// host platform name: `Some("Watch")` on an iOS host, `None` elsewhere.
#[must_use]
pub fn companion_install_dir(host_platform: &str) -> Option<&'static str> {
    if host_platform == Platform::Ios.as_str() {
        Some("Watch")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_follow_the_platform_families() {
        assert_eq!(
            BundleLayout::for_platform(Platform::MacOs),
            BundleLayout::ContentsTree
        );
        assert_eq!(
            BundleLayout::for_platform(Platform::Ios),
            BundleLayout::Flat
        );
        assert_eq!(
            BundleLayout::for_platform(Platform::WatchOs),
            BundleLayout::Flat
        );
        assert!(BundleLayout::for_platform_name("ios").is_ok());
        assert!(BundleLayout::for_platform_name("macosx").is_err());
    }

    #[test]
    fn sdk_spellings_cover_device_and_simulator() {
        let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted pair");
        let simulator =
            Destination::new(Platform::Ios, Environment::Simulator).expect("admitted pair");
        assert_eq!(dt_platform_name(device), "iphoneos");
        assert_eq!(dt_platform_name(simulator), "iphonesimulator");
        assert_eq!(supported_platforms_key(device), "iPhoneOS");
        assert_eq!(supported_platforms_key(simulator), "iPhoneSimulator");
        let watch =
            Destination::new(Platform::WatchOs, Environment::Simulator).expect("admitted pair");
        assert_eq!(dt_platform_name(watch), "watchsimulator");
        assert_eq!(supported_platforms_key(watch), "WatchSimulator");
        let vision =
            Destination::new(Platform::VisionOs, Environment::Device).expect("admitted pair");
        assert_eq!(supported_platforms_key(vision), "XROS");
    }

    #[test]
    fn device_family_parses_and_refuses_typed() {
        let family = parse_device_family("1,2").expect("parses");
        assert_eq!(family, PlistEntry::IntegerArray(vec![1, 2]));
        let error = parse_device_family("1,two").expect_err("non-numeric refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0818");
    }

    #[test]
    fn the_policy_lays_out_flat_and_derives_the_platform_keys() {
        let destination =
            Destination::new(Platform::Ios, Environment::Simulator).expect("admitted pair");
        let policy = PlatformBundlePolicy::new(destination, "18.0", None).expect("policy");
        assert_eq!(policy.layout(), BundleLayout::Flat);
        assert_eq!(policy.frameworks_dir(), "Frameworks");
        assert_eq!(policy.companion_dir(), Some("Watch"));
        let entries = policy.plist_entries();
        assert_eq!(
            entries.get("CFBundleSupportedPlatforms"),
            Some(&PlistEntry::Array(vec!["iPhoneSimulator".to_owned()])),
            "the simulator spelling"
        );
        assert_eq!(
            entries.get("MinimumOSVersion"),
            Some(&PlistEntry::String("18.0".to_owned()))
        );
        assert_eq!(
            entries.get("UIDeviceFamily"),
            Some(&PlistEntry::IntegerArray(vec![1, 2])),
            "the iOS platform default"
        );
        assert!(
            !entries.contains_key("UIRequiredDeviceCapabilities"),
            "simulator builds carry no device capabilities"
        );
        assert!(entries.contains_key("DTPlatformName"));
    }

    #[test]
    fn macos_consults_carry_no_platform_keys_and_catalyst_refuses() {
        let destination =
            Destination::new(Platform::MacOs, Environment::Device).expect("admitted pair");
        let policy = PlatformBundlePolicy::new(destination, "13.0", None).expect("policy");
        assert_eq!(policy.layout(), BundleLayout::ContentsTree);
        assert_eq!(policy.frameworks_dir(), "Contents/Frameworks");
        assert_eq!(policy.companion_dir(), None, "macOS carries no companion");
        assert!(policy.plist_entries().is_empty());
        let catalyst =
            Destination::new(Platform::Catalyst, Environment::MacCatalyst).expect("admitted pair");
        let error =
            PlatformBundlePolicy::new(catalyst, "13.0", None).expect_err("HM-71 owns catalyst");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0817");
    }
}
