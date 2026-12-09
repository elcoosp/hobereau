//! The typed scheme records (HM-38): the canonical IR shape of an
//! `.xcscheme` document, an xcodebuild `-destination` specifier and the
//! `BuildFor` flags — pure data the importers lower INTO (P5: nothing
//! downstream sees importer types). The string/XML parsers live with the
//! importers (`hbr-pbxproj`); these records only carry what a scheme
//! means: which targets build for which actions, what tests and arguments
//! run, what launches and archives, and where.
//!
//! Ordering semantics (HM-38 A2) ride the importer seam
//! (`scheme_build_order`) because the dependency graph over
//! [`crate::Target`]s is model knowledge but the scheme-entry failure
//! modes are the importer's registered diagnostics. This module stays
//! data-only by design.

/// One of the five Xcode scheme actions a `BuildActionEntry` may
/// participate in (`buildForTesting`/`buildForRunning`/`buildForProfiling`/
/// `buildForArchiving`/`buildForAnalyzing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SchemeAction {
    /// The test action.
    Testing,
    /// The run action.
    Running,
    /// The profile action.
    Profiling,
    /// The archive action.
    Archiving,
    /// The analyze action.
    Analyzing,
}

impl SchemeAction {
    /// The Xcode attribute name this action reads (`buildForTesting`, …).
    #[must_use]
    pub const fn build_for_attr(self) -> &'static str {
        match self {
            SchemeAction::Testing => "buildForTesting",
            SchemeAction::Running => "buildForRunning",
            SchemeAction::Profiling => "buildForProfiling",
            SchemeAction::Archiving => "buildForArchiving",
            SchemeAction::Analyzing => "buildForAnalyzing",
        }
    }
}

impl std::fmt::Display for SchemeAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SchemeAction::Testing => "testing",
            SchemeAction::Running => "running",
            SchemeAction::Profiling => "profiling",
            SchemeAction::Archiving => "archiving",
            SchemeAction::Analyzing => "analyzing",
        })
    }
}

/// The five `buildFor*` flags of one `BuildActionEntry` (HM-38 scope:
/// "buildFor flags"), carried as a bit mask. Xcode writes all five
/// attributes; every flag has a definite value after lowering — there is
/// no "unspecified" state. The mask keeps the record `Copy` and the lint
/// surface honest (five separate `bool` fields are one state, not five).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildFor {
    mask: u8,
}

impl BuildFor {
    const TESTING: u8 = 1 << 0;
    const RUNNING: u8 = 1 << 1;
    const PROFILING: u8 = 1 << 2;
    const ARCHIVING: u8 = 1 << 3;
    const ANALYZING: u8 = 1 << 4;

    /// All five flags enabled — the autocreated entry shape (one scheme
    /// per target, every action builds it).
    #[must_use]
    pub const fn all() -> Self {
        BuildFor {
            mask: Self::TESTING
                | Self::RUNNING
                | Self::PROFILING
                | Self::ARCHIVING
                | Self::ANALYZING,
        }
    }

    /// Sets one action's flag (the parser's writer).
    pub fn set(&mut self, action: SchemeAction, value: bool) {
        let bit = Self::bit(action);
        if value {
            self.mask |= bit;
        } else {
            self.mask &= !bit;
        }
    }

    /// Whether this entry participates in `action`.
    #[must_use]
    pub const fn allows(&self, action: SchemeAction) -> bool {
        self.mask & Self::bit(action) != 0
    }

    /// The mask bit of one action.
    const fn bit(action: SchemeAction) -> u8 {
        match action {
            SchemeAction::Testing => Self::TESTING,
            SchemeAction::Running => Self::RUNNING,
            SchemeAction::Profiling => Self::PROFILING,
            SchemeAction::Archiving => Self::ARCHIVING,
            SchemeAction::Analyzing => Self::ANALYZING,
        }
    }
}

/// One buildable reference — the `<BuildableReference>` element (HM-38
/// scope): the blueprint identifier (the pbxproj object id of the target),
/// the product file name, the target name and the referenced project
/// container (the `container:` prefix stripped). Derived (implicit)
/// schemes carry empty `blueprint`/`buildable_name`/`referenced_container`:
/// the model [`crate::Target`] knows none of them; only a parsed document
/// fills the three.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildableRef {
    /// The `BlueprintIdentifier` (24-hex pbxproj id; `""` when derived).
    pub blueprint: String,
    /// The `BuildableName` product file (`App.app`, `libLib.a`; `""` when
    /// derived).
    pub buildable_name: String,
    /// The `BlueprintName` target name — the field consumers resolve
    /// against a project's targets.
    pub blueprint_name: String,
    /// The `ReferencedContainer` without its `container:` prefix
    /// (`App.xcodeproj`; `""` when derived).
    pub referenced_container: String,
}

/// One entry of the `BuildAction` (HM-38 scope: "`BuildAction` entries and
/// buildFor flags").
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SchemeBuildEntry {
    /// The buildable reference naming the target.
    pub reference: BuildableRef,
    /// The five action flags.
    pub build_for: BuildFor,
}

/// The `BuildAction`: the entries and the two execution-mode flags Xcode
/// writes (`parallelizeBuildables`, `buildImplicitDependencies`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildAction {
    /// The entries in document order (order is not semantic here — the
    /// build plan orders by the dependency graph, HM-38 A2).
    pub entries: Vec<SchemeBuildEntry>,
    /// `parallelizeBuildables` (Xcode default `YES`).
    pub parallelize_buildables: bool,
    /// `buildImplicitDependencies` (Xcode default `YES`).
    pub build_implicit_dependencies: bool,
}

/// One command-line argument of a Test/Launch action
/// (`<CommandLineArgument argument = "…" isEnabled = "YES"/>`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandLineArgument {
    /// The argument text, verbatim.
    pub argument: String,
    /// Whether the argument is enabled (disabled arguments stay recorded —
    /// Xcode keeps them visible but unchecked).
    pub enabled: bool,
}

/// One environment variable of a Test/Launch action
/// (`<EnvironmentVariable key = "…" value = "…" isEnabled = "YES"/>`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvironmentVariable {
    /// The variable name.
    pub key: String,
    /// The variable value, verbatim.
    pub value: String,
    /// Whether the variable is enabled.
    pub enabled: bool,
}

/// One sanitizer toggle of a Test/Launch action — the named key the
/// [`Sanitizers`] mask is read and written through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SanitizerKind {
    /// `enableAddressSanitizer`.
    Address,
    /// `enableASanStackUseAfterReturn`.
    AddressStackUseAfterReturn,
    /// `enableThreadSanitizer`.
    Thread,
    /// `enableUBSanitizer`.
    UndefinedBehavior,
    /// `enableZombieObjects`.
    ZombieObjects,
}

/// The sanitizer toggles of a Test/Launch action (HM-38 scope:
/// "coverage/sanitizers"; the `enable*` attributes Xcode writes), carried
/// as a bit mask read through [`SanitizerKind`] (the five toggles are one
/// state, not five independent `bool` fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sanitizers {
    mask: u8,
}

impl Sanitizers {
    const ADDRESS: u8 = 1 << 0;
    const ADDRESS_STACK_USE_AFTER_RETURN: u8 = 1 << 1;
    const THREAD: u8 = 1 << 2;
    const UNDEFINED_BEHAVIOR: u8 = 1 << 3;
    const ZOMBIE_OBJECTS: u8 = 1 << 4;

    /// Sets one sanitizer toggle (the parser's writer).
    pub fn set(&mut self, kind: SanitizerKind, value: bool) {
        let bit = Self::bit(kind);
        if value {
            self.mask |= bit;
        } else {
            self.mask &= !bit;
        }
    }

    /// Whether one sanitizer is enabled.
    #[must_use]
    pub const fn enabled(&self, kind: SanitizerKind) -> bool {
        self.mask & Self::bit(kind) != 0
    }

    /// The mask bit of one sanitizer kind.
    const fn bit(kind: SanitizerKind) -> u8 {
        match kind {
            SanitizerKind::Address => Self::ADDRESS,
            SanitizerKind::AddressStackUseAfterReturn => Self::ADDRESS_STACK_USE_AFTER_RETURN,
            SanitizerKind::Thread => Self::THREAD,
            SanitizerKind::UndefinedBehavior => Self::UNDEFINED_BEHAVIOR,
            SanitizerKind::ZombieObjects => Self::ZOMBIE_OBJECTS,
        }
    }
}

/// One testable of the `TestAction` (`<TestableReference skipped = "NO">`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Testable {
    /// The buildable reference naming the test bundle.
    pub reference: BuildableRef,
    /// Whether the testable is skipped (recorded, not dropped).
    pub skipped: bool,
}

/// The `TestAction` (HM-38 scope: "`TestAction` testables/args/env/coverage/
/// sanitizers").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestAction {
    /// The build configuration the action uses (`Debug`).
    pub build_configuration: String,
    /// The testable references, document order.
    pub testables: Vec<Testable>,
    /// The action's command-line arguments.
    pub arguments: Vec<CommandLineArgument>,
    /// The action's environment variables.
    pub environment: Vec<EnvironmentVariable>,
    /// `codeCoverageEnabled`.
    pub coverage: bool,
    /// `shouldUseLaunchSchemeArgsEnv` (the test action reuses the launch
    /// arguments).
    pub should_use_launch_scheme_args_env: bool,
    /// The sanitizer toggles.
    pub sanitizers: Sanitizers,
}

/// The `LaunchAction` (HM-38 scope: "`LaunchAction` runnable/args/env").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchAction {
    /// The build configuration the action uses (`Debug`).
    pub build_configuration: String,
    /// The runnable product (`<BuildableProductRunnable>`).
    pub runnable: Option<BuildableRef>,
    /// The macro-expansion reference when the scheme launches a macro or
    /// tool (`<BuildableReference>` directly under `LaunchAction`).
    pub macro_expansion: Option<BuildableRef>,
    /// The action's command-line arguments.
    pub arguments: Vec<CommandLineArgument>,
    /// The action's environment variables.
    pub environment: Vec<EnvironmentVariable>,
    /// The sanitizer toggles.
    pub sanitizers: Sanitizers,
}

/// The `ArchiveAction` (HM-38 scope: "`ArchiveAction`").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchiveAction {
    /// The build configuration the action uses (`Release`).
    pub build_configuration: String,
    /// `revealArchiveInOrganizer` (Xcode default `YES`).
    pub reveal_archive_in_organizer: bool,
    /// `customArchiveName` when the scheme names the archive.
    pub custom_archive_name: Option<String>,
}

/// One scheme of the canonical IR (HM-38): the lowered `.xcscheme`
/// document or a derived (implicit) scheme. `implicit == true` marks the
/// autocreation rules' output (one scheme per target; HM-38 A4) — the
/// flag lets consumers tell a shipped `.xcscheme` from a derived one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scheme {
    /// The scheme name (the `.xcscheme` file stem; implicit schemes take
    /// the target name).
    pub name: String,
    /// The `version` attribute of the document (`"1.7"`), when carried.
    pub version: Option<String>,
    /// The `LastUpgradeVersion` attribute, when carried (a drift signal
    /// for the annual-compatibility milestones).
    pub last_upgrade_version: Option<String>,
    /// Whether this scheme was derived by the autocreation rules (HM-38
    /// A4) rather than lowered from a document.
    pub implicit: bool,
    /// The build action (every scheme carries one — the pin A2 rides it).
    pub build: BuildAction,
    /// The test action, when the scheme declares one.
    pub test: Option<TestAction>,
    /// The launch action, when the scheme declares one.
    pub launch: Option<LaunchAction>,
    /// The archive action, when the scheme declares one.
    pub archive: Option<ArchiveAction>,
}

impl Scheme {
    /// The `BuildAction` entries that participate in `action`, document
    /// order — the flags honored (HM-38 A2's flag half). The dependency
    /// graph ordering rides `scheme_build_order` (the importer seam).
    #[must_use]
    pub fn targets_for(&self, action: SchemeAction) -> Vec<&BuildableRef> {
        self.build
            .entries
            .iter()
            .filter(|entry| entry.build_for.allows(action))
            .map(|entry| &entry.reference)
            .collect()
    }
}

/// An xcodebuild `-destination` specifier (HM-38 A3): the parsed record of
/// a `key=value` list (`platform=iOS Simulator,name=iPhone 15,OS=latest`,
/// `generic/platform=iOS`, `platform=macOS,variant=Mac Catalyst`). Values
/// ride verbatim; the string parser (the importer seam) owns the
/// diagnostics for unknown keys and malformed text.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DestinationSpec {
    /// `platform=<value>` (or the `generic/platform=<value>` form).
    pub platform: Option<String>,
    /// True when the specifier used the `generic/platform=<platform>`
    /// form — a destination class, not a concrete device.
    pub generic: bool,
    /// `variant=<value>` (`Mac Catalyst`).
    pub variant: Option<String>,
    /// `arch=<value>`.
    pub arch: Option<String>,
    /// `device=<value>`.
    pub device: Option<String>,
    /// `name=<value>`.
    pub name: Option<String>,
    /// `id=<value>` (the device identifier).
    pub id: Option<String>,
    /// `OS=<value>` (`latest` rides verbatim).
    pub os: Option<String>,
}

impl DestinationSpec {
    /// The canonical rendering: the `generic/platform=<p>` form when
    /// generic, else the keys in the fixed order platform, variant, arch,
    /// device, name, id, OS (deterministic across runs; not the input's
    /// order).
    #[must_use]
    pub fn render(&self) -> String {
        if self.generic {
            return format!(
                "generic/platform={}",
                self.platform.as_deref().unwrap_or_default()
            );
        }
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        if let Some(platform) = &self.platform {
            pairs.push(("platform", platform));
        }
        if let Some(variant) = &self.variant {
            pairs.push(("variant", variant));
        }
        if let Some(arch) = &self.arch {
            pairs.push(("arch", arch));
        }
        if let Some(device) = &self.device {
            pairs.push(("device", device));
        }
        if let Some(name) = &self.name {
            pairs.push(("name", name));
        }
        if let Some(id) = &self.id {
            pairs.push(("id", id));
        }
        if let Some(os) = &self.os {
            pairs.push(("OS", os));
        }
        pairs
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}
