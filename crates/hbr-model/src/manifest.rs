//! The `hobereau.toml` manifest loader (docs/ARCHITECTURE.md A.11; the
//! phase-1 schema landed with v1 HM-07, HM-20 grows it). The `[project]`
//! *section* type is [`ProjectSection`] — the IR node of the same role is
//! [`crate::Project`].

use std::path::Path;

use serde::Deserialize;

use crate::error::{ModelError, ModelResult};
use crate::product::Platform;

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
        })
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
}
