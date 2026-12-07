//! HM-20 demo: the layered configuration end to end — defaults, user
//! config, repo `hobereau.toml`, gitignored `hobereau.local.toml`, the
//! `HBR_*` env layer and CLI overrides resolved with per-key origins,
//! unknown-key warnings with spans and did-you-mean suggestions, and the
//! `schema_version` migration report. Everything runs on Linux with fake
//! layer texts (T2 discipline).
//!
//! Run: `cargo run -p hbr-model --example config_layers`

use std::collections::BTreeMap;

use hbr_model::{ConfigValue, LayeredConfig, config_layers, migrate_config};

/// The repo `hobereau.toml` of the demo (one typo'd key on purpose).
const REPO_CONFIG: &str = r#"
schema_version = 1

[project]
name = "HelloApp"
platforms = ["macos"]
min_os = "13.0"
bundle_identifier = "dev.example.hello"

[build]
jobs = 8
jobz = 4
"#;

fn main() {
    let mut config = LayeredConfig::new();

    // defaults < user < repo < local < env < cli (A.11).
    config.push_defaults_layer();
    config
        .push_text_layer(
            config_layers::USER,
            Some("~/.config/hobereau/config.toml"),
            "[cache]\nverify = true\n",
        )
        .expect("the user layer parses");
    config
        .push_text_layer(config_layers::REPO, Some("hobereau.toml"), REPO_CONFIG)
        .expect("the repo layer parses");
    config
        .push_text_layer(
            config_layers::LOCAL,
            Some("hobereau.local.toml"),
            "[cache]\ndir = \"/tmp/hobereau-demo-cache\"\n",
        )
        .expect("the local layer parses");
    let mut env = BTreeMap::new();
    env.insert("HBR_BUILD_JOBS".to_owned(), "16".to_owned());
    config.push_env_layer(&env);
    let mut cli = BTreeMap::new();
    cli.insert("link.backend".to_owned(), "peregrine".to_owned());
    config.push_cli_layer(&cli);

    let resolution = config.resolve().expect("the layered config resolves");

    println!("effective configuration (key = value [layer source]):");
    for (key, entry) in resolution.effective.entries() {
        println!("  {key} = {}", entry.render_origin());
    }

    if resolution.warnings.is_empty() {
        println!("\nno config warnings");
    } else {
        println!("\nconfig warnings:");
        for diagnostic in &resolution.warnings {
            println!("  {} {}", diagnostic.code(), diagnostic.message());
            for label in diagnostic.labels() {
                println!("    at {} — {}", label.span.location(), label.message);
            }
        }
    }

    // Precedence provenance in one line per contested key.
    println!("\nwho won (cache.dir, build.jobs, link.backend):");
    for key in ["cache.dir", "build.jobs", "link.backend"] {
        let entry = resolution
            .effective
            .get(key)
            .expect("contested keys are set");
        let value = match &entry.value {
            ConfigValue::Text(text) => text.clone(),
            ConfigValue::Integer(value) => value.to_string(),
            ConfigValue::Flag(value) => value.to_string(),
            ConfigValue::List(items) => items.join(","),
        };
        println!(
            "  {key} = {value:?} from {} {:?}",
            entry.origin.layer, entry.origin.source
        );
    }

    let report = migrate_config(REPO_CONFIG).expect("the demo document migrates");
    println!("\nmigrate: {}", report.render_diff());
}
