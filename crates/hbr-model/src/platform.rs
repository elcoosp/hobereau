//! The platform model (HM-66; ADR-0008 "the platform model is
//! first-class"): one [`Platform`] value from which the triple, the SDK
//! name, the linker `-platform_version` name, the deployment-target
//! setting, `SUPPORTED_PLATFORMS` and the SDK platform directory derive,
//! paired with an [`Environment`] (device, simulator, Mac Catalyst) into
//! a [`Destination`].
//!
//! The model is expressive data; the non-macOS build paths stay
//! release-fenced per the release train (ADR-0008): consumers keep their
//! macOS behavior until their own rows widen it. Unknown names fail
//! closed with typed diagnostics (HM-18 A2 precedent), never a silent
//! guess.

use std::fmt;
use std::str::FromStr;

use crate::error::ModelError;
use crate::scheme::DestinationSpec;

/// The environment of an Apple platform (HM-66 scope): device hardware,
/// the platform's simulator, or the Mac Catalyst variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Environment {
    /// Physical hardware of the platform (`-destination 'platform=iOS'`).
    Device,
    /// The platform's simulator (`-destination 'platform=iOS Simulator'`).
    Simulator,
    /// The Mac Catalyst variant (`variant=Mac Catalyst` on the macOS
    /// destination; the triple suffix `-macabi`).
    MacCatalyst,
}

impl Environment {
    /// The canonical lowercase name (`"device"`, `"simulator"`,
    /// `"macabi"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Environment::Device => "device",
            Environment::Simulator => "simulator",
            Environment::MacCatalyst => "macabi",
        }
    }
}

impl fmt::Display for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The architecture set of the Apple targets (HM-66 scope: `arm64`,
/// `arm64e`, `x86_64`, `arm64_32`). Which archs a destination admits is
/// per-destination data ([`Destination::archs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arch {
    /// 64-bit ARM (`arm64`) — every destination admits it.
    Arm64,
    /// 64-bit ARM with the extended pointer authentication ABI (`arm64e`)
    /// — iOS device only.
    Arm64e,
    /// 64-bit x86 (`x86_64`) — macOS/Catalyst and the simulators.
    X86_64,
    /// 32-bit ARM (`arm64_32`) — watchOS device only.
    Arm64_32,
}

impl Arch {
    /// Every arch in declaration order.
    pub const ALL: [Arch; 4] = [Arch::Arm64, Arch::Arm64e, Arch::X86_64, Arch::Arm64_32];

    /// The canonical arch name as every tool speaks it (`"arm64"`,
    /// `"arm64e"`, `"x86_64"`, `"arm64_32"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Arch::Arm64 => "arm64",
            Arch::Arm64e => "arm64e",
            Arch::X86_64 => "x86_64",
            Arch::Arm64_32 => "arm64_32",
        }
    }

    /// Parses a canonical arch name.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownArch`] (`HBR-3203`) for every name outside
    /// the four-arch set.
    pub fn from_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "arm64" => Ok(Arch::Arm64),
            "arm64e" => Ok(Arch::Arm64e),
            "x86_64" => Ok(Arch::X86_64),
            "arm64_32" => Ok(Arch::Arm64_32),
            other => Err(ModelError::UnknownArch {
                detail: format!(
                    "{other:?} is outside the four-arch set (arm64, arm64e, \
                                x86_64, arm64_32)"
                ),
            }),
        }
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Arch {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Arch::from_name(s)
    }
}

/// The platform set of the canonical IR (HM-66 lifts the phase-1
/// macOS-only fence; ADR-0008). One value carries every derivation the
/// downstream rows need — the SDK name, the linker platform name, the
/// deployment-target setting, `SUPPORTED_PLATFORMS` and the SDK platform
/// directory ([`Platform::MacOs`] keeps its `"macos"` canonical name from
/// the phase-1 model).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    /// macOS, rendered `"macos"`.
    MacOs,
    /// iOS, rendered `"ios"`.
    Ios,
    /// tvOS, rendered `"tvos"`.
    TvOs,
    /// watchOS, rendered `"watchos"`.
    WatchOs,
    /// visionOS, rendered `"visionos"`.
    VisionOs,
    /// Mac Catalyst (the iOS-on-macOS variant), rendered `"catalyst"`.
    Catalyst,
}

impl Platform {
    /// Every platform in declaration order.
    pub const ALL: [Platform; 6] = [
        Platform::MacOs,
        Platform::Ios,
        Platform::TvOs,
        Platform::WatchOs,
        Platform::VisionOs,
        Platform::Catalyst,
    ];

    /// The canonical platform name (`"macos"`, `"ios"`, `"tvos"`,
    /// `"watchos"`, `"visionos"`, `"catalyst"`) — NOT the SDKROOT
    /// spelling (`from_sdkroot` owns those) and NOT the xcodebuild
    /// destination name (`from_destination_name` owns those).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Platform::MacOs => "macos",
            Platform::Ios => "ios",
            Platform::TvOs => "tvos",
            Platform::WatchOs => "watchos",
            Platform::VisionOs => "visionos",
            Platform::Catalyst => "catalyst",
        }
    }

    /// Parses a canonical platform name.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for every name outside
    /// the six-platform set — unknown platforms produce a diagnostic,
    /// never a silent skip (HM-18 A2).
    pub fn from_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "macos" => Ok(Platform::MacOs),
            "ios" => Ok(Platform::Ios),
            "tvos" => Ok(Platform::TvOs),
            "watchos" => Ok(Platform::WatchOs),
            "visionos" => Ok(Platform::VisionOs),
            "catalyst" => Ok(Platform::Catalyst),
            other => Err(ModelError::UnknownPlatform {
                detail: format!(
                    "{other:?} is outside the platform set (macos, ios, tvos, \
                                watchos, visionos, catalyst)"
                ),
            }),
        }
    }

    /// Resolves a `SDKROOT` spelling (`"macosx"`, `"iphoneos"`,
    /// `"iphonesimulator"`, `"appletvos"`, `"appletvsimulator"`,
    /// `"watchos"`, `"watchsimulator"`, `"xros"`, `"xrsimulator"`).
    /// The simulator spellings resolve to their device platform — the
    /// environment rides the [`Destination`], not the platform. Catalyst
    /// builds against the macOS SDK (`SDKROOT=macosx`), so `"macosx"`
    /// resolves to [`Platform::MacOs`]; the Catalyst variant is a
    /// destination-level distinction.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for every spelling
    /// outside the table.
    pub fn from_sdkroot(sdkroot: &str) -> Result<Self, ModelError> {
        match sdkroot {
            "macosx" => Ok(Platform::MacOs),
            "iphoneos" | "iphonesimulator" => Ok(Platform::Ios),
            "appletvos" | "appletvsimulator" => Ok(Platform::TvOs),
            "watchos" | "watchsimulator" => Ok(Platform::WatchOs),
            "xros" | "xrsimulator" => Ok(Platform::VisionOs),
            other => Err(ModelError::UnknownPlatform {
                detail: format!("{other:?} is not a SDKROOT spelling"),
            }),
        }
    }

    /// Resolves the xcodebuild destination platform name (`"macOS"`,
    /// `"iOS"`, `"tvOS"`, `"watchOS"`, `"visionOS"`). The simulator
    /// destination names (`"iOS Simulator"`, …) resolve at the
    /// [`Destination`] level (`Destination::from_spec` strips the suffix).
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for every name outside
    /// the table.
    pub fn from_destination_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "macOS" => Ok(Platform::MacOs),
            "iOS" => Ok(Platform::Ios),
            "tvOS" => Ok(Platform::TvOs),
            "watchOS" => Ok(Platform::WatchOs),
            "visionOS" => Ok(Platform::VisionOs),
            other => Err(ModelError::UnknownPlatform {
                detail: format!("{other:?} is not a destination platform name"),
            }),
        }
    }

    /// The environments the platform admits (macOS is device-only,
    /// Catalyst is macabi-only, the other four carry device + simulator).
    #[must_use]
    pub const fn environments(self) -> &'static [Environment] {
        match self {
            Platform::MacOs => &[Environment::Device],
            Platform::Ios | Platform::TvOs | Platform::WatchOs | Platform::VisionOs => {
                &[Environment::Device, Environment::Simulator]
            }
            Platform::Catalyst => &[Environment::MacCatalyst],
        }
    }

    /// The `SUPPORTED_PLATFORMS` value: the SDK spellings the platform
    /// admits (macOS and Catalyst both build against `macosx`).
    #[must_use]
    pub const fn supported_platforms(self) -> &'static [&'static str] {
        match self {
            Platform::MacOs | Platform::Catalyst => &["macosx"],
            Platform::Ios => &["iphoneos", "iphonesimulator"],
            Platform::TvOs => &["appletvos", "appletvsimulator"],
            Platform::WatchOs => &["watchos", "watchsimulator"],
            Platform::VisionOs => &["xros", "xrsimulator"],
        }
    }

    /// The platform directory under `Platforms/` of the developer dir
    /// (`MacOSX.platform` → `"MacOSX"`) — the discovery key HM-17's
    /// `discover_sdks` returns on every SDK record. Catalyst discovers
    /// under the macOS platform directory.
    #[must_use]
    pub const fn sdk_platform_dir(self) -> &'static str {
        match self {
            Platform::MacOs | Platform::Catalyst => "MacOSX",
            Platform::Ios => "iPhoneOS",
            Platform::TvOs => "AppleTVOS",
            Platform::WatchOs => "WatchOS",
            Platform::VisionOs => "XROS",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Platform {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Platform::from_name(s)
    }
}

/// One platform x environment pair — the derivation table's key (HM-66
/// A1: triple, SDK name, linker platform name and deployment-target
/// setting derive from this one value). `generic` marks the destination
/// class (`generic/platform=iOS`) — the platform's device target without
/// a concrete device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Destination {
    /// The platform of the destination.
    pub platform: Platform,
    /// The environment of the destination.
    pub environment: Environment,
    /// True for the generic destination class (`generic/platform=iOS`).
    pub generic: bool,
}

/// One per-arch action record of a [`DestinationPlan`] (HM-66 A2): the
/// arch, its derived triple, linker platform name and deployment-target
/// setting, and the deterministic per-arch output path. Compile/link
/// rows consume the record; the plan itself stays pure data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchAction {
    /// The action's architecture.
    pub arch: Arch,
    /// The versioned target triple (`arm64-apple-macos13.0`).
    pub triple: String,
    /// The ld64 `-platform_version` platform name.
    pub linker_platform_name: &'static str,
    /// The deployment-target build setting.
    pub deployment_target_setting: &'static str,
    /// The deterministic output path: `<stem>-<arch>` when the plan
    /// merges, `<stem>` verbatim when it does not.
    pub output: String,
}

/// The lipo merge of a multi-arch plan's per-arch outputs (HM-66 A2:
/// "one lipo action"). Present exactly when the plan carries more than
/// one arch action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LipoAction {
    /// The per-arch outputs, in plan order.
    pub inputs: Vec<String>,
    /// The merged output (the plan's stem).
    pub output: String,
}

/// The universal-build plan of one destination (HM-66 A2): per-arch
/// actions plus the single lipo merge. `ONLY_ACTIVE_ARCH` plans collapse
/// to one action and no merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestinationPlan {
    /// The destination the plan was built for.
    pub destination: Destination,
    /// The deployment minimum every action carries.
    pub min_os: String,
    /// The per-arch actions, in selection order.
    pub archs: Vec<ArchAction>,
    /// The lipo merge, present exactly for multi-arch plans.
    pub lipo: Option<LipoAction>,
}

/// The iOS-to-macOS version mapping of one SDK (HM-71 A3): the
/// recorded pairs the SDK probe supplies — NEVER built-in constants.
/// A Catalyst build maps its iOS deployment target to the macOS
/// minimum (`LSMinimumSystemVersion`) through this map; a version the
/// map does not record is absent, not guessed (the consults refuse
/// typed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalystVersionMap {
    /// The recorded `(macos, ios)` pairs, in probe order.
    pairs: Vec<(String, String)>,
}

impl CatalystVersionMap {
    /// Builds the map from the SDK's recorded `(macos, ios)` pairs.
    #[must_use]
    pub fn from_pairs(pairs: Vec<(String, String)>) -> Self {
        CatalystVersionMap { pairs }
    }

    /// The macOS minimum an iOS deployment target maps to, when the
    /// SDK's recorded map carries the row.
    #[must_use]
    pub fn ios_to_macos(&self, ios: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(_, recorded_ios)| recorded_ios == ios)
            .map(|(macos, _)| macos.as_str())
    }

    /// The iOS deployment target a macOS minimum maps to, when the
    /// SDK's recorded map carries the row.
    #[must_use]
    pub fn macos_to_ios(&self, macos: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(recorded_macos, _)| recorded_macos == macos)
            .map(|(_, ios)| ios.as_str())
    }
}

impl Destination {
    /// Selects the archs a plan builds for: every requested arch must be
    /// one the destination admits; an empty request lowers to the
    /// destination's full standard set (`ARCHS_STANDARD`); `only_active`
    /// (`ONLY_ACTIVE_ARCH`) replaces the selection with the active arch —
    /// which must itself be admitted (HM-66 A2's "selects one", A4's
    /// typed refusal).
    ///
    /// # Errors
    ///
    /// [`ModelError::PlatformArchUnsupported`] (`HBR-3201`) naming the
    /// refused (platform, arch) pair — at planning time, never as a late
    /// link failure.
    pub fn select_archs(
        &self,
        requested: &[Arch],
        only_active: Option<Arch>,
    ) -> Result<Vec<Arch>, ModelError> {
        if let Some(active) = only_active {
            self.check_arch(active)?;
            return Ok(vec![active]);
        }
        let archs: Vec<Arch> = if requested.is_empty() {
            self.archs().to_vec()
        } else {
            requested.to_vec()
        };
        for arch in &archs {
            self.check_arch(*arch)?;
        }
        Ok(archs)
    }

    /// Refuses an arch the destination does not admit with the typed
    /// `HBR-3201` diagnostic (A4).
    fn check_arch(self, arch: Arch) -> Result<(), ModelError> {
        if self.archs().contains(&arch) {
            return Ok(());
        }
        Err(ModelError::PlatformArchUnsupported {
            platform: self.platform.as_str().to_owned(),
            arch: arch.as_str().to_owned(),
            detail: format!(
                "{self:?} admits {} (requested {arch})",
                self.archs()
                    .iter()
                    .map(|admitted| admitted.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        })
    }

    /// Plans the destination's universal build over `archs` (validated
    /// through [`Destination::select_archs`]): one action per arch with
    /// its derived triple, linker platform name and deployment-target
    /// setting, and exactly one lipo action when more than one arch is
    /// selected (HM-66 A2). Per-arch outputs are deterministic:
    /// `<stem>-<arch>`, merged to `<stem>`.
    ///
    /// # Errors
    ///
    /// [`ModelError::PlatformArchUnsupported`] (`HBR-3201`) when any arch
    /// is not admitted by the destination.
    pub fn plan(
        &self,
        archs: &[Arch],
        min_os: &str,
        output_stem: &str,
    ) -> Result<DestinationPlan, ModelError> {
        let archs = self.select_archs(archs, None)?;
        let merge = archs.len() > 1;
        let output = |arch: Arch| {
            if merge {
                format!("{output_stem}-{arch}")
            } else {
                output_stem.to_owned()
            }
        };
        let actions = archs
            .iter()
            .map(|arch| ArchAction {
                arch: *arch,
                triple: self.triple(*arch, min_os),
                linker_platform_name: self.linker_platform_name(),
                deployment_target_setting: self.deployment_target_setting(),
                output: output(*arch),
            })
            .collect();
        let lipo = if merge {
            Some(LipoAction {
                inputs: archs.iter().map(|arch| output(*arch)).collect(),
                output: output_stem.to_owned(),
            })
        } else {
            None
        };
        Ok(DestinationPlan {
            destination: *self,
            min_os: min_os.to_owned(),
            archs: actions,
            lipo,
        })
    }
}

impl Destination {
    /// The device destination for `platform` (the common form).
    ///
    /// # Errors
    ///
    /// [`ModelError::DestinationEnvironmentUnsupported`] (`HBR-3202`)
    /// when the platform does not admit the environment (a macOS
    /// simulator, a Catalyst device — typed, never silent).
    pub fn new(platform: Platform, environment: Environment) -> Result<Self, ModelError> {
        if !platform.environments().contains(&environment) {
            return Err(ModelError::DestinationEnvironmentUnsupported {
                detail: format!(
                    "{platform} does not admit the {} environment (admitted: {})",
                    environment,
                    platform
                        .environments()
                        .iter()
                        .map(|environment| environment.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
        Ok(Destination {
            platform,
            environment,
            generic: false,
        })
    }

    /// The generic destination class for `platform`'s device environment
    /// (`generic/platform=iOS`).
    ///
    /// # Errors
    ///
    /// [`ModelError::DestinationEnvironmentUnsupported`] (`HBR-3202`)
    /// when the platform admits no device environment.
    pub fn generic(platform: Platform) -> Result<Self, ModelError> {
        let mut destination = Destination::new(platform, Environment::Device)?;
        destination.generic = true;
        Ok(destination)
    }

    /// The generic per-platform destination (HM-71): the device
    /// destination for every platform that admits one, the Mac Catalyst
    /// environment for [`Platform::Catalyst`] (which admits no device).
    /// Total — every platform admits exactly one of the two — so the
    /// multi-platform planners (compile, bundle) consult this instead of
    /// branching on the environment themselves.
    ///
    /// # Panics
    ///
    /// Never on the crate's own `Platform` values: every non-Catalyst
    /// platform admits the device environment, so the internal
    /// `Destination::generic` consult is total. The panic guards a
    /// future platform added without a device environment.
    #[must_use]
    pub fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::Catalyst => Destination {
                platform,
                environment: Environment::MacCatalyst,
                generic: true,
            },
            _ => Destination::generic(platform)
                .expect("every non-Catalyst platform admits the device environment"),
        }
    }

    /// Resolves a parsed [`DestinationSpec`] record into a typed
    /// destination (the importers parse the `-destination` text; the
    /// model resolves the record). The simulator destination names
    /// (`"iOS Simulator"`) select the simulator environment;
    /// `variant=Mac Catalyst` selects Catalyst; the `generic` flag rides.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for a platform name
    /// outside the destination table,
    /// [`ModelError::DestinationEnvironmentUnsupported`] (`HBR-3202`)
    /// when the resolved pair is not admitted.
    pub fn from_spec(spec: &DestinationSpec) -> Result<Self, ModelError> {
        if spec.variant.as_deref() == Some("Mac Catalyst") {
            return Ok(Destination {
                platform: Platform::Catalyst,
                environment: Environment::MacCatalyst,
                generic: spec.generic,
            });
        }
        let platform_text = spec
            .platform
            .as_deref()
            .filter(|text| !text.is_empty())
            .ok_or_else(|| ModelError::UnknownPlatform {
                detail: "the destination record names no platform".to_owned(),
            })?;
        if let Some(base) = platform_text.strip_suffix(" Simulator") {
            let platform = Platform::from_destination_name(base)?;
            return Destination::new(platform, Environment::Simulator).map(|mut destination| {
                destination.generic = spec.generic;
                destination
            });
        }
        let platform = Platform::from_destination_name(platform_text)?;
        Destination::new(platform, Environment::Device).map(|mut destination| {
            destination.generic = spec.generic;
            destination
        })
    }

    /// The architectures the destination admits (per-destination data:
    /// `arm64_32` only on watchOS device, `arm64e` only on iOS device,
    /// `x86_64` on macOS/Catalyst and every simulator).
    #[must_use]
    pub const fn archs(self) -> &'static [Arch] {
        match (self.platform, self.environment) {
            (Platform::WatchOs, Environment::Device) => &[Arch::Arm64_32, Arch::Arm64],
            (Platform::Ios, Environment::Device) => &[Arch::Arm64, Arch::Arm64e],
            (Platform::TvOs | Platform::VisionOs, Environment::Device) => &[Arch::Arm64],
            // macOS device, Catalyst and every simulator admit the same
            // pair; `Destination::new` refuses every unadmitted pair, so
            // the catch-all is only ever reached by admitted inputs.
            _ => &[Arch::Arm64, Arch::X86_64],
        }
    }

    /// The SDK name for the destination (`SDKROOT` spelling; HM-66 A1).
    /// Catalyst builds against the macOS SDK.
    #[must_use]
    pub const fn sdk_name(self) -> &'static str {
        match (self.platform, self.environment) {
            (Platform::Ios, Environment::Device) => "iphoneos",
            (Platform::Ios, Environment::Simulator) => "iphonesimulator",
            (Platform::TvOs, Environment::Device) => "appletvos",
            (Platform::TvOs, Environment::Simulator) => "appletvsimulator",
            (Platform::WatchOs, Environment::Device) => "watchos",
            (Platform::WatchOs, Environment::Simulator) => "watchsimulator",
            (Platform::VisionOs, Environment::Device) => "xros",
            (Platform::VisionOs, Environment::Simulator) => "xrsimulator",
            // macOS device and Catalyst macabi both ride the macOS SDK.
            _ => "macosx",
        }
    }

    /// The OS component of the target triple (`"macos"`, `"ios"`,
    /// `"tvos"`, `"watchos"`, `"xros"`; Catalyst triples use `"ios"` —
    /// `arm64-apple-ios18.0-macabi`).
    #[must_use]
    pub const fn triple_os(self) -> &'static str {
        match self.platform {
            Platform::MacOs => "macos",
            Platform::Ios | Platform::Catalyst => "ios",
            Platform::TvOs => "tvos",
            Platform::WatchOs => "watchos",
            Platform::VisionOs => "xros",
        }
    }

    /// The environment suffix of the target triple (`""` device,
    /// `"-simulator"` simulator, `"-macabi"` Catalyst).
    #[must_use]
    pub const fn triple_env_suffix(self) -> &'static str {
        match self.environment {
            Environment::Device => "",
            Environment::Simulator => "-simulator",
            Environment::MacCatalyst => "-macabi",
        }
    }

    /// The full versioned target triple for one arch and deployment
    /// minimum (`"arm64-apple-ios18.0-simulator"`). The arch must be one
    /// the destination admits — [`Destination::archs`]; callers that
    /// cannot prove admission validate first (the planner does, HM-66
    /// A4).
    #[must_use]
    pub fn triple(self, arch: Arch, min_os: &str) -> String {
        format!(
            "{arch}-apple-{os}{min_os}{suffix}",
            os = self.triple_os(),
            suffix = self.triple_env_suffix()
        )
    }

    /// The ld64 `-platform_version` platform name (HM-66 A1): `macos`,
    /// `ios`, `tvos`, `watchos`, `xros` and the `-simulator` suffixed
    /// forms; Catalyst is `ios-macabi`.
    #[must_use]
    pub const fn linker_platform_name(self) -> &'static str {
        match (self.platform, self.environment) {
            (Platform::Ios, Environment::Device) => "ios",
            (Platform::Ios, Environment::Simulator) => "ios-simulator",
            (Platform::TvOs, Environment::Device) => "tvos",
            (Platform::TvOs, Environment::Simulator) => "tvos-simulator",
            (Platform::WatchOs, Environment::Device) => "watchos",
            (Platform::WatchOs, Environment::Simulator) => "watchos-simulator",
            (Platform::VisionOs, Environment::Device) => "xros",
            (Platform::VisionOs, Environment::Simulator) => "xros-simulator",
            (Platform::Catalyst, Environment::MacCatalyst) => "ios-macabi",
            // macOS device rides `macos`; `Destination::new` refuses
            // every unadmitted pair, so the catch-all is only reached by
            // admitted inputs.
            _ => "macos",
        }
    }

    /// The deployment-target build setting of the destination (HM-66 A1):
    /// `MACOSX_DEPLOYMENT_TARGET`, `IPHONEOS_DEPLOYMENT_TARGET` (iOS and
    /// Catalyst), `TVOS_DEPLOYMENT_TARGET`, `WATCHOS_DEPLOYMENT_TARGET`,
    /// `XROS_DEPLOYMENT_TARGET`.
    #[must_use]
    pub const fn deployment_target_setting(self) -> &'static str {
        match self.platform {
            Platform::MacOs => "MACOSX_DEPLOYMENT_TARGET",
            Platform::Ios | Platform::Catalyst => "IPHONEOS_DEPLOYMENT_TARGET",
            Platform::TvOs => "TVOS_DEPLOYMENT_TARGET",
            Platform::WatchOs => "WATCHOS_DEPLOYMENT_TARGET",
            Platform::VisionOs => "XROS_DEPLOYMENT_TARGET",
        }
    }

    /// The SDK platform directory the destination discovers under (the
    /// platform's device directory; simulators discover under the same
    /// platform directory — `iPhoneSimulator.platform` is an SDK-root
    /// sibling, not a `Platforms/` entry).
    #[must_use]
    pub const fn sdk_platform_dir(self) -> &'static str {
        self.platform.sdk_platform_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_names_are_canonical() {
        assert_eq!(Environment::Device.as_str(), "device");
        assert_eq!(Environment::Simulator.as_str(), "simulator");
        assert_eq!(Environment::MacCatalyst.as_str(), "macabi");
    }

    #[test]
    fn arch_names_round_trip() {
        for arch in Arch::ALL {
            assert_eq!(Arch::from_name(arch.as_str()), Ok(arch));
        }
        assert!(Arch::from_name("i386").is_err());
        assert!(Arch::from_name("arm64e").is_ok());
    }

    #[test]
    fn unknown_platform_names_fail_closed_with_the_registered_code() {
        let error = Platform::from_name("macosx").expect_err("SDKROOT spelling is not a name");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
        let error = Arch::from_name("i386").expect_err("outside the arch set");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-3203");
    }

    #[test]
    fn an_unadmitted_environment_refuses_with_the_registered_code() {
        let error = Destination::new(Platform::MacOs, Environment::Simulator)
            .expect_err("macOS has no simulator");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-3202");
        let error = Destination::new(Platform::Catalyst, Environment::Device)
            .expect_err("Catalyst is macabi-only");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-3202");
    }

    #[test]
    fn a_missing_destination_platform_refuses_closed() {
        let error =
            Destination::from_spec(&DestinationSpec::default()).expect_err("no platform named");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
    }
}
