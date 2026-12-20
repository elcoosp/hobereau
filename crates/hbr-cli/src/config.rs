//! The config stage (HM-30 scope "config" over the HM-20 layered
//! configuration): `defaults < user config < hobereau.toml <
//! hobereau.local.toml < HBR_* env < CLI` (A.11), resolved through
//! [`hbr_model::LayeredConfig`] — every effective value keeps its origin,
//! so `plan --json` can prove which layer won.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_link::BackendConfig;
use hbr_model::{ConfigValue, LayeredConfig};

use crate::error::{CliError, CliResult};

/// The user config file under `$HOME` (A.11 layer 2).
const USER_CONFIG_RELATIVE: [&str; 3] = [".config", "hobereau", "config.toml"];

/// The gitignored local override (A.11 layer 4).
const LOCAL_CONFIG_NAME: &str = "hobereau.local.toml";

/// The config keys the CLI commands resolve (a subset of the HM-20
/// schema; the model stage reads the manifest's typed sections directly).
const RESOLVED_KEYS: [&str; 5] = [
    "build.jobs",
    "link.backend",
    "cache.dir",
    "cache.verify",
    "compile.swift.incremental",
];

/// The effective command settings the layered configuration resolves to:
/// the scheduler concurrency, the §5.5 backend policy, the cache root and
/// the §5.2 verify flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfig {
    /// Bounded scheduler concurrency (`build.jobs`; 0 = `num_cpus`).
    pub jobs: usize,
    /// The §5.5 backend policy (`link.backend`).
    pub backend: BackendConfig,
    /// The cache root (`cache.dir`, `~` expanded against `$HOME`).
    pub cache_dir: PathBuf,
    /// Re-execute cache-hit actions and compare digests (`cache.verify`).
    pub verify_cas: bool,
    /// The file-granular incremental Swift policy
    /// (`compile.swift.incremental`, HM-46): `driver` delegates the
    /// per-file cascade to swift-driver, `primary-files` is refused at
    /// plan time (ADR-0020), the key absent is off.
    pub swift_incremental: hbr_compile::SwiftIncremental,
    /// `key -> origin rendering` for the resolved keys (HM-20 A2), the
    /// layering evidence `plan --json` reports.
    pub origins: BTreeMap<String, String>,
    /// The HM-125 unstable tier: the features the `[unstable] features`
    /// table enables (the `--unstable` argv flags ride the CLI layer).
    pub unstable_features: Vec<String>,
}

/// Resolves the layered configuration for one command run: the built-in
/// defaults, the user config, the repo manifest, `hobereau.local.toml`,
/// the `HBR_*` env mapping and the CLI overrides, in precedence order.
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] when a text layer (user config, repo
/// manifest, local override) does not parse or violates the schema — the
/// model diagnostics (`HBR-0401`/`HBR-0417`) ride through in the detail;
/// [`CliError::Orchestration`] when `cache.dir` needs `$HOME` to expand
/// `~` and the environment map has none, or when the effective backend
/// text is not one of `auto | peregrine | ld64`.
pub fn resolve(
    root: &Path,
    env: &BTreeMap<String, String>,
    cli_overrides: &BTreeMap<String, String>,
) -> CliResult<ResolvedConfig> {
    let mut layers = LayeredConfig::new();
    layers.push_defaults_layer();
    let text_layers = [
        ("user", user_config_path(env)),
        ("repo", Some(root.join("hobereau.toml"))),
        ("local", Some(root.join(LOCAL_CONFIG_NAME))),
    ];
    for (name, path) in text_layers
        .into_iter()
        .filter_map(|(name, path)| path.map(|path| (name, path)))
    {
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|error| CliError::ManifestInvalid {
            detail: format!("could not read {}: {error}", path.display()),
        })?;
        let source = path.display().to_string();
        layers
            .push_text_layer(name, Some(source.as_str()), &text)
            .map_err(|error| CliError::ManifestInvalid {
                detail: error.to_string(),
            })?;
    }
    layers.push_env_layer(env);
    layers.push_cli_layer(cli_overrides);
    let resolution = layers
        .resolve()
        .map_err(|error| CliError::ManifestInvalid {
            detail: error.to_string(),
        })?;

    let mut origins = BTreeMap::new();
    for key in RESOLVED_KEYS {
        if let Some(entry) = resolution.effective.get(key) {
            origins.insert(key.to_owned(), entry.render_origin());
        }
    }
    let jobs = match resolution.effective.get("build.jobs") {
        Some(entry) => match &entry.value {
            ConfigValue::Integer(value) => usize::try_from(*value).unwrap_or(0),
            other => {
                return Err(CliError::Orchestration {
                    detail: format!("build.jobs must be an integer, got {other}"),
                });
            }
        },
        None => 0,
    };
    let backend = match resolution.effective.get("link.backend") {
        Some(entry) => entry
            .value
            .to_string()
            .parse()
            .map_err(|_| CliError::Orchestration {
                detail: format!(
                    "link.backend {:?} is not one of auto | peregrine | ld64",
                    entry.value
                ),
            })?,
        None => BackendConfig::Auto,
    };
    let cache_text = resolution.effective.get("cache.dir").map_or_else(
        || "~/.cache/hobereau".to_owned(),
        |entry| entry.value.to_string(),
    );
    let cache_dir = expand_home(&cache_text, env).ok_or_else(|| CliError::Orchestration {
        detail: format!(
            "cache.dir {cache_text:?} needs $HOME to expand `~` and the environment has none"
        ),
    })?;
    let verify_cas = resolution
        .effective
        .get("cache.verify")
        .is_some_and(|entry| entry.value == ConfigValue::Flag(true));
    let unstable_features = match resolution.effective.get("unstable.features") {
        Some(entry) => match &entry.value {
            ConfigValue::List(values) => values.clone(),
            other => {
                return Err(CliError::Orchestration {
                    detail: format!("unstable.features must be a list, got {other}"),
                });
            }
        },
        None => Vec::new(),
    };
    let swift_incremental = match resolution.effective.get("compile.swift.incremental") {
        Some(entry) => {
            hbr_compile::SwiftIncremental::parse(&entry.value.to_string()).map_err(|_| {
                CliError::Orchestration {
                    detail: format!(
                        "compile.swift.incremental {:?} is not one of driver | primary-files",
                        entry.value
                    ),
                }
            })?
        }
        None => hbr_compile::SwiftIncremental::Off,
    };
    Ok(ResolvedConfig {
        jobs,
        backend,
        cache_dir,
        verify_cas,
        swift_incremental,
        origins,
        unstable_features,
    })
}

/// The user config path under `$HOME` from the injected env, when home is
/// set. The HM-116 `config` surface writes (and opens an editor over)
/// this same file, so get/set/edit and the resolution share one path.
pub(crate) fn user_config_path(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let home = env.get("HOME")?;
    let mut path = PathBuf::from(home);
    for component in USER_CONFIG_RELATIVE {
        path.push(component);
    }
    Some(path)
}

/// Expands a leading `~` against `$HOME` from the injected env; other
/// forms (absolute, relative) ride through unchanged.
fn expand_home(text: &str, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    if let Some(rest) = text.strip_prefix("~/") {
        return env.get("HOME").map(|home| PathBuf::from(home).join(rest));
    }
    if text == "~" {
        return env.get("HOME").map(PathBuf::from);
    }
    Some(PathBuf::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_with(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn defaults_win_when_nothing_else_sets_them() {
        let env = env_with(&[("HOME", "/home/test")]);
        let config = resolve(Path::new("/nonexistent-root"), &env, &BTreeMap::new())
            .expect("defaults resolve");
        assert_eq!(config.jobs, 0);
        assert_eq!(config.backend, BackendConfig::Auto);
        assert!(!config.verify_cas);
        assert_eq!(
            config.cache_dir,
            PathBuf::from("/home/test/.cache/hobereau"),
            "cache.dir expands ~ against the injected HOME"
        );
        assert!(
            origins_say(&config.origins, "build.jobs", "defaults"),
            "origins name the winning layer: {:?}",
            config.origins
        );
    }

    #[test]
    fn manifest_beats_defaults_and_env_beats_manifest() {
        let root = std::env::temp_dir().join(format!("hbr-cli-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[build]\njobs = 3\n",
        )
        .expect("manifest");
        let env = env_with(&[("HOME", "/home/test")]);
        let from_manifest =
            resolve(&root, &env, &BTreeMap::new()).expect("manifest layer resolves");
        assert_eq!(from_manifest.jobs, 3);
        assert!(
            origins_say(&from_manifest.origins, "build.jobs", "repo"),
            "the repo layer wins over defaults: {:?}",
            from_manifest.origins
        );

        let env_with_jobs = env_with(&[("HOME", "/home/test"), ("HBR_BUILD_JOBS", "5")]);
        let from_env =
            resolve(&root, &env_with_jobs, &BTreeMap::new()).expect("env layer resolves");
        assert_eq!(from_env.jobs, 5, "HBR_BUILD_JOBS beats the manifest (A.11)");
        assert!(origins_say(&from_env.origins, "build.jobs", "env"));

        let cli = BTreeMap::from([("build.jobs".to_owned(), "7".to_owned())]);
        let from_cli = resolve(&root, &env_with_jobs, &cli).expect("cli layer resolves");
        assert_eq!(from_cli.jobs, 7, "the CLI layer beats everything (A.11)");
        assert!(origins_say(&from_cli.origins, "build.jobs", "cli"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_override_beats_repo_manifest() {
        let root = std::env::temp_dir().join(format!("hbr-cli-cfg-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[link]\nbackend = \"ld64\"\n",
        )
        .expect("manifest");
        std::fs::write(
            root.join("hobereau.local.toml"),
            "[link]\nbackend = \"peregrine\"\n",
        )
        .expect("local");
        let env = env_with(&[("HOME", "/home/test")]);
        let config = resolve(&root, &env, &BTreeMap::new()).expect("local layer resolves");
        assert_eq!(config.backend, BackendConfig::Peregrine);
        assert!(origins_say(&config.origins, "link.backend", "local"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_backend_text_fails_closed() {
        let root = std::env::temp_dir().join(format!("hbr-cli-cfg-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[link]\nbackend = \"warp\"\n",
        )
        .expect("manifest");
        let env = env_with(&[("HOME", "/home/test")]);
        // The typed manifest schema refuses the value at the text layer
        // (HBR-0401): an invalid backend never resolves.
        let error = resolve(&root, &env, &BTreeMap::new()).expect_err("warp is refused");
        assert!(matches!(error, CliError::ManifestInvalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compile_swift_incremental_resolves_and_defaults_off() {
        let root = std::env::temp_dir().join(format!("hbr-cli-cfg-incr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        // The key absent resolves to off.
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
        )
        .expect("manifest");
        let env = env_with(&[("HOME", "/home/test")]);
        let config = resolve(&root, &env, &BTreeMap::new()).expect("absent key resolves");
        assert_eq!(config.swift_incremental, hbr_compile::SwiftIncremental::Off);

        // The repo manifest sets the documented value; the origin names
        // the repo layer.
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[compile.swift]\nincremental = \"driver\"\n",
        )
        .expect("manifest");
        let config = resolve(&root, &env, &BTreeMap::new()).expect("driver resolves");
        assert_eq!(
            config.swift_incremental,
            hbr_compile::SwiftIncremental::Driver
        );
        assert!(origins_say(
            &config.origins,
            "compile.swift.incremental",
            "repo"
        ));

        // An unknown value fails closed at the text layer (HBR-0401).
        std::fs::write(
            root.join("hobereau.toml"),
            "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[compile.swift]\nincremental = \"warp\"\n",
        )
        .expect("manifest");
        let error = resolve(&root, &env, &BTreeMap::new()).expect_err("warp is refused");
        assert!(matches!(error, CliError::ManifestInvalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Whether the origin rendering of `key` names `layer`.
    fn origins_say(origins: &BTreeMap<String, String>, key: &str, layer: &str) -> bool {
        origins
            .get(key)
            .is_some_and(|rendering| rendering.contains(&format!("[{layer}]")))
    }
}
