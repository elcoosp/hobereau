//! The declarative `Package.swift` subset parser (milestones/HM-21.md,
//! docs/ARCHITECTURE.md §A.5 importer lane).
//!
//! The subset: a leading `// swift-tools-version:` header, `import`
//! statements, and one `let package = Package(...)` call whose arguments
//! are `name`, `platforms`, `products`, `dependencies` and `targets`, with
//! the `.macOS(.v13)`-style platform cases, `.library/.executable`
//! products, `.package(url:|path:)` dependencies and the seven target
//! kinds of HM-21 (`.target`, `.executableTarget`, `.testTarget`, `.macro`,
//! `.plugin`, `.binaryTarget`, `.systemLibrary`), carrying string/`.member`
//! dependency entries, string/`.process/.copy` resources, `sources`,
//! `exclude`, `publicHeadersPath`, `pkgConfig` and the four flat settings
//! arrays (`swiftSettings`, `cSettings`, `cxxSettings`, `linkerSettings`).
//! Everything else — control flow, compiler directives, string
//! interpolation, conditional (`.when`) settings — is reported as an
//! [`UnsupportedReason`] naming the construct and its [`Span`], so the
//! caller falls back to `swift package dump-package` through the
//! [`hbr_exec::ToolDriver`] seam (HM-21 A1, A3).
//!
//! The parser is a pure function over text: it cannot spawn a subprocess,
//! which is the structural half of the A1 zero-subprocess guarantee. It is
//! total under proptest (HM-21 A4): arbitrary input produces a manifest or
//! an unsupported-reason, never a panic.

use std::collections::BTreeSet;
use std::fmt;

use hbr_diag::Span;

use crate::resolved::identity_for_url;
use serde::Serialize;

/// The file name the parser reports in spans. The parser sees text only;
/// the canonical `SwiftPM` manifest name is what callers display.
pub const MANIFEST_FILE: &str = "Package.swift";

/// Why a manifest is outside the declarative subset. Names the construct
/// and its span (HM-21 A3). Callers fall back to `dump-package` through
/// the `ToolDriver` seam when they see this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedReason {
    /// The construct the subset does not cover (`` `#if` compiler
    /// directive ``).
    pub construct: String,
    /// Why it is outside the subset.
    pub detail: String,
    /// The 1-based source range of the construct.
    pub span: Span,
}

impl UnsupportedReason {
    fn new(construct: impl Into<String>, detail: impl Into<String>, span: Span) -> Self {
        UnsupportedReason {
            construct: construct.into(),
            detail: detail.into(),
            span,
        }
    }
}

impl fmt::Display for UnsupportedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "manifest is outside the declarative subset: {} ({}..{}): {}",
            self.construct, self.span.start, self.span.end, self.detail
        )
    }
}

/// A platform declaration (`.macOS(.v13)`): the model platform name and
/// the raw version token (`v13`, `v14_0`), converted to `min_os` at
/// lowering time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlatformDecl {
    /// The lowercase platform name (`"macos"`).
    pub name: String,
    /// The raw `SwiftPM` version token (`"v13"`, `"v14_0"`), if declared.
    pub version: Option<String>,
}

/// The product kind of a `.library` / `.executable` product declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ProductKind {
    /// A library product, optionally declared dynamic.
    Library {
        /// `.library(type: .dynamic)`.
        dynamic: bool,
    },
    /// An executable product.
    Executable,
    /// A command/build-tool plugin product (`.plugin(...)`).
    Plugin,
}

/// A product declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProductDecl {
    /// The product name.
    pub name: String,
    /// The product kind.
    pub kind: ProductKind,
    /// The target names the product bundles.
    pub targets: Vec<String>,
}

/// The requirement kind a `.package(...)` declaration carries (HM-51,
/// additive): the rendered requirement text alone cannot distinguish
/// `from:` from `exact:`, so the parser records the kind it observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DependencyRequirementKind {
    /// `from: "1.2.0"` / `.upToNextMajor(from:)`.
    UpToNextMajor,
    /// `.upToNextMinor(from:)`.
    UpToNextMinor,
    /// `exact: "1.2.3"` / `.exact(from:)`.
    Exact,
    /// `.range(from: "1.0.0..<2.0.0")`.
    Range,
    /// `branch: "main"`.
    Branch,
    /// `revision: "<sha>"`.
    Revision,
}

/// A `.package(...)` dependency declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DependencyDecl {
    /// An explicit `name:` override.
    pub name: Option<String>,
    /// The repository URL for remote dependencies.
    pub url: Option<String>,
    /// The local path for path dependencies (no pin required).
    pub path: Option<String>,
    /// The declared requirement, rendered for the journal (pins live in
    /// `Package.resolved`).
    pub requirement: Option<String>,
    /// The requirement kind the parser observed (HM-51, additive; kept
    /// out of the rendered JSON when absent so the HM-21 golden shape
    /// stays byte-stable).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement_kind: Option<DependencyRequirementKind>,
    /// The trait gate (`condition: .when(traits:)`): the dependency
    /// rides exactly when one of the named traits is active (HM-50 A4).
    pub condition: Option<DependencyCondition>,
    /// The trait selection (`traits: [.defaults, "Name"]`): the traits
    /// the resolver would enable in the dependency itself (SE-0450
    /// consumer semantics; HM-50 A4).
    pub trait_selection: Vec<TraitSelection>,
}

/// The `condition: .when(platforms: [...], traits: [...])` gate of a
/// package or target dependency (HM-50 A4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DependencyCondition {
    /// The platforms the dependency applies to (lowercase names, no
    /// leading dot; empty = every platform).
    pub platforms: Vec<String>,
    /// The gate traits; the dependency rides when any of them is active.
    pub traits: Vec<String>,
}

impl DependencyCondition {
    /// Whether the condition admits `platform` (an empty platform list
    /// admits every platform).
    #[must_use]
    pub fn admits_platform(&self, platform: &str) -> bool {
        self.platforms.is_empty()
            || self
                .platforms
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(platform))
    }
}

/// One entry of a dependency's `traits:` selection list (SE-0450): the
/// reserved `.defaults` member or a named trait of the dependency.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TraitSelection {
    /// `.defaults` — re-enables the dependency's default traits.
    Defaults,
    /// A named trait of the dependency.
    Named(String),
}

/// One declared package trait (`traits: [.trait(name:...)]`, SE-0450,
/// HM-50 A4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraitDecl {
    /// The trait name (the reserved `default`/`defaults` names ride only
    /// as the `.default` member, flagged in `is_default`).
    pub name: String,
    /// The declared `description:`.
    pub description: Option<String>,
    /// The traits this declaration composes (`enabledTraits:`).
    pub enabled_traits: Vec<String>,
    /// Whether the declaration is the special `.default` member (the
    /// trait list active unless explicitly disabled).
    pub is_default: bool,
}

impl DependencyDecl {
    /// Whether the dependency is remote (URL-based) and thus needs a pin.
    #[must_use]
    pub const fn is_remote(&self) -> bool {
        self.url.is_some()
    }
}

/// Maps a requirement label or positional member onto its kind (HM-51).
pub(crate) fn requirement_kind_for_label(label: &str) -> Option<DependencyRequirementKind> {
    match label {
        "from" => Some(DependencyRequirementKind::UpToNextMajor),
        "exact" => Some(DependencyRequirementKind::Exact),
        "revision" => Some(DependencyRequirementKind::Revision),
        "branch" => Some(DependencyRequirementKind::Branch),
        _ => None,
    }
}

/// The capability of a `.plugin(name:, capability:)` target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PluginCapability {
    /// `.buildTool` — a build-tool plugin.
    BuildTool,
    /// `.macro` — a compiler macro plugin.
    Macro,
}

impl PluginCapability {
    /// The `SwiftPM` member name (`"buildTool"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            PluginCapability::BuildTool => "buildTool",
            PluginCapability::Macro => "macro",
        }
    }
}

/// One `.plugin(name:, package:)` entry of a target's `plugins:` argument
/// (HM-53): the plugin target the declaring target attaches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PluginUsage {
    /// The declared plugin target name (resolves within the package
    /// unless `package` names the providing package).
    pub name: String,
    /// The declared `package:` reference (`nil` resolves inside the
    /// package).
    pub package: Option<String>,
}

/// Where a `.binaryTarget` provides its artifact from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum BinaryLocation {
    /// A vendored artifact next to the package: `path:`.
    Path(String),
    /// A remote artifact: `url:` with its `checksum:`.
    Url {
        /// The artifact URL.
        url: String,
        /// The declared checksum, when present.
        checksum: Option<String>,
    },
}

/// The kind of a declared target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TargetKind {
    /// `.target` — a library target.
    Library {
        /// `.target` with `type: .dynamic`.
        dynamic: bool,
    },
    /// `.executableTarget`.
    Executable,
    /// `.testTarget`.
    Test,
    /// `.macro` — a compiler macro implementation target.
    Macro,
    /// `.plugin` — a build-tool or macro plugin.
    Plugin {
        /// The declared capability.
        capability: PluginCapability,
    },
    /// `.binaryTarget` — a prebuilt artifact consumed as-is.
    Binary {
        /// Where the artifact comes from.
        location: BinaryLocation,
    },
    /// `.systemLibrary` — a shim over a system-installed library.
    SystemLibrary,
}

/// One entry of a target's settings array (HM-21 scope: "settings
/// arrays").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SettingEntry {
    /// A bare string entry (the legacy conditional-target form).
    Literal(String),
    /// A `.member("arg", ...)` call with literal string arguments.
    Member {
        /// The member name without the dot (`enableUpcomingFeature`).
        member: String,
        /// The literal string arguments.
        args: Vec<String>,
    },
}

impl SettingEntry {
    /// Builds a [`SettingEntry::Member`] from a name and its string
    /// arguments (the readable form tests and the example use).
    #[must_use]
    pub fn member(name: &str, args: &[&str]) -> Self {
        SettingEntry::Member {
            member: name.to_owned(),
            args: args.iter().map(ToString::to_string).collect(),
        }
    }
}

/// One dependency entry of a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TargetDependency {
    /// A bare string or `.byName(name:)`.
    ByName(String),
    /// `.target(name:)`.
    Target(String),
    /// `.product(name:, package:, condition:)`.
    Product {
        /// The product name in the other package.
        name: String,
        /// The package the product comes from.
        package: String,
        /// The `.when(...)` condition; `None` = unconditional.
        #[serde(skip_serializing_if = "Option::is_none")]
        condition: Option<DependencyCondition>,
    },
}

impl TargetDependency {
    /// The dependency name a lowered model edge carries.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            TargetDependency::Product { name, .. }
            | TargetDependency::ByName(name)
            | TargetDependency::Target(name) => name,
        }
    }

    /// Whether the dependency participates in a macOS build: a product
    /// condition whose platform list omits macOS excludes the edge. A
    /// trait-only condition stays active here (traits resolve elsewhere).
    #[must_use]
    pub fn is_active_on_macos(&self) -> bool {
        match self {
            TargetDependency::Product {
                condition: Some(condition),
                ..
            } => condition.admits_platform("macos"),
            _ => true,
        }
    }
}

/// The rule attached to a resource declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ResourceRule {
    /// `.process(...)` (the default for bare strings).
    Process,
    /// `.copy(...)`.
    Copy,
}

/// A resource declaration on a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResourceDecl {
    /// The resource path, relative to the target path.
    pub path: String,
    /// The declared rule.
    pub rule: ResourceRule,
}

/// A declared target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TargetDecl {
    /// The target name.
    pub name: String,
    /// The target kind.
    pub kind: TargetKind,
    /// The declared `path:` override; `SwiftPM` defaults apply otherwise.
    pub path: Option<String>,
    /// The dependency entries.
    pub dependencies: Vec<TargetDependency>,
    /// The resource declarations (A3: resource bundles lower into the
    /// model).
    pub resources: Vec<ResourceDecl>,
    /// The `exclude:` globs; preserved for the compile stage (HM-24),
    /// which materializes the file list from the target path.
    pub exclude: Vec<String>,
    /// The declared `sources:` directories; empty when `SwiftPM`'s
    /// implicit on-disk scan applies.
    pub sources: Vec<String>,
    /// The declared `publicHeadersPath:` directory.
    pub public_headers_path: Option<String>,
    /// The declared `pkgConfig:` name of a `.systemLibrary` target.
    pub pkg_config: Option<String>,
    /// The declared `plugins:` attachments (HM-53): the build-tool or
    /// command plugins the target runs, in declaration order.
    pub plugins: Vec<PluginUsage>,
    /// The `swiftSettings:` array.
    pub swift_settings: Vec<SettingEntry>,
    /// The `cSettings:` array.
    pub c_settings: Vec<SettingEntry>,
    /// The `cxxSettings:` array.
    pub cxx_settings: Vec<SettingEntry>,
    /// The `linkerSettings:` array.
    pub linker_settings: Vec<SettingEntry>,
}

impl TargetDecl {
    /// Whether the target produces a runnable product.
    #[must_use]
    pub const fn is_executable(&self) -> bool {
        matches!(self.kind, TargetKind::Executable)
    }

    /// Whether the target is a test bundle.
    #[must_use]
    pub const fn is_test(&self) -> bool {
        matches!(self.kind, TargetKind::Test)
    }
}

/// The parsed declarative package manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PackageManifest {
    /// The `swift-tools-version` header value, if present.
    pub tools_version: Option<String>,
    /// The package name.
    pub name: String,
    /// The declared platforms.
    pub platforms: Vec<PlatformDecl>,
    /// The declared products.
    pub products: Vec<ProductDecl>,
    /// The declared package dependencies.
    pub dependencies: Vec<DependencyDecl>,
    /// The declared targets.
    pub targets: Vec<TargetDecl>,
    /// The declared package traits (HM-50 A4, SE-0450).
    pub traits: Vec<TraitDecl>,
    /// The package-level Swift language versions (`swiftLanguageVersions: [.v5]`,
    /// rendered as `["5"]` by `dump-package`); the first entry sets the default
    /// `SWIFT_VERSION` for every target.
    pub swift_language_versions: Vec<String>,
}

impl PackageManifest {
    /// Whether the macOS target graph excludes `dependency`: at least one
    /// target product dependency names the package, and every such edge
    /// carries a platform condition that omits macOS. `SwiftPM` prunes such
    /// package dependencies from resolution and `Package.resolved` (the
    /// `combine-schedulers`/`opencombine` case), so no pin is required and
    /// the inactive edge never lowers. A dependency no target references
    /// stays required (the HM-22 fail-closed contract).
    #[must_use]
    pub fn is_platform_excluded_on_macos(&self, dependency: &DependencyDecl) -> bool {
        let names = dependency_match_names(dependency);
        let mut referenced = false;
        let mut active = false;
        for target in &self.targets {
            for edge in &target.dependencies {
                let TargetDependency::Product { package, .. } = edge else {
                    continue;
                };
                if !names.iter().any(|name| name.eq_ignore_ascii_case(package)) {
                    continue;
                }
                referenced = true;
                if edge.is_active_on_macos() {
                    active = true;
                }
            }
        }
        referenced && !active
    }

    /// Whether the macOS build graph does not use `dependency`, following
    /// `SwiftPM`'s pruning: when the package declares products, only the
    /// targets reachable from those products count (an executable
    /// benchmark target's dependency is pruned from the resolution and
    /// `Package.resolved` — `swift-identified-collections`'s
    /// `swift-collections-benchmark`), and a dependency no reachable
    /// target references is unused. A manifest without products keeps the
    /// HM-22 fail-closed contract: an unreferenced remote dependency stays
    /// required and only platform-excluded edges prune.
    #[must_use]
    pub fn is_unused_on_macos(&self, dependency: &DependencyDecl) -> bool {
        let names = dependency_match_names(dependency);
        let reachable = self.product_reachable_targets();
        let internal: BTreeSet<&str> = self
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .chain(self.products.iter().map(|product| product.name.as_str()))
            .collect();
        let mut referenced = false;
        let mut active = false;
        for target in &self.targets {
            if let Some(reachable) = &reachable
                && !reachable.contains(&target.name)
            {
                continue;
            }
            for edge in &target.dependencies {
                // An external by-name edge could name any dependency's
                // product; stay conservative and keep every dependency.
                if let TargetDependency::ByName(name) = edge
                    && !internal.contains(name.as_str())
                {
                    return false;
                }
                let TargetDependency::Product { package, .. } = edge else {
                    continue;
                };
                if !names.iter().any(|name| name.eq_ignore_ascii_case(package)) {
                    continue;
                }
                referenced = true;
                if edge.is_active_on_macos() {
                    active = true;
                }
            }
        }
        if reachable.is_some() {
            !active
        } else {
            referenced && !active
        }
    }

    /// The targets reachable from the declared products through internal
    /// target edges, or `None` when the manifest declares no products (the
    /// legacy fail-closed rule applies).
    fn product_reachable_targets(&self) -> Option<BTreeSet<String>> {
        if self.products.is_empty() {
            return None;
        }
        let target_names: BTreeSet<&str> = self
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect();
        let mut reachable = BTreeSet::new();
        let mut queue: Vec<String> = self
            .products
            .iter()
            .flat_map(|product| product.targets.iter().cloned())
            .collect();
        while let Some(name) = queue.pop() {
            if !reachable.insert(name.clone()) {
                continue;
            }
            let Some(target) = self.targets.iter().find(|target| target.name == name) else {
                continue;
            };
            for edge in &target.dependencies {
                match edge {
                    TargetDependency::Target(dep) | TargetDependency::ByName(dep)
                        if target_names.contains(dep.as_str()) =>
                    {
                        queue.push(dep.clone());
                    }
                    _ => {}
                }
            }
        }
        Some(reachable)
    }
}

/// The names a declared package dependency answers to in a target product
/// edge: its explicit `name:`, its URL-derived identity and its path-derived
/// identity (all compared case-insensitively).
fn dependency_match_names(dependency: &DependencyDecl) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(name) = &dependency.name {
        names.insert(name.to_ascii_lowercase());
    }
    if let Some(url) = &dependency.url {
        names.insert(identity_for_url(url).to_ascii_lowercase());
    }
    if let Some(path) = &dependency.path {
        names.insert(identity_for_url(path).to_ascii_lowercase());
    }
    names
}

/// Words that make a manifest imperative (control flow and declarations).
const FORBIDDEN_WORDS: [&str; 15] = [
    "if",
    "for",
    "while",
    "switch",
    "guard",
    "do",
    "func",
    "var",
    "class",
    "struct",
    "enum",
    "extension",
    "return",
    "in",
    "defer",
];

/// A token with its source span — spans ride through the whole parse so
/// every [`UnsupportedReason`] can name where it fired (HM-21 A3).
#[derive(Clone, Debug, PartialEq)]
struct Token {
    kind: TokenKind,
    span: Span,
}

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Word(String),
    Str(String),
    Punct(char),
}

impl Token {
    fn describe(&self) -> String {
        match &self.kind {
            TokenKind::Word(word) => format!("`{word}`"),
            TokenKind::Str(_) => "a string literal".to_owned(),
            TokenKind::Punct(ch) => format!("`{ch}`"),
        }
    }
}

/// Maps byte offsets to 1-based [`Position`]s for [`Span`] construction.
struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

fn unsupported(
    span: Span,
    construct: impl Into<String>,
    detail: impl Into<String>,
) -> UnsupportedReason {
    UnsupportedReason::new(construct, detail, span)
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0_usize];
        for (offset, ch) in text.char_indices() {
            if ch == '\n' {
                starts.push(offset + 1);
            }
        }
        LineIndex { text, starts }
    }

    /// The 1-based position of `offset` (columns count `char`s, not bytes,
    /// so multibyte literals shift the column correctly). Offsets that
    /// land inside a multibyte char snap back to the nearest boundary —
    /// the parser is total over arbitrary input (HM-21 A4).
    fn position(&self, offset: usize) -> hbr_diag::Position {
        let mut offset = offset.min(self.text.len());
        while offset > 0 && !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line_index = self.starts.partition_point(|&start| start <= offset) - 1;
        let line_start = self.starts[line_index];
        let column = self.text[line_start..offset].chars().count();
        // A manifest beyond u32 lines/columns is beyond parsing too; the
        // saturating conversion keeps the mapper total (HM-21 A4).
        hbr_diag::Position {
            line: u32::try_from(line_index + 1).unwrap_or(u32::MAX),
            column: u32::try_from(column + 1).unwrap_or(u32::MAX),
        }
    }

    /// The span covering `offset .. offset + length` (clamped to the text).
    fn span(&self, offset: usize, length: usize) -> Span {
        let end = offset.saturating_add(length).min(self.text.len());
        Span::new(
            MANIFEST_FILE,
            self.position(offset).line,
            self.position(offset).column,
            self.position(end).line,
            self.position(end).column,
        )
    }
}

type CharStream<'a> = std::iter::Peekable<Box<dyn Iterator<Item = (usize, char)> + 'a>>;

/// Scans a string literal after the opening quote; `\(...)` interpolation
/// is the subset boundary the dump fallback exists for.
fn scan_string(
    chars: &mut CharStream<'_>,
    index: &LineIndex<'_>,
    open: usize,
) -> Result<(String, usize), UnsupportedReason> {
    let mut value = String::new();
    loop {
        match chars.next() {
            Some((end, '"')) => return Ok((value, end)),
            Some((offset, '\\')) => match chars.next() {
                Some((_, '"')) => value.push('"'),
                Some((_, '\\')) => value.push('\\'),
                Some((_, 'n')) => value.push('\n'),
                Some((_, 't')) => value.push('\t'),
                Some((_, 'r')) => value.push('\r'),
                Some((at, '(')) => {
                    return Err(unsupported(
                        index.span(open, at + 1 - open),
                        "string interpolation `\\(...)`",
                        "interpolated strings are outside the declarative subset",
                    ));
                }
                Some((_, other)) => {
                    return Err(unsupported(
                        index.span(offset, other.len_utf8()),
                        "the string escape",
                        format!("unsupported string escape \\{other}"),
                    ));
                }
                None => {
                    return Err(unsupported(
                        index.span(open, index.text.len() - open),
                        "the string literal",
                        "unterminated string literal",
                    ));
                }
            },
            Some((_, inner)) => value.push(inner),
            None => {
                return Err(unsupported(
                    index.span(open, index.text.len() - open),
                    "the string literal",
                    "unterminated string literal",
                ));
            }
        }
    }
}

/// Scans a `//` or `/* */` comment after the leading slash.
fn scan_comment(
    chars: &mut CharStream<'_>,
    index: &LineIndex<'_>,
    slash: usize,
) -> Result<(), UnsupportedReason> {
    match chars.next() {
        Some((_, '/')) => {
            for (_, inner) in chars.by_ref() {
                if inner == '\n' {
                    break;
                }
            }
            Ok(())
        }
        Some((_, '*')) => loop {
            match chars.next() {
                Some((_, '*')) if chars.peek().is_some_and(|&(_, ch)| ch == '/') => {
                    chars.next();
                    return Ok(());
                }
                Some(_) => {}
                None => {
                    return Err(unsupported(
                        index.span(slash, index.text.len() - slash),
                        "the block comment",
                        "unterminated block comment",
                    ));
                }
            }
        },
        Some((_, other)) => Err(unsupported(
            index.span(slash, other.len_utf8()),
            "the bare `/`",
            "a bare `/` outside a comment is outside the subset",
        )),
        None => Err(unsupported(
            index.span(slash, 1),
            "the bare `/`",
            "a bare `/` outside a comment is outside the subset",
        )),
    }
}

/// Reads the `swift-tools-version` header and tokenizes the rest.
fn tokenize(text: &str) -> Result<(Option<String>, Vec<Token>, LineIndex<'_>), UnsupportedReason> {
    let index = LineIndex::new(text);
    let lead = text.len() - text.trim_start().len();
    if !text[lead..].starts_with("// swift-tools-version") {
        return Err(unsupported(
            index.span(lead, 24.min(text.len() - lead)),
            "the `// swift-tools-version:` header",
            "the manifest must start with a `// swift-tools-version:` header",
        ));
    }
    let header_at = lead;
    let after_prefix = header_at + "// swift-tools-version".len();
    let rest = &text[after_prefix..];
    let separator_shift = rest.find([':', ';']).ok_or_else(|| {
        unsupported(
            index.span(after_prefix, rest.len()),
            "the `// swift-tools-version:` header",
            "the tools-version header is missing its `:` separator",
        )
    })? + 1;
    let separator_end = after_prefix + separator_shift;
    let version_start = text[separator_end..]
        .find(|ch| !matches!(ch, ' ' | '\t'))
        .map_or(text.len(), |shift| separator_end + shift);
    let version_len: usize = text[version_start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .map(char::len_utf8)
        .sum();
    if version_len == 0 {
        return Err(unsupported(
            index.span(version_start, 8.min(text.len() - version_start)),
            "the `// swift-tools-version:` header",
            "the tools-version header has no version number",
        ));
    }
    let version = Some(text[version_start..version_start + version_len].to_owned());

    let body_start = text[header_at..]
        .find('\n')
        .map_or(text.len(), |newline| header_at + newline + 1);

    let mut tokens = Vec::new();
    // Absolute char indices: the scan helpers build spans against the full
    // text, so the stream must carry whole-document offsets.
    let body: Box<dyn Iterator<Item = (usize, char)>> = Box::new(
        text.char_indices()
            .skip_while(move |&(offset, _)| offset < body_start),
    );
    let mut chars: CharStream = body.peekable();
    while let Some(&(at, ch)) = chars.peek() {
        match ch {
            ch if ch.is_whitespace() => {
                chars.next();
            }
            '/' => {
                chars.next();
                scan_comment(&mut chars, &index, at)?;
            }
            '"' => {
                chars.next();
                let (value, end) = scan_string(&mut chars, &index, at)?;
                tokens.push(Token {
                    kind: TokenKind::Str(value),
                    span: index.span(at, end + 1 - at),
                });
            }
            '#' => {
                chars.next();
                return Err(scan_directive(&mut chars, &index, at));
            }
            '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | '=' => {
                chars.next();
                tokens.push(Token {
                    kind: TokenKind::Punct(ch),
                    span: index.span(at, ch.len_utf8()),
                });
            }
            '.' => {
                tokens.push(scan_dot_member(&mut chars, &index, at)?);
            }
            ch if ch.is_ascii_alphanumeric() || ch == '_' => {
                tokens.push(scan_word(&mut chars, &index, at)?);
            }
            other => {
                chars.next();
                return Err(unsupported(
                    index.span(at, other.len_utf8()),
                    format!("the `{other}` character"),
                    "the character is outside the subset",
                ));
            }
        }
    }
    Ok((version, tokens, index))
}

/// Reads a `#`-directive word and reports it as imperative (A3).
fn scan_directive(
    chars: &mut CharStream<'_>,
    index: &LineIndex<'_>,
    at: usize,
) -> UnsupportedReason {
    let mut directive = String::new();
    while let Some(&(_, inner)) = chars.peek() {
        if inner.is_ascii_alphanumeric() {
            directive.push(inner);
            chars.next();
        } else {
            break;
        }
    }
    unsupported(
        index.span(at, 1 + directive.len()),
        format!("`#{directive}` compiler directive"),
        "compiler directives make the manifest imperative",
    )
}

/// Reads a `.member` word after the dot; a bare `.` is outside the subset.
fn scan_dot_member(
    chars: &mut CharStream<'_>,
    index: &LineIndex<'_>,
    at: usize,
) -> Result<Token, UnsupportedReason> {
    chars.next();
    // A `.` before a word is part of an enum member; before anything
    // else it is outside the subset.
    let mut word = String::new();
    while let Some(&(_, inner)) = chars.peek() {
        if inner.is_ascii_alphanumeric() || inner == '_' {
            word.push(inner);
            chars.next();
        } else {
            break;
        }
    }
    if word.is_empty() {
        return Err(unsupported(
            index.span(at, 1),
            "a bare `.`",
            "a bare `.` outside a member is outside the subset",
        ));
    }
    let word_len = 1 + word.len();
    Ok(Token {
        kind: TokenKind::Word(format!(".{word}")),
        span: index.span(at, word_len),
    })
}

/// Reads a bare word and rejects the imperative statements (A3).
fn scan_word(
    chars: &mut CharStream<'_>,
    index: &LineIndex<'_>,
    at: usize,
) -> Result<Token, UnsupportedReason> {
    let mut word = String::new();
    while let Some(&(_, inner)) = chars.peek() {
        if inner.is_ascii_alphanumeric() || inner == '_' {
            word.push(inner);
            chars.next();
        } else {
            break;
        }
    }
    if FORBIDDEN_WORDS.contains(&word.as_str()) {
        return Err(unsupported(
            index.span(at, word.len()),
            format!("the `{word}` statement"),
            "control flow and declarations make the manifest imperative",
        ));
    }
    let word_len = word.len();
    Ok(Token {
        kind: TokenKind::Word(word),
        span: index.span(at, word_len),
    })
}

struct ArgParser {
    tokens: Vec<Token>,
    pos: usize,
    end_span: Span,
}

impl ArgParser {
    fn new(tokens: Vec<Token>, index: &LineIndex<'_>) -> Self {
        ArgParser {
            tokens,
            pos: 0,
            end_span: index.span(index.text.len(), 0),
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn expect_punct(&mut self, ch: char, what: &str) -> Result<(), UnsupportedReason> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Punct(p),
                ..
            }) if p == ch => Ok(()),
            Some(token) => {
                let described = token.describe();
                Err(unsupported(
                    token.span,
                    format!("the {what}"),
                    format!("expected {ch:?}, found {described}"),
                ))
            }
            None => Err(unsupported(
                self.end_span.clone(),
                format!("the {what}"),
                format!("expected {ch:?} at the end of the manifest"),
            )),
        }
    }

    fn expect_word(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Word(word),
                ..
            }) => Ok(word),
            Some(token) => {
                let described = token.describe();
                Err(unsupported(
                    token.span,
                    format!("the {what}"),
                    format!("expected {what}, found {described}"),
                ))
            }
            None => Err(unsupported(
                self.end_span.clone(),
                format!("the {what}"),
                format!("expected {what} at the end of the manifest"),
            )),
        }
    }

    fn expect_str(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Str(value),
                ..
            }) => Ok(value),
            Some(token) => {
                let described = token.describe();
                Err(unsupported(
                    token.span,
                    format!("the {what}"),
                    format!("expected {what}, found {described}"),
                ))
            }
            None => Err(unsupported(
                self.end_span.clone(),
                format!("the {what}"),
                format!("expected {what} at the end of the manifest"),
            )),
        }
    }

    /// Parses `[ value, value, ]` with optional trailing commas.
    fn parse_array<T>(
        &mut self,
        element: impl Fn(&mut Self) -> Result<T, UnsupportedReason>,
    ) -> Result<Vec<T>, UnsupportedReason> {
        self.expect_punct('[', "array opener")?;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                None => {
                    return Err(unsupported(
                        self.end_span.clone(),
                        "the array",
                        "unterminated array",
                    ));
                }
                Some(Token {
                    kind: TokenKind::Punct(']'),
                    ..
                }) => {
                    self.next();
                    return Ok(items);
                }
                Some(Token {
                    kind: TokenKind::Punct(','),
                    ..
                }) => {
                    self.next();
                }
                Some(_) => items.push(element(self)?),
            }
        }
    }

    /// Expects the single `name:` label used by `.target(name:)` and
    /// `.byName(name:)` entries.
    fn expect_label(&mut self, label: &str) -> Result<(), UnsupportedReason> {
        let word = self.expect_word(&format!("the `{label}:` label"))?;
        if word != label {
            return Err(unsupported(
                self.tokens
                    .get(self.pos.saturating_sub(1))
                    .map_or_else(|| self.end_span.clone(), |token| token.span.clone()),
                format!("the `{label}:` label"),
                format!("expected `{label}:`, found `{word}`"),
            ));
        }
        self.expect_punct(':', &format!("after the `{label}` label"))
    }

    /// Parses a `.word` enum member (the leading dot is part of the token).
    fn expect_dot_word(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        let word = self.expect_word(what)?;
        let stripped = word.strip_prefix('.').ok_or_else(|| {
            unsupported(
                self.tokens
                    .get(self.pos.saturating_sub(1))
                    .map_or_else(|| self.end_span.clone(), |token| token.span.clone()),
                format!("the {what}"),
                format!("expected {what} as a `.member`, found `{word}`"),
            )
        })?;
        Ok(stripped.to_owned())
    }
}

/// The maximum manifest size the declarative subset parses (HM-118 A2):
/// a larger `Package.swift` takes the dump-package fallback path.
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// Parses a declarative `Package.swift` (the subset documented in the
/// module header). Pure text in, manifest or unsupported-reason out.
///
/// # Errors
///
/// [`UnsupportedReason`] naming the construct and its [`Span`] (HM-21 A3)
/// when the manifest uses anything outside the subset; callers fall back
/// to `dump-package` through the `ToolDriver` seam.
pub fn parse_manifest(text: &str) -> Result<PackageManifest, UnsupportedReason> {
    // HM-118 A2: the manifest is untrusted project input; a file over the
    // parse limit is outside the declarative subset by size and takes the
    // documented dump-package fallback path (the typed reason carries the
    // limit, HM-21 A3 style).
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(UnsupportedReason::new(
            "the manifest size",
            format!(
                "the manifest is {} bytes over the {MAX_MANIFEST_BYTES}-byte parse limit",
                text.len() - MAX_MANIFEST_BYTES
            ),
            Span::new(MANIFEST_FILE, 1, 1, 1, 1),
        ));
    }
    let (tools_version, tokens, index) = tokenize(text)?;
    let mut parser = ArgParser::new(tokens, &index);

    while matches!(
        parser.peek(),
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) if word == "import"
    ) {
        parser.next();
        parser.expect_word("the module name after `import`")?;
    }

    expect_package_prelude(&mut parser)?;

    let mut manifest = PackageManifest {
        tools_version,
        ..PackageManifest::default()
    };
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `Package(...)` call",
                    "unterminated Package(...) call",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', &format!("after the `{label}` label"))?;
                parse_package_label(&mut parser, &label, &mut manifest)?;
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the `Package(...)` argument list",
                    format!("expected an argument label, found {}", token.describe()),
                ));
            }
        }
    }
    if parser.pos != parser.tokens.len() {
        return Err(unsupported(
            parser
                .tokens
                .get(parser.pos)
                .map_or_else(|| parser.end_span.clone(), |token| token.span.clone()),
            "code after the `Package(...)` call",
            "code after the Package(...) call is outside the subset",
        ));
    }
    Ok(manifest)
}

/// Consumes `import` statements and the `let package = Package(` prelude.
fn expect_package_prelude(parser: &mut ArgParser) -> Result<(), UnsupportedReason> {
    while matches!(
        parser.peek(),
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) if word == "import"
    ) {
        parser.next();
        parser.expect_word("the module name after `import`")?;
    }
    let first = parser.expect_word("`let package = Package(...)`")?;
    let first_span = current_span(parser);
    if first != "let" {
        return Err(unsupported(
            first_span,
            "the `let package = Package(...)` prelude",
            format!("expected `let`, found `{first}`"),
        ));
    }
    let second = parser.expect_word("the `package` binding")?;
    if second != "package" {
        return Err(unsupported(
            first_span,
            "the `let` variable declaration",
            format!(
                "expected the `package` binding, found the variable `{second}`; only \
                 `let package = Package(...)` is in the subset"
            ),
        ));
    }
    parser.expect_punct('=', "in `let package = Package(...)`")?;
    let word = parser.expect_word("`Package`")?;
    if word != "Package" {
        return Err(unsupported(
            parser
                .tokens
                .get(parser.pos.saturating_sub(1))
                .map_or_else(|| parser.end_span.clone(), |token| token.span.clone()),
            "the `let package = Package(...)` prelude",
            format!("expected `Package`, found `{word}`"),
        ));
    }
    parser.expect_punct('(', "to open the Package arguments")
}

/// Dispatches one `Package(...)` argument label into the manifest.
fn parse_package_label(
    parser: &mut ArgParser,
    label: &str,
    manifest: &mut PackageManifest,
) -> Result<(), UnsupportedReason> {
    match label {
        "name" => manifest.name = parser.expect_str("the package name")?,
        "platforms" => {
            manifest.platforms = parser.parse_array(parse_platform)?;
        }
        "products" => {
            manifest.products = parser.parse_array(parse_product)?;
        }
        "dependencies" => {
            manifest.dependencies = parser.parse_array(parse_dependency)?;
        }
        "targets" => {
            manifest.targets = parser.parse_array(parse_target)?;
        }
        "traits" => {
            manifest.traits = parser.parse_array(parse_trait)?;
        }
        other => {
            return Err(unsupported(
                parser
                    .tokens
                    .get(parser.pos.saturating_sub(1))
                    .map_or_else(|| parser.end_span.clone(), |token| token.span.clone()),
                format!("the `{other}` Package argument"),
                format!("unsupported Package argument `{other}`"),
            ));
        }
    }
    Ok(())
}

fn parse_platform(parser: &mut ArgParser) -> Result<PlatformDecl, UnsupportedReason> {
    let name = parser.expect_dot_word("a platform member")?.to_lowercase();
    if !matches!(
        name.as_str(),
        "macos" | "ios" | "tvos" | "watchos" | "visionos" | "linux"
    ) {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{name}` platform member"),
            format!("unknown platform member {name:?}"),
        ));
    }
    let version = if matches!(
        parser.peek(),
        Some(Token {
            kind: TokenKind::Punct('('),
            ..
        })
    ) {
        parser.next();
        let version = parser.expect_dot_word("a platform version token")?;
        parser.expect_punct(')', "after the platform version")?;
        Some(version)
    } else {
        None
    };
    Ok(PlatformDecl { name, version })
}

/// The span of the token just consumed (the one an error is about), or the
/// end-of-manifest span when the stream ran dry.
fn current_span(parser: &ArgParser) -> Span {
    parser
        .tokens
        .get(parser.pos.saturating_sub(1))
        .map_or_else(|| parser.end_span.clone(), |token| token.span.clone())
}

fn parse_product(parser: &mut ArgParser) -> Result<ProductDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a product kind")?;
    parser.expect_punct('(', "after the product kind")?;
    let (mut decl_kind, mut name, mut targets) = match kind.as_str() {
        "library" => (ProductKind::Library { dynamic: false }, None, Vec::new()),
        "executable" => (ProductKind::Executable, None, Vec::new()),
        "plugin" => (ProductKind::Plugin, None, Vec::new()),
        other => {
            return Err(unsupported(
                current_span(parser),
                format!("the `.{other}` product kind"),
                format!("unsupported product kind {other:?}"),
            ));
        }
    };
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the product declaration",
                    "unterminated product declaration",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the product label")?;
                match label.as_str() {
                    "name" => name = Some(parser.expect_str("the product name")?),
                    "targets" => {
                        targets =
                            parser.parse_array(|parser| parser.expect_str("a target name"))?;
                    }
                    "type" => {
                        let value = parser.expect_dot_word("a product type")?;
                        match value.as_str() {
                            "dynamic" => {
                                decl_kind = ProductKind::Library { dynamic: true };
                            }
                            "static" => {
                                decl_kind = ProductKind::Library { dynamic: false };
                            }
                            other => {
                                return Err(unsupported(
                                    current_span(parser),
                                    format!("the `.{other}` product type"),
                                    format!("unknown product type {other:?}"),
                                ));
                            }
                        }
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` product argument"),
                            format!("unsupported product argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the product declaration",
                    format!(
                        "expected a product argument label, found {}",
                        token.describe()
                    ),
                ));
            }
        }
    }
    let name = name.ok_or_else(|| {
        unsupported(
            parser.end_span.clone(),
            "the product declaration",
            "a product declaration needs name:",
        )
    })?;
    Ok(ProductDecl {
        name,
        kind: decl_kind,
        targets,
    })
}

fn parse_dependency(parser: &mut ArgParser) -> Result<DependencyDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a dependency kind")?;
    if kind != "package" {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{kind}` dependency kind"),
            format!("unsupported dependency kind {kind:?}"),
        ));
    }
    parser.expect_punct('(', "after `.package`")?;
    let mut decl = DependencyDecl {
        name: None,
        url: None,
        path: None,
        requirement: None,
        requirement_kind: None,
        condition: None,
        trait_selection: Vec::new(),
    };
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `.package` declaration",
                    "unterminated .package declaration",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(word),
                ..
            }) => {
                let word = word.clone();
                parser.next();
                if let Some(member) = word.strip_prefix('.') {
                    // Positional requirement members: `.upToNextMajor(from: "1.0")`.
                    parse_positional_requirement(parser, member, &mut decl)?;
                    continue;
                }
                parser.expect_punct(':', &format!("after the `{word}` label"))?;
                match word.as_str() {
                    "name" => decl.name = Some(parser.expect_str("the dependency name")?),
                    "url" => decl.url = Some(parser.expect_str("the dependency URL")?),
                    "path" => decl.path = Some(parser.expect_str("the dependency path")?),
                    "from" | "exact" | "revision" | "branch" => {
                        decl.requirement = Some(parser.expect_str("the requirement value")?);
                        decl.requirement_kind = requirement_kind_for_label(&word);
                    }
                    "condition" => {
                        decl.condition = Some(parse_dependency_condition(parser)?);
                    }
                    "traits" => {
                        decl.trait_selection = parser.parse_array(parse_trait_selection)?;
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` dependency argument"),
                            format!("unsupported dependency argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the `.package` declaration",
                    format!("expected a dependency argument, found {}", token.describe()),
                ));
            }
        }
    }
    if decl.url.is_none() && decl.path.is_none() {
        return Err(unsupported(
            parser.end_span.clone(),
            "the `.package` declaration",
            "a .package declaration needs either url: or path:",
        ));
    }
    Ok(decl)
}

/// Parses `condition: .when(platforms: [...], traits: [...])` into the
/// dependency gate (HM-50 A4; platform conditions added for the
/// HM-55 corpus `combine-schedulers` shape). Other `.when` arguments stay
/// outside the declarative subset (the dump fallback owns them).
fn parse_dependency_condition(
    parser: &mut ArgParser,
) -> Result<DependencyCondition, UnsupportedReason> {
    let member = parser.expect_dot_word("the condition member")?;
    if member != "when" {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{member}` condition member"),
            format!("unsupported condition member `.{member}`"),
        ));
    }
    parser.expect_punct('(', "after `.when`")?;
    let mut platforms = Vec::new();
    let mut traits = Vec::new();
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `.when` condition",
                    "unterminated .when condition",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the condition label")?;
                match label.as_str() {
                    "platforms" => {
                        platforms = parser.parse_array(|parser| {
                            Ok(parser
                                .expect_dot_word("a platform name")?
                                .to_ascii_lowercase())
                        })?;
                    }
                    "traits" => {
                        traits = parser.parse_array(|parser| parser.expect_str("a trait name"))?;
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` condition argument"),
                            format!("unsupported condition argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the `.when` condition",
                    format!("expected a condition label, found {}", token.describe()),
                ));
            }
        }
    }
    Ok(DependencyCondition { platforms, traits })
}

/// One `traits:` selection entry: the reserved `.defaults` member or a
/// plain string naming a trait of the dependency (SE-0450).
fn parse_trait_selection(parser: &mut ArgParser) -> Result<TraitSelection, UnsupportedReason> {
    match parser.next() {
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) if word.starts_with('.') && word[1..] == *"defaults" => Ok(TraitSelection::Defaults),
        Some(Token {
            kind: TokenKind::Str(name),
            ..
        }) => Ok(TraitSelection::Named(name)),
        Some(token) => Err(unsupported(
            token.span.clone(),
            "the dependency trait selection",
            format!(
                "a selection entry is the `.defaults` member or a string, found {}",
                token.describe()
            ),
        )),
        None => Err(unsupported(
            parser.end_span.clone(),
            "the dependency trait selection",
            "a selection entry is the `.defaults` member or a string, found end of manifest",
        )),
    }
}

/// One `traits:` array entry of the `Package(...)` call: the
/// `.default(enabledTraits: [...])` member, the
/// `.trait(name:description:enabledTraits:)` member, or a string-literal
/// trait (SE-0450, HM-50 A4).
fn parse_trait(parser: &mut ArgParser) -> Result<TraitDecl, UnsupportedReason> {
    match parser.next() {
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) if word.starts_with('.') => parse_trait_member(parser, &word),
        Some(Token {
            kind: TokenKind::Str(name),
            ..
        }) => Ok(TraitDecl {
            name,
            description: None,
            enabled_traits: Vec::new(),
            is_default: false,
        }),
        Some(token) => Err(unsupported(
            token.span.clone(),
            "the traits array",
            format!(
                "a trait entry is a string or a `.member`, found {}",
                token.describe()
            ),
        )),
        None => Err(unsupported(
            parser.end_span.clone(),
            "the traits array",
            "a trait entry is a string or a `.member`, found end of manifest",
        )),
    }
}

/// One `.{member}(...)` trait entry: the label loop plus the
/// `.default`/`.trait` finalization (the name defaults to the reserved
/// marker for `.default`, which carries no `name:`).
fn parse_trait_member(parser: &mut ArgParser, word: &str) -> Result<TraitDecl, UnsupportedReason> {
    let member = word[1..].to_owned();
    parser.expect_punct('(', &format!("after `.{member}`"))?;
    let mut name = None;
    let mut description = None;
    let mut enabled: Vec<String> = Vec::new();
    let is_default = match member.as_str() {
        "default" => true,
        "trait" => false,
        other => {
            return Err(unsupported(
                current_span(parser),
                format!("the `.{other}` trait member"),
                format!("unsupported trait member `.{other}`"),
            ));
        }
    };
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the trait declaration",
                    "unterminated trait declaration",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the trait label")?;
                match label.as_str() {
                    "name" => {
                        name = Some(parser.expect_str("the trait name")?);
                    }
                    "description" => {
                        description = Some(parser.expect_str("the trait description")?);
                    }
                    "enabledTraits" => {
                        enabled = parser.parse_array(|parser| parser.expect_str("a trait name"))?;
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` trait argument"),
                            format!("unsupported trait argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the trait declaration",
                    format!("expected a trait label, found {}", token.describe()),
                ));
            }
        }
    }
    if is_default {
        if name.is_some() {
            return Err(unsupported(
                current_span(parser),
                "the `.default` member",
                ".default carries enabledTraits, not a name",
            ));
        }
        name = Some("default".to_owned());
    } else if name.is_none() {
        return Err(unsupported(
            parser.end_span.clone(),
            "the trait declaration",
            ".trait needs name:",
        ));
    }
    Ok(TraitDecl {
        name: name.unwrap_or_default(),
        description,
        enabled_traits: enabled,
        is_default,
    })
}

/// The label sets a target kind accepts. The first entry of every set is
/// `name` (already consumed before dispatch); `path` and `dependencies`
/// are legal across kinds, the rest are kind-specific.
/// Parses the positional requirement members (`.upToNextMajor(from:)`
/// and friends): the supported members record their requirement and its
/// kind on the declaration; anything else is unsupported.
fn parse_positional_requirement(
    parser: &mut ArgParser,
    member: &str,
    decl: &mut DependencyDecl,
) -> Result<(), UnsupportedReason> {
    if !matches!(
        member,
        "upToNextMajor" | "upToNextMinor" | "exact" | "range"
    ) {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{member}` requirement member"),
            format!("unsupported requirement member `.{member}`"),
        ));
    }
    let (kind, value) = parse_requirement_member(parser, member)?;
    decl.requirement = Some(value);
    decl.requirement_kind = Some(kind);
    Ok(())
}

/// Parses the positional requirement `.upToNextMajor(from: "1.0")` and
/// friends into the requirement kind plus the rendered requirement
/// value.
fn parse_requirement_member(
    parser: &mut ArgParser,
    member: &str,
) -> Result<(DependencyRequirementKind, String), UnsupportedReason> {
    let kind = match member {
        "upToNextMajor" => DependencyRequirementKind::UpToNextMajor,
        "upToNextMinor" => DependencyRequirementKind::UpToNextMinor,
        "exact" => DependencyRequirementKind::Exact,
        "range" => DependencyRequirementKind::Range,
        _ => {
            return Err(unsupported(
                current_span(parser),
                format!("the `.{member}` requirement member"),
                format!("unsupported requirement member `.{member}`"),
            ));
        }
    };
    parser.expect_punct('(', &format!("after `.{member}`"))?;
    let label = parser.expect_word("the `from` label")?;
    if label != "from" && label != "lowerBound" {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{member}` requirement"),
            format!("unsupported requirement label `{label}`"),
        ));
    }
    parser.expect_punct(':', "after the requirement label")?;
    let value = parser.expect_str("the requirement version")?;
    parser.expect_punct(')', "after the requirement")?;
    Ok((kind, value))
}

/// The `.{member}` target kind for the seven HM-21 kinds.
fn target_kind_for(member: &str) -> Option<TargetKind> {
    match member {
        "target" => Some(TargetKind::Library { dynamic: false }),
        "executableTarget" => Some(TargetKind::Executable),
        "testTarget" => Some(TargetKind::Test),
        "macro" => Some(TargetKind::Macro),
        "plugin" => Some(TargetKind::Plugin {
            capability: PluginCapability::BuildTool,
        }),
        "binaryTarget" => Some(TargetKind::Binary {
            location: BinaryLocation::Path(String::new()),
        }),
        "systemLibrary" => Some(TargetKind::SystemLibrary),
        _ => None,
    }
}

/// The binary-target `url:`/`checksum:` labels, gathered before the
/// location is finalized (a binary target may declare either a path or a
/// url, never both).
#[derive(Default)]
struct BinaryFields {
    url: Option<String>,
    checksum: Option<String>,
}

fn parse_target(parser: &mut ArgParser) -> Result<TargetDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a target kind")?;
    let decl_kind = target_kind_for(&kind).ok_or_else(|| {
        unsupported(
            current_span(parser),
            format!("the `.{kind}` target kind"),
            format!("unsupported target kind {kind:?}"),
        )
    })?;
    parser.expect_punct('(', "after the target kind")?;
    let mut decl = TargetDecl {
        name: String::new(),
        kind: decl_kind,
        path: None,
        dependencies: Vec::new(),
        resources: Vec::new(),
        exclude: Vec::new(),
        sources: Vec::new(),
        public_headers_path: None,
        pkg_config: None,
        plugins: Vec::new(),
        swift_settings: Vec::new(),
        c_settings: Vec::new(),
        cxx_settings: Vec::new(),
        linker_settings: Vec::new(),
    };
    let mut binary = BinaryFields::default();
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the target declaration",
                    "unterminated target declaration",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', &format!("after the `{label}` label"))?;
                parse_target_label(parser, &label, &kind, &mut decl, &mut binary)?;
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the target declaration",
                    format!(
                        "expected a target argument label, found {}",
                        token.describe()
                    ),
                ));
            }
        }
    }
    finish_binary_target(&mut decl, binary, parser)?;
    if decl.name.is_empty() {
        return Err(unsupported(
            parser.end_span.clone(),
            "the target declaration",
            "a target declaration needs name:",
        ));
    }
    Ok(decl)
}

/// Dispatches one target label into the declaration.
fn parse_target_label(
    parser: &mut ArgParser,
    label: &str,
    kind: &str,
    decl: &mut TargetDecl,
    binary: &mut BinaryFields,
) -> Result<(), UnsupportedReason> {
    match label {
        "name" => decl.name = parser.expect_str("the target name")?,
        "path" => {
            let path = parser.expect_str("the target path")?;
            if let TargetKind::Binary { location } = &mut decl.kind {
                *location = BinaryLocation::Path(path.clone());
            }
            decl.path = Some(path);
        }
        "url" => binary.url = Some(parser.expect_str("the binary target URL")?),
        "checksum" => {
            binary.checksum = Some(parser.expect_str("the binary target checksum")?);
        }
        "capability" => {
            let capability = parser.expect_dot_word("a plugin capability")?;
            let parsed = match capability.as_str() {
                "buildTool" => Some(PluginCapability::BuildTool),
                "macro" => Some(PluginCapability::Macro),
                _ => None,
            };
            match parsed {
                Some(capability) => {
                    decl.kind = TargetKind::Plugin { capability };
                }
                None => {
                    return Err(unsupported(
                        current_span(parser),
                        format!("the `.{capability}` plugin capability"),
                        format!("unknown plugin capability {capability:?}"),
                    ));
                }
            }
        }
        "dependencies" => {
            decl.dependencies = parser.parse_array(parse_target_dependency)?;
        }
        "resources" => {
            decl.resources = parser.parse_array(parse_resource)?;
        }
        "exclude" => {
            decl.exclude = parser.parse_array(|parser| parser.expect_str("an excluded path"))?;
        }
        "sources" => {
            decl.sources = parser.parse_array(|parser| parser.expect_str("a source directory"))?;
        }
        "publicHeadersPath" => {
            decl.public_headers_path = Some(parser.expect_str("the public headers path")?);
        }
        "pkgConfig" => {
            decl.pkg_config = Some(parser.expect_str("the pkg-config name")?);
        }
        "plugins" => {
            decl.plugins = parser.parse_array(parse_plugin_usage)?;
        }
        "swiftSettings" => {
            decl.swift_settings = parser.parse_array(parse_setting_entry)?;
        }
        "cSettings" => {
            decl.c_settings = parser.parse_array(parse_setting_entry)?;
        }
        "cxxSettings" => {
            decl.cxx_settings = parser.parse_array(parse_setting_entry)?;
        }
        "linkerSettings" => {
            decl.linker_settings = parser.parse_array(parse_setting_entry)?;
        }
        other => {
            return Err(unsupported(
                current_span(parser),
                format!("the `{other}` target argument"),
                format!("unsupported target argument `{other}` for a `.{kind}` target"),
            ));
        }
    }
    Ok(())
}

/// Finalizes a `.binaryTarget`'s location from the gathered labels: url
/// (with optional checksum) wins over the placeholder path, and the two
/// artifact sources are mutually exclusive.
fn finish_binary_target(
    decl: &mut TargetDecl,
    binary: BinaryFields,
    parser: &ArgParser,
) -> Result<(), UnsupportedReason> {
    if let (TargetKind::Binary { location }, Some(url)) = (&mut decl.kind, binary.url) {
        *location = BinaryLocation::Url {
            url,
            checksum: binary.checksum,
        };
    }
    if let TargetKind::Binary { location } = &mut decl.kind {
        match location {
            BinaryLocation::Url { url, .. } if decl.path.is_some() => {
                return Err(unsupported(
                    current_span(parser),
                    "the `.binaryTarget` declaration",
                    format!(
                        "the binary target {url:?} declares both path: and url:; one \
                         artifact source only"
                    ),
                ));
            }
            BinaryLocation::Path(path) if path.is_empty() && decl.path.is_none() => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `.binaryTarget` declaration",
                    "a .binaryTarget declaration needs path: or url:",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_target_dependency(parser: &mut ArgParser) -> Result<TargetDependency, UnsupportedReason> {
    match parser.next() {
        Some(Token {
            kind: TokenKind::Str(value),
            ..
        }) => Ok(TargetDependency::ByName(value)),
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) => {
            let member = word.strip_prefix('.').ok_or_else(|| {
                unsupported(
                    current_span(parser),
                    "the dependency entry",
                    format!("a dependency entry is a string or a `.member`, found `{word}`"),
                )
            })?;
            parser.expect_punct('(', &format!("after `.{member}`"))?;
            let dependency = match member {
                "target" => {
                    parser.expect_label("name")?;
                    let name = parser.expect_str("the target name")?;
                    parser.expect_punct(')', "after the target name")?;
                    TargetDependency::Target(name)
                }
                "byName" => {
                    parser.expect_label("name")?;
                    let name = parser.expect_str("the name")?;
                    parser.expect_punct(')', "after the name")?;
                    TargetDependency::ByName(name)
                }
                "product" => parse_product_dependency(parser)?,
                other => {
                    return Err(unsupported(
                        current_span(parser),
                        format!("the `.{other}` dependency member"),
                        format!("unsupported dependency member `.{other}`"),
                    ));
                }
            };
            Ok(dependency)
        }
        Some(token) => Err(unsupported(
            token.span.clone(),
            "the dependency entry",
            format!(
                "a dependency entry is a string or a `.member`, found {}",
                token.describe()
            ),
        )),
        None => Err(unsupported(
            parser.end_span.clone(),
            "the dependency entry",
            "a dependency entry is a string or a `.member`, found end of manifest",
        )),
    }
}

/// Parses `.product(name:, package:, condition:)` into a cross-package
/// dependency.
fn parse_product_dependency(parser: &mut ArgParser) -> Result<TargetDependency, UnsupportedReason> {
    let mut name = None;
    let mut package = None;
    let mut condition = None;
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `.product` entry",
                    "unterminated .product",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the label")?;
                match label.as_str() {
                    "name" => {
                        name = Some(parser.expect_str("the product name")?);
                    }
                    "package" => {
                        package = Some(parser.expect_str("the package name")?);
                    }
                    "condition" => {
                        condition = Some(parse_dependency_condition(parser)?);
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` .product argument"),
                            format!("unsupported .product argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the `.product` entry",
                    format!("expected a .product label, found {}", token.describe()),
                ));
            }
        }
    }
    let name = name.ok_or_else(|| {
        unsupported(
            parser.end_span.clone(),
            "the `.product` entry",
            ".product needs name:",
        )
    })?;
    let package = package.ok_or_else(|| {
        unsupported(
            parser.end_span.clone(),
            "the `.product` entry",
            ".product needs package:",
        )
    })?;
    Ok(TargetDependency::Product {
        name,
        package,
        condition,
    })
}

/// Parses `.plugin(name:, package:)` — one entry of a target's
/// `plugins:` argument (HM-53). `package:` is either a string or `nil`
/// (the in-package resolution).
fn parse_plugin_usage(parser: &mut ArgParser) -> Result<PluginUsage, UnsupportedReason> {
    let member = parser.expect_dot_word("a plugin usage")?;
    if member != "plugin" {
        return Err(unsupported(
            current_span(parser),
            format!("the `.{member}` plugin usage"),
            format!("unsupported plugin usage `.{member}`"),
        ));
    }
    parser.expect_punct('(', "after `.plugin`")?;
    let mut name = None;
    let mut package = None;
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the `.plugin` usage",
                    "unterminated .plugin",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                break;
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            Some(Token {
                kind: TokenKind::Word(label),
                ..
            }) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the label")?;
                match label.as_str() {
                    "name" => {
                        name = Some(parser.expect_str("the plugin name")?);
                    }
                    "package" => {
                        package = match parser.peek() {
                            Some(Token {
                                kind: TokenKind::Word(word),
                                ..
                            }) if word == "nil" => {
                                parser.next();
                                None
                            }
                            _ => Some(parser.expect_str("the package name")?),
                        };
                    }
                    other => {
                        return Err(unsupported(
                            current_span(parser),
                            format!("the `{other}` .plugin argument"),
                            format!("unsupported .plugin argument `{other}`"),
                        ));
                    }
                }
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the `.plugin` usage",
                    format!("expected a .plugin label, found {}", token.describe()),
                ));
            }
        }
    }
    let name = name.ok_or_else(|| {
        unsupported(
            parser.end_span.clone(),
            "the `.plugin` usage",
            ".plugin needs name:",
        )
    })?;
    Ok(PluginUsage { name, package })
}

fn parse_resource(parser: &mut ArgParser) -> Result<ResourceDecl, UnsupportedReason> {
    match parser.next() {
        Some(Token {
            kind: TokenKind::Str(path),
            ..
        }) => Ok(ResourceDecl {
            path,
            rule: ResourceRule::Process,
        }),
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) => {
            let member = word.strip_prefix('.').ok_or_else(|| {
                unsupported(
                    current_span(parser),
                    "the resource entry",
                    format!("a resource entry is a string or a `.member`, found `{word}`"),
                )
            })?;
            parser.expect_punct('(', &format!("after `.{member}`"))?;
            let path = parser.expect_str("the resource path")?;
            parser.expect_punct(')', "after the resource path")?;
            let rule = match member {
                "process" => ResourceRule::Process,
                "copy" => ResourceRule::Copy,
                other => {
                    return Err(unsupported(
                        current_span(parser),
                        format!("the `.{other}` resource rule"),
                        format!("unsupported resource rule `.{other}`"),
                    ));
                }
            };
            Ok(ResourceDecl { path, rule })
        }
        Some(token) => Err(unsupported(
            token.span.clone(),
            "the resource entry",
            format!(
                "a resource entry is a string or a `.member`, found {}",
                token.describe()
            ),
        )),
        None => Err(unsupported(
            parser.end_span.clone(),
            "the resource entry",
            "a resource entry is a string or a `.member`, found end of manifest",
        )),
    }
}

/// One settings-array entry: a bare string or a `.member("arg", ...)`
/// call with literal string, string-array (`.unsafeFlags([...])`) or
/// enum-case (`.swiftLanguageMode(.v5)`) arguments. Conditional `.when(...)`
/// settings are outside the flat subset (the dump fallback owns them).
fn parse_setting_entry(parser: &mut ArgParser) -> Result<SettingEntry, UnsupportedReason> {
    match parser.next() {
        Some(Token {
            kind: TokenKind::Str(value),
            ..
        }) => Ok(SettingEntry::Literal(value)),
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) => {
            let member = word.strip_prefix('.').ok_or_else(|| {
                unsupported(
                    current_span(parser),
                    "the settings entry",
                    format!("a settings entry is a string or a `.member`, found `{word}`"),
                )
            })?;
            if member == "when" {
                return Err(unsupported(
                    current_span(parser),
                    "the `.when` conditional settings",
                    "conditional settings are outside the flat settings subset",
                ));
            }
            parser.expect_punct('(', &format!("after `.{member}`"))?;
            let args = parse_setting_args(parser)?;
            Ok(SettingEntry::Member {
                member: member.to_owned(),
                args,
            })
        }
        Some(token) => Err(unsupported(
            token.span.clone(),
            "the settings entry",
            format!(
                "a settings entry is a string or a `.member`, found {}",
                token.describe()
            ),
        )),
        None => Err(unsupported(
            parser.end_span.clone(),
            "the settings entry",
            "a settings entry is a string or a `.member`, found end of manifest",
        )),
    }
}

/// The argument list of one `.member(...)` settings entry: literal strings,
/// string arrays and enum cases, comma-separated, until the closing `)`.
fn parse_setting_args(parser: &mut ArgParser) -> Result<Vec<String>, UnsupportedReason> {
    let mut args = Vec::new();
    loop {
        match parser.peek() {
            None => {
                return Err(unsupported(
                    parser.end_span.clone(),
                    "the settings entry",
                    "unterminated settings entry",
                ));
            }
            Some(Token {
                kind: TokenKind::Punct(')'),
                ..
            }) => {
                parser.next();
                return Ok(args);
            }
            Some(Token {
                kind: TokenKind::Punct(','),
                ..
            }) => {
                parser.next();
            }
            // `.member("arg")` and the `.unsafeFlags([...])`
            // string-array form are both inside the flat subset.
            Some(Token {
                kind: TokenKind::Punct('['),
                ..
            }) => {
                let values =
                    parser.parse_array(|parser| parser.expect_str("a settings argument"))?;
                args.extend(values);
            }
            Some(Token {
                kind: TokenKind::Str(_),
                ..
            }) => {
                args.push(parser.expect_str("a settings argument")?);
            }
            // An enum-case argument (`.swiftLanguageMode(.v5)`) is
            // declarative: the case name rides as its literal word.
            Some(Token {
                kind: TokenKind::Word(word),
                ..
            }) if word.starts_with('.') => {
                let case = word[1..].to_owned();
                parser.next();
                args.push(case);
            }
            Some(token) => {
                return Err(unsupported(
                    token.span.clone(),
                    "the settings entry",
                    format!(
                        "a settings argument is a string, a string array or an enum case, \
                         found {}",
                        token.describe()
                    ),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_version_accepts_both_separators() {
        let (version, tokens, _index) =
            tokenize("// swift-tools-version;5.7\nimport PackageDescription\n").expect("parses");
        assert_eq!(version.as_deref(), Some("5.7"));
        assert_eq!(
            tokens,
            vec![
                Token {
                    kind: TokenKind::Word("import".to_owned()),
                    span: Span::new(MANIFEST_FILE, 2, 1, 2, 7),
                },
                Token {
                    kind: TokenKind::Word("PackageDescription".to_owned()),
                    span: Span::new(MANIFEST_FILE, 2, 8, 2, 26),
                },
            ]
        );
        assert!(
            tokenize("let package = Package(name: \"X\")").is_err(),
            "no header"
        );
    }

    #[test]
    fn spans_point_at_the_construct() {
        let text = "// swift-tools-version:5.9\n#if os(macOS)\n";
        let reason = parse_manifest(text).expect_err("directive");
        assert_eq!(reason.span.file, MANIFEST_FILE);
        assert_eq!(reason.span.start.line, 2);
        assert_eq!(reason.span.start.column, 1);
    }

    #[test]
    fn multibyte_literals_keep_columns_char_counted() {
        // The emoji is one char: the `#` column counts it as one.
        let text = "// swift-tools-version:5.9\nname: \"🎉🎉\" #if\n";
        let reason = parse_manifest(text).expect_err("directive");
        assert_eq!(reason.span.start.column, 12);
    }
}
