//! The `hobereau.toml` manifest loader (docs/ARCHITECTURE.md A.11; the
//! phase-1 schema landed with v1 HM-07, HM-20 grows it). The `[project]`
//! *section* type is [`ProjectSection`] — the IR node of the same role is
//! [`crate::Project`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::config::{ConfigValue, RESERVED_TABLES};
use crate::error::{ModelError, ModelResult};
use crate::platform::Platform;

/// The link backend selection (A.11): `auto | peregrine | ld64`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkBackend {
    /// Peregrine when its probe is green, `ld64` with a journaled fallback
    /// event otherwise (the §5.5 policy).
    #[default]
    Auto,
    /// Peregrine only — fail closed on probe failure, never fall back.
    Peregrine,
    /// Apple `ld64` only.
    Ld64,
}

impl LinkBackend {
    /// The canonical lowercase name (`"auto"`, `"peregrine"`, `"ld64"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            LinkBackend::Auto => "auto",
            LinkBackend::Peregrine => "peregrine",
            LinkBackend::Ld64 => "ld64",
        }
    }

    fn from_manifest_text(text: &str) -> ModelResult<Self> {
        match text {
            "auto" => Ok(LinkBackend::Auto),
            "peregrine" => Ok(LinkBackend::Peregrine),
            "ld64" => Ok(LinkBackend::Ld64),
            other => Err(ModelError::Manifest {
                detail: format!("unknown link.backend {other:?}; expected auto, peregrine or ld64"),
            }),
        }
    }
}

/// The file-granular incremental Swift policy (HM-46):
/// `compile.swift.incremental = driver | primary-files`. `driver`
/// delegates the per-file cascade to swift-driver (the shipped mode,
/// ADR-0020); `primary-files` parses but the compile planner refuses it
/// with `HBR-0624` (the `.swiftdeps` container is fragile and opaque).
/// The key's absence is off (no incremental compilation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwiftIncrementalMode {
    /// Delegate to swift-driver: `-incremental` on the module's single
    /// driver invocation with a hermetic state dir (ADR-0020).
    Driver,
    /// Orchestrate `swift-frontend -primary-file` jobs from parsed
    /// `.swiftdeps` — closed by ADR-0020; the compile planner refuses.
    PrimaryFiles,
}

impl SwiftIncrementalMode {
    /// The canonical lowercase name (`"driver"`, `"primary-files"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            SwiftIncrementalMode::Driver => "driver",
            SwiftIncrementalMode::PrimaryFiles => "primary-files",
        }
    }

    fn from_manifest_text(text: &str) -> ModelResult<Self> {
        match text {
            "driver" => Ok(SwiftIncrementalMode::Driver),
            "primary-files" => Ok(SwiftIncrementalMode::PrimaryFiles),
            other => Err(ModelError::Manifest {
                detail: format!(
                    "unknown compile.swift.incremental {other:?}; expected driver or primary-files"
                ),
            }),
        }
    }
}

/// The `[project]` section of `hobereau.toml` (A.11): required by the
/// schema. The canonical IR's project node is [`crate::Project`] — two
/// different things on purpose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSection {
    /// The project name (`HelloApp`).
    pub name: String,
    /// The platforms the project targets (phase 1: `["macos"]`).
    pub platforms: Vec<Platform>,
    /// The minimum deployment OS version (`"13.0"`).
    pub min_os: String,
    /// The bundle identifier for assembled bundles (`CFBundleIdentifier`),
    /// additive to the A.11 sketch (HM-12): `SwiftPM` manifests carry no
    /// bundle id, so the manifest supplies it for the bundle stage
    /// (HM-11 A2). `None` keeps the required-key refusal in force.
    pub bundle_identifier: Option<String>,
}

/// The optional `[toolchain]` section (A.11).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ToolchainSection {
    /// Optional `DEVELOPER_DIR` override.
    pub developer_dir: Option<String>,
}

/// The `[link]` section (A.11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSection {
    /// `auto` (default) | `peregrine` | `ld64`.
    pub backend: LinkBackend,
    /// Optional path to the `pgr` binary; `HBR_PGR` overrides it.
    pub peregrine: String,
}

/// The `[cache]` section (A.11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheSection {
    /// The global cache root; `HBR_CACHE_DIR` overrides it.
    pub dir: String,
    /// Whether cache-hit actions are re-executed and compared (§5.2).
    pub verify: bool,
}

/// The `[build]` section (A.11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildSection {
    /// Bounded scheduler concurrency; `0` means `num_cpus`.
    pub jobs: u32,
}

/// The `[macros]` section (HM-44): the macro trust policy. Swift macros
/// are deny-by-default (A.13/D11): a macro target may only build and load
/// when its package is listed in `trusted`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacrosSection {
    /// Package names whose macro targets may build and load as compiler
    /// plugins. Empty (the default) denies every macro package.
    pub trusted: Vec<String>,
}

/// The `[scripts]` section (HM-52, additive): the script trust policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptsSection {
    /// The trust mode for shell-script phases and build rules:
    /// `deny` (default), `declared` (sandboxed with declared IO, cached)
    /// or `trusted` (digest allowlisted). Unknown values fail closed in
    /// the trust model (`HBR-2807`).
    pub mode: String,
}

impl Default for ScriptsSection {
    /// `deny` — the fail-closed default (HM-52 A1).
    fn default() -> Self {
        ScriptsSection {
            mode: "deny".to_owned(),
        }
    }
}

/// The `[compile]` section (HM-46, additive): the compile-stage policy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileSection {
    /// The `[compile.swift]` sub-section.
    pub swift: SwiftCompileSection,
}

/// The `[compile.swift]` sub-section (HM-46, additive).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwiftCompileSection {
    /// `compile.swift.incremental`: `driver | primary-files`; `None` is
    /// off (the key absent — no incremental compilation).
    pub incremental: Option<SwiftIncrementalMode>,
}

/// A reserved configuration table (`[targets]`, `[destinations]`,
/// `[signing]`; HM-20 scope: "reserved … tables"). Phase 1
/// carries no semantics for them: an empty table is
/// legal, any content fails closed with `HBR-0417`. Presence is
/// observable via the [`Manifest`] fields so later milestones can detect
/// authored-but-unimplemented intent. (`[unstable]` used to sit here
/// too; HM-125 gave it its typed `UnstableTable` table type.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReservedTable {
    _private: (),
}

/// The parsed `hobereau.toml` manifest (A.11 phase-1 schema; additive changes
/// only — unknown keys are tolerated so older parsers read newer files).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The required `[project]` section.
    pub project: ProjectSection,
    /// The optional `[toolchain]` section.
    pub toolchain: Option<ToolchainSection>,
    /// The `[link]` section with its documented defaults.
    pub link: LinkSection,
    /// The `[cache]` section with its documented defaults.
    pub cache: CacheSection,
    /// The `[build]` section with its documented defaults.
    pub build: BuildSection,
    /// The `[macros]` trust policy (HM-44), defaulting to deny-all.
    pub macros: MacrosSection,
    /// The `[scripts]` trust policy (HM-52, additive), defaulting to deny.
    pub scripts: ScriptsSection,
    /// The `[compile]` policy (HM-46, additive), defaulting to off.
    pub compile: CompileSection,
    /// The reserved `[targets]` table (HM-70 owns the semantics).
    pub targets: Option<ReservedTable>,
    /// The reserved `[destinations]` table (HM-38 owns the semantics).
    pub destinations: Option<ReservedTable>,
    /// The reserved `[signing]` table (HM-80 owns the semantics).
    pub signing: Option<ReservedTable>,
    /// The `[unstable]` table (HM-125 owns the gates now): the
    /// experimental features the manifest enables for this repo.
    pub unstable: Option<UnstableTable>,
}

/// The typed `[unstable]` table (HM-125): `features` names the
/// experimental features the repo enables. Any other key inside the
/// table fails closed with `HBR-0417` (the reserved-table fence's
/// successor rule: the table carries exactly the keys its milestone
/// defined).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnstableTable {
    /// The enabled experimental feature names (`remote-cache`).
    pub features: Vec<String>,
}

/// Serde view of the manifest: every field optional so the documented A.11
/// defaults apply, unknown keys tolerated (additive schema changes).
#[derive(Deserialize, Default)]
#[serde(default)]
struct ManifestToml {
    project: Option<ProjectToml>,
    toolchain: Option<ToolchainToml>,
    link: LinkToml,
    cache: CacheToml,
    build: BuildToml,
    macros: Option<MacrosToml>,
    scripts: Option<ScriptsToml>,
    compile: Option<CompileToml>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ProjectToml {
    name: Option<String>,
    platforms: Option<Vec<String>>,
    min_os: Option<String>,
    bundle_identifier: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ToolchainToml {
    developer_dir: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LinkToml {
    backend: Option<String>,
    peregrine: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CacheToml {
    dir: Option<String>,
    verify: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BuildToml {
    jobs: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MacrosToml {
    trusted: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScriptsToml {
    mode: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CompileToml {
    swift: Option<SwiftCompileToml>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SwiftCompileToml {
    incremental: Option<String>,
}

fn invalid(detail: impl Into<String>) -> ModelError {
    ModelError::Manifest {
        detail: detail.into(),
    }
}

impl Manifest {
    /// Parses the A.11 manifest from TOML text.
    ///
    /// # Errors
    ///
    /// [`ModelError::Manifest`] (`HBR-0401`) on a parse failure, a missing
    /// required `[project]` field, or an unknown `link.backend` value;
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for a platform outside
    /// the phase-1 set.
    pub fn from_toml_str(text: &str) -> ModelResult<Self> {
        let raw: ManifestToml =
            toml::from_str(text).map_err(|error| invalid(format!("TOML parse failed: {error}")))?;

        let project_toml = raw
            .project
            .ok_or_else(|| invalid("missing [project] section"))?;
        let name = project_toml
            .name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| invalid("[project].name is required and must not be empty"))?;
        let platforms_toml = project_toml
            .platforms
            .ok_or_else(|| invalid("[project].platforms is required"))?;
        let mut platforms = Vec::with_capacity(platforms_toml.len());
        for platform in platforms_toml {
            platforms.push(Platform::from_name(&platform)?);
        }
        let min_os = project_toml
            .min_os
            .filter(|min_os| !min_os.is_empty())
            .ok_or_else(|| invalid("[project].min_os is required and must not be empty"))?;
        let backend = match raw.link.backend.as_deref() {
            None => LinkBackend::Auto,
            Some(text) => LinkBackend::from_manifest_text(text)?,
        };

        // Reserved tables (HM-20): present-but-empty is legal, any
        // content fails closed with the table named. `[unstable]` is
        // HM-125's now: its `features` key parses typed, other keys
        // still fail closed.
        let (reserved, unstable) = parse_reserved_tables(text)?;

        Ok(Manifest {
            project: ProjectSection {
                name,
                platforms,
                min_os,
                bundle_identifier: project_toml
                    .bundle_identifier
                    .filter(|identifier| !identifier.is_empty()),
            },
            toolchain: raw.toolchain.map(|toolchain| ToolchainSection {
                developer_dir: toolchain.developer_dir,
            }),
            link: LinkSection {
                backend,
                peregrine: raw.link.peregrine.unwrap_or_default(),
            },
            cache: CacheSection {
                dir: raw
                    .cache
                    .dir
                    .unwrap_or_else(|| "~/.cache/hobereau".to_owned()),
                verify: raw.cache.verify.unwrap_or(false),
            },
            build: BuildSection {
                jobs: raw.build.jobs.unwrap_or(0),
            },
            macros: MacrosSection {
                trusted: raw
                    .macros
                    .and_then(|macros| macros.trusted)
                    .unwrap_or_default(),
            },
            scripts: ScriptsSection {
                mode: raw
                    .scripts
                    .and_then(|scripts| scripts.mode)
                    .unwrap_or_else(|| "deny".to_owned()),
            },
            compile: CompileSection {
                swift: SwiftCompileSection {
                    incremental: match raw
                        .compile
                        .as_ref()
                        .and_then(|compile| compile.swift.as_ref())
                        .and_then(|swift| swift.incremental.as_deref())
                    {
                        None => None,
                        Some(text) => Some(SwiftIncrementalMode::from_manifest_text(text)?),
                    },
                },
            },
            targets: reserved.contains("targets").then(ReservedTable::default),
            destinations: reserved
                .contains("destinations")
                .then(ReservedTable::default),
            signing: reserved.contains("signing").then(ReservedTable::default),
            unstable,
        })
    }

    /// The manifest's typed values, flattened to the dotted config keys
    /// the layered configuration resolves over (HM-20). The optional
    /// fields appear only when set; this mapping is the type-side half
    /// of the A4 schema drift test.
    #[must_use]
    pub fn config_entries(&self) -> BTreeMap<String, ConfigValue> {
        let mut entries = BTreeMap::new();
        entries.insert(
            "project.name".to_owned(),
            ConfigValue::Text(self.project.name.clone()),
        );
        if let Some(unstable) = &self.unstable {
            entries.insert(
                "unstable.features".to_owned(),
                ConfigValue::List(unstable.features.clone()),
            );
        }
        entries.insert(
            "project.platforms".to_owned(),
            ConfigValue::List(
                self.project
                    .platforms
                    .iter()
                    .map(Platform::to_string)
                    .collect(),
            ),
        );
        entries.insert(
            "project.min_os".to_owned(),
            ConfigValue::Text(self.project.min_os.clone()),
        );
        if let Some(identifier) = &self.project.bundle_identifier {
            entries.insert(
                "project.bundle_identifier".to_owned(),
                ConfigValue::Text(identifier.clone()),
            );
        }
        if let Some(developer_dir) = self
            .toolchain
            .as_ref()
            .and_then(|toolchain| toolchain.developer_dir.as_deref())
        {
            entries.insert(
                "toolchain.developer_dir".to_owned(),
                ConfigValue::Text(developer_dir.to_owned()),
            );
        }
        entries.insert(
            "link.backend".to_owned(),
            ConfigValue::Text(self.link.backend.as_str().to_owned()),
        );
        entries.insert(
            "link.peregrine".to_owned(),
            ConfigValue::Text(self.link.peregrine.clone()),
        );
        entries.insert(
            "cache.dir".to_owned(),
            ConfigValue::Text(self.cache.dir.clone()),
        );
        entries.insert(
            "cache.verify".to_owned(),
            ConfigValue::Flag(self.cache.verify),
        );
        entries.insert(
            "build.jobs".to_owned(),
            ConfigValue::Integer(i64::from(self.build.jobs)),
        );
        entries.insert(
            "macros.trusted".to_owned(),
            ConfigValue::List(self.macros.trusted.clone()),
        );
        entries.insert(
            "scripts.mode".to_owned(),
            ConfigValue::Text(self.scripts.mode.clone()),
        );
        if let Some(incremental) = self.compile.swift.incremental {
            entries.insert(
                "compile.swift.incremental".to_owned(),
                ConfigValue::Text(incremental.as_str().to_owned()),
            );
        }
        entries
    }

    /// Loads and parses the manifest from a path.
    ///
    /// # Errors
    ///
    /// [`ModelError::Manifest`] (`HBR-0401`) when the file cannot be read
    /// or does not parse.
    pub fn from_path(path: &Path) -> ModelResult<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| invalid(format!("could not read {}: {error}", path.display())))?;
        Self::from_toml_str(&text)
    }
}

/// Parses a partial configuration document into the dotted typed entries
/// it sets (HM-20: the layered text layers carry sections independently —
/// the user config layer has no `[project]`). Unlike
/// [`Manifest::from_toml_str`] this requires no `[project]`; everything
/// that IS present is validated the same way (platforms, backend,
/// reserved tables fail closed).
///
/// # Errors
///
/// [`ModelError::Manifest`] (`HBR-0401`) on parse or value failures,
/// [`ModelError::UnknownPlatform`] (`HBR-0404`) for unknown platforms,
/// [`ModelError::ConfigInvalidValue`] (`HBR-0417`) for reserved-table
/// content.
pub(crate) fn partial_entries(text: &str) -> ModelResult<BTreeMap<String, ConfigValue>> {
    let raw: ManifestToml =
        toml::from_str(text).map_err(|error| invalid(format!("TOML parse failed: {error}")))?;
    let (reserved, unstable) = parse_reserved_tables(text)?;
    let mut entries = BTreeMap::new();
    if let Some(unstable) = &unstable {
        entries.insert(
            "unstable.features".to_owned(),
            ConfigValue::List(unstable.features.clone()),
        );
    }
    let _ = reserved;
    if let Some(project) = &raw.project {
        if let Some(name) = project.name.as_deref().filter(|name| !name.is_empty()) {
            entries.insert(
                "project.name".to_owned(),
                ConfigValue::Text(name.to_owned()),
            );
        }
        if let Some(platforms) = &project.platforms {
            let mut values = Vec::with_capacity(platforms.len());
            for platform in platforms {
                values.push(Platform::from_name(platform)?.to_string());
            }
            entries.insert("project.platforms".to_owned(), ConfigValue::List(values));
        }
        if let Some(min_os) = project
            .min_os
            .as_deref()
            .filter(|min_os| !min_os.is_empty())
        {
            entries.insert(
                "project.min_os".to_owned(),
                ConfigValue::Text(min_os.to_owned()),
            );
        }
        if let Some(identifier) = project
            .bundle_identifier
            .as_deref()
            .filter(|identifier| !identifier.is_empty())
        {
            entries.insert(
                "project.bundle_identifier".to_owned(),
                ConfigValue::Text(identifier.to_owned()),
            );
        }
    }
    if let Some(developer_dir) = raw
        .toolchain
        .as_ref()
        .and_then(|toolchain| toolchain.developer_dir.as_deref())
    {
        entries.insert(
            "toolchain.developer_dir".to_owned(),
            ConfigValue::Text(developer_dir.to_owned()),
        );
    }
    if let Some(backend) = raw.link.backend.as_deref() {
        entries.insert(
            "link.backend".to_owned(),
            ConfigValue::Text(
                LinkBackend::from_manifest_text(backend)?
                    .as_str()
                    .to_owned(),
            ),
        );
    }
    if let Some(peregrine) = raw.link.peregrine.as_deref() {
        entries.insert(
            "link.peregrine".to_owned(),
            ConfigValue::Text(peregrine.to_owned()),
        );
    }
    if let Some(dir) = raw.cache.dir.as_deref() {
        entries.insert("cache.dir".to_owned(), ConfigValue::Text(dir.to_owned()));
    }
    if let Some(verify) = raw.cache.verify {
        entries.insert("cache.verify".to_owned(), ConfigValue::Flag(verify));
    }
    if let Some(jobs) = raw.build.jobs {
        entries.insert(
            "build.jobs".to_owned(),
            ConfigValue::Integer(i64::from(jobs)),
        );
    }
    if let Some(incremental) = raw
        .compile
        .as_ref()
        .and_then(|compile| compile.swift.as_ref())
        .and_then(|swift| swift.incremental.as_deref())
    {
        entries.insert(
            "compile.swift.incremental".to_owned(),
            ConfigValue::Text(
                SwiftIncrementalMode::from_manifest_text(incremental)?
                    .as_str()
                    .to_owned(),
            ),
        );
    }
    Ok(entries)
}

/// The reserved-table contract (HM-20): present-but-empty is legal, any
/// content fails closed with the table named. Returns the set of tables
/// present in the document.
fn parse_reserved_tables(text: &str) -> ModelResult<(BTreeSet<String>, Option<UnstableTable>)> {
    let raw_table: toml::Table =
        toml::from_str(text).map_err(|error| invalid(format!("TOML parse failed: {error}")))?;
    let mut reserved = BTreeSet::new();
    for table in RESERVED_TABLES {
        let Some(value) = raw_table.get(table) else {
            continue;
        };
        let contents = value
            .as_table()
            .ok_or_else(|| invalid(format!("[{table}] must be a table")))?;
        if !contents.is_empty() {
            return Err(ModelError::ConfigInvalidValue {
                detail: format!(
                    "[{table}] is a reserved table and carries no keys until its milestone \
                     lands; remove the {} key(s) inside it",
                    contents.len()
                ),
            });
        }
        reserved.insert((*table).to_owned());
    }
    // The `[unstable]` table (HM-125): `features` parses typed, any
    // other key still fails closed (the fence's successor rule).
    let unstable = match raw_table.get("unstable") {
        None => None,
        Some(value) => {
            let contents = value
                .as_table()
                .ok_or_else(|| invalid("[unstable] must be a table"))?;
            let mut features = Vec::new();
            for (key, value) in contents {
                if key != "features" {
                    return Err(ModelError::ConfigInvalidValue {
                        detail: format!(
                            "[unstable] carries the key {key:?}; the table takes `features` \
                             only"
                        ),
                    });
                }
                let Some(list) = value.as_array() else {
                    return Err(invalid(
                        "[unstable] features must be a list of feature names",
                    ));
                };
                for name in list {
                    let Some(name) = name.as_str().filter(|name| !name.is_empty()) else {
                        return Err(invalid(
                            "[unstable] features must be a list of non-empty feature names",
                        ));
                    };
                    features.push(name.to_owned());
                }
            }
            Some(UnstableTable { features })
        }
    };
    Ok((reserved, unstable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_parsing_fails_closed() {
        let error = LinkBackend::from_manifest_text("gold").expect_err("unknown backend");
        assert!(error.to_string().contains("unknown link.backend"));
    }

    #[test]
    fn scalar_documents_fail_as_manifest_errors() {
        let error = Manifest::from_toml_str("just-a-string").expect_err("not a table");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0401");
    }

    #[test]
    fn macros_trusted_defaults_to_deny_all_and_parses_the_list() {
        let minimal = Manifest::from_toml_str(
            "[project]\nname = \"S\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
        )
        .expect("the minimal manifest parses");
        assert!(
            minimal.macros.trusted.is_empty(),
            "no [macros] section denies every macro package"
        );

        let trusted = Manifest::from_toml_str(
            "[project]\nname = \"S\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[macros]\ntrusted = [\"MacroLib\", \"Other\"]\n",
        )
        .expect("the trusted manifest parses");
        assert_eq!(trusted.macros.trusted, vec!["MacroLib", "Other"]);
        assert_eq!(
            trusted.config_entries().get("macros.trusted").cloned(),
            Some(ConfigValue::List(vec![
                "MacroLib".to_owned(),
                "Other".to_owned()
            ])),
            "the trust list rides the layered config as a list"
        );
    }
}
