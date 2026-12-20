//! HM-20 acceptance pins (`milestones/HM-20.md`, each quoted verbatim per
//! C.10 above the test that encodes it):
//!
//! - **A1** "The precedence order is pinned by a table test across all layers."
//! - **A2** "Every effective value reports its origin."
//! - **A3** "An unknown key yields a warning with a span and a did-you-mean suggestion."
//! - **A4** "The generated JSON Schema matches the Rust types (drift test)."

use std::collections::BTreeMap;

use hbr_diag::Severity;
use hbr_model::{CONFIG_SCHEMA_VERSION, ConfigValue, LayeredConfig, Manifest, config_layers};

/// The `[cache]` text of one layer setting `dir`.
fn cache_dir_layer(dir: &str) -> String {
    format!("[cache]\ndir = \"{dir}\"\n")
}

// ---------------------------------------------------------------------------
// A1 — "The precedence order is pinned by a table test across all layers."
// ---------------------------------------------------------------------------

/// The A.11 precedence order, as constant data: defaults < user config <
/// `hobereau.toml` < `hobereau.local.toml` < `HBR_*` env < CLI.
#[test]
fn a1_the_canonical_layer_list_is_pinned() {
    assert_eq!(
        config_layers::CANONICAL_LAYERS,
        [
            config_layers::DEFAULTS,
            config_layers::USER,
            config_layers::REPO,
            config_layers::LOCAL,
            config_layers::ENV,
            config_layers::CLI,
        ]
    );
}

/// The table test: one row per layer; each row stacks the layers up to
/// and including the row's layer, each setting `cache.dir`, and the
/// effective value must come from the highest layer that set it.
#[test]
fn a1_precedence_is_pinned_by_the_layer_table() {
    // (layer, marker value it sets; the defaults row uses the built-in
    // default from the schema table).
    let rows: [(&str, &str); 6] = [
        (config_layers::DEFAULTS, "~/.cache/hobereau"),
        (config_layers::USER, "user-value"),
        (config_layers::REPO, "repo-value"),
        (config_layers::LOCAL, "local-value"),
        (config_layers::ENV, "env-value"),
        (config_layers::CLI, "cli-value"),
    ];
    for (stop, (expected_layer, expected_value)) in rows.iter().enumerate() {
        let mut config = LayeredConfig::new();
        for (layer, value) in rows.iter().take(stop + 1) {
            match *layer {
                config_layers::DEFAULTS => config.push_defaults_layer(),
                config_layers::ENV => {
                    let mut env = BTreeMap::new();
                    env.insert("HBR_CACHE_DIR".to_owned(), (*value).to_owned());
                    config.push_env_layer(&env);
                }
                config_layers::CLI => {
                    let mut cli = BTreeMap::new();
                    cli.insert("cache.dir".to_owned(), (*value).to_owned());
                    config.push_cli_layer(&cli);
                }
                _ => config
                    .push_text_layer(layer, None, &cache_dir_layer(value))
                    .expect("the layer text parses"),
            }
        }
        let resolution = config.resolve().expect("resolves");
        let entry = resolution
            .effective
            .get("cache.dir")
            .expect("cache.dir is effective");
        assert_eq!(
            entry.origin.layer, *expected_layer,
            "row {stop}: the highest layer that set cache.dir wins"
        );
        assert_eq!(
            entry.value,
            ConfigValue::Text((*expected_value).to_owned()),
            "row {stop}: the winning layer's value is effective"
        );
    }
}

// ---------------------------------------------------------------------------
// A2 — "Every effective value reports its origin."
// ---------------------------------------------------------------------------

#[test]
fn a2_every_effective_value_reports_its_origin() {
    let mut config = LayeredConfig::new();
    config.push_defaults_layer();
    config
        .push_text_layer(
            config_layers::REPO,
            Some("hobereau.toml"),
            "[project]\nname = \"HelloApp\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.example.hello\"\n\n[toolchain]\ndeveloper_dir = \"/Applications/Xcode.app/Contents/Developer\"\n\n[build]\njobs = 8\n",
        )
        .expect("the layer text parses");
    let mut env = BTreeMap::new();
    env.insert("HBR_CACHE_DIR".to_owned(), "/tmp/hbr-cache".to_owned());
    config.push_env_layer(&env);
    let resolution = config.resolve().expect("resolves");
    assert_eq!(
        resolution.effective.entries().count(),
        13,
        "every known key is effective (HM-52 adds scripts.mode, HM-125 adds unstable.features)"
    );
    for (key, entry) in resolution.effective.entries() {
        assert!(
            config_layers::CANONICAL_LAYERS.contains(&entry.origin.layer.as_str()),
            "{key} reports a canonical layer: {entry:?}"
        );
    }
    // Concrete origins: the repo text layer carries source and span; the
    // env layer names its variable.
    let jobs = resolution.effective.get("build.jobs").expect("set");
    assert_eq!(jobs.origin.layer, config_layers::REPO);
    assert_eq!(jobs.origin.source.as_deref(), Some("hobereau.toml"));
    let span = jobs.origin.span.as_ref().expect("text layers carry spans");
    assert!(span.start.line > 0, "the span points into the layer text");

    let dir = resolution.effective.get("cache.dir").expect("set");
    assert_eq!(dir.origin.layer, config_layers::ENV);
    assert_eq!(dir.value, ConfigValue::Text("/tmp/hbr-cache".to_owned()));
    assert_eq!(
        dir.origin.source.as_deref(),
        Some("HBR_CACHE_DIR"),
        "the env origin names the variable"
    );

    let backend = resolution.effective.get("link.backend").expect("default");
    assert_eq!(backend.origin.layer, config_layers::DEFAULTS);
    assert_eq!(backend.value, ConfigValue::Text("auto".to_owned()));
}

#[test]
fn a2_env_and_cli_values_coerce_to_the_schema_types() {
    let mut config = LayeredConfig::new();
    config.push_defaults_layer();
    let mut env = BTreeMap::new();
    env.insert("HBR_BUILD_JOBS".to_owned(), "8".to_owned());
    env.insert("HBR_CACHE_VERIFY".to_owned(), "true".to_owned());
    config.push_env_layer(&env);
    let mut cli = BTreeMap::new();
    cli.insert("build.jobs".to_owned(), "16".to_owned());
    config.push_cli_layer(&cli);
    let resolution = config.resolve().expect("resolves");
    assert_eq!(
        resolution.effective.get("build.jobs").expect("set").value,
        ConfigValue::Integer(16),
        "the CLI layer wins over env and coerces to the schema type"
    );
    assert_eq!(
        resolution.effective.get("cache.verify").expect("set").value,
        ConfigValue::Flag(true),
        "env booleans coerce"
    );
}

#[test]
fn a2_invalid_coercions_fail_closed() {
    let mut config = LayeredConfig::new();
    config.push_defaults_layer();
    let mut env = BTreeMap::new();
    env.insert("HBR_BUILD_JOBS".to_owned(), "many".to_owned());
    config.push_env_layer(&env);
    let error = config.resolve().expect_err("not an integer");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0417");
}

// ---------------------------------------------------------------------------
// A3 — "An unknown key yields a warning with a span and a did-you-mean
// suggestion."
// ---------------------------------------------------------------------------

#[test]
fn a3_unknown_key_yields_a_warning_with_span_and_did_you_mean() {
    let mut config = LayeredConfig::new();
    config.push_defaults_layer();
    config
        .push_text_layer(
            config_layers::REPO,
            Some("hobereau.toml"),
            "[build]\njobz = 4\n",
        )
        .expect("the layer text parses");
    let resolution = config.resolve().expect("the document still resolves");
    let warning = resolution
        .warnings
        .iter()
        .find(|diagnostic| diagnostic.code().to_string() == "HBR-0416")
        .expect("the unknown key is warned");
    assert_eq!(
        warning.severity(),
        Severity::Warning,
        "a warning, not an error"
    );
    assert!(
        warning.message().contains("jobz"),
        "the unknown key is named: {warning:?}"
    );
    assert!(
        warning.message().contains("build.jobs"),
        "the did-you-mean suggestion is carried: {warning:?}"
    );
    let label = warning
        .labels()
        .iter()
        .find(|label| label.primary)
        .expect("the warning carries a primary span");
    assert_eq!(
        label.span.file, "hobereau.toml",
        "the layer source is named"
    );
    assert_eq!(label.span.start.line, 2, "the key is on line 2");
    assert_eq!(label.span.start.column, 1, "the key starts at column 1");
    assert_eq!(
        label.span.end.column, 5,
        "the span covers the four key bytes"
    );
}

#[test]
fn a3_unknown_sections_are_warned_too() {
    let mut config = LayeredConfig::new();
    config.push_defaults_layer();
    config
        .push_text_layer(
            config_layers::REPO,
            Some("hobereau.toml"),
            "[siginng]\nbroken = true\n",
        )
        .expect("the layer text parses");
    let resolution = config.resolve().expect("resolves");
    let warning = resolution
        .warnings
        .iter()
        .find(|diagnostic| diagnostic.code().to_string() == "HBR-0416")
        .expect("the unknown section is warned");
    assert!(
        warning.message().contains("signing"),
        "the section did-you-mean fires: {warning:?}"
    );
}

#[test]
fn a3_reserved_tables_fail_closed_on_content() {
    let error = Manifest::from_toml_str("[project]\nname = \"A\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[signing]\nidentity = \"x\"\n").expect_err("reserved content");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0417");
    assert!(
        error.to_string().contains("[signing]"),
        "the reserved table is named: {error}"
    );
    // An empty reserved table is legal (reserved-only).
    let manifest = Manifest::from_toml_str(
        "[project]\nname = \"A\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[signing]\n[unstable]\n",
    )
    .expect("empty reserved tables parse");
    assert!(manifest.signing.is_some());
    assert!(manifest.unstable.is_some());
}

// ---------------------------------------------------------------------------
// A4 — "The generated JSON Schema matches the Rust types (drift test)."
// ---------------------------------------------------------------------------

#[test]
fn a4_the_json_schema_is_golden_stable() {
    let schema = hbr_model::config_json_schema();
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/config_schema_v1.json");
    hbr_fixtures::golden_check_str(
        &golden,
        &serde_json::to_string_pretty(&schema).expect("serializes"),
    )
    .expect("A4: the schema matches the golden");
}

#[test]
fn a4_the_schema_covers_exactly_the_typed_keys() {
    // The drift runs in both directions: every typed manifest key is in
    // the schema, and every schema leaf is a typed key.
    let manifest = Manifest::from_toml_str(
        "[project]\nname = \"A\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.example.a\"\n\n[toolchain]\ndeveloper_dir = \"/Applications/Xcode.app/Contents/Developer\"\n\n[link]\nbackend = \"peregrine\"\nperegrine = \"pgr\"\n\n[cache]\ndir = \"/tmp/c\"\nverify = true\n\n[build]\njobs = 4\n",
    )
    .expect("parses");
    let typed_keys: Vec<String> = manifest.config_entries().keys().cloned().collect();
    let schema = hbr_model::config_json_schema();
    let schema_keys = hbr_model::schema_config_keys(&schema);
    for key in &typed_keys {
        assert!(
            schema_keys.contains(key),
            "{key} exists on the Manifest but is missing from the schema"
        );
    }
    for key in &schema_keys {
        assert!(
            typed_keys.contains(key),
            "{key} is in the schema but not on the Manifest"
        );
    }
    assert_eq!(typed_keys.len(), schema_keys.len(), "no drift either way");
}

// ---------------------------------------------------------------------------
// schema_version and the migration framework
// ---------------------------------------------------------------------------

#[test]
fn the_schema_version_constant_is_pinned() {
    assert_eq!(CONFIG_SCHEMA_VERSION, 1);
}

#[test]
fn unknown_schema_versions_fail_closed() {
    let error = hbr_model::migrate_config(
        "schema_version = 99\n[project]\nname = \"A\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect_err("version 99 is from the future");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0418");
}

#[test]
fn current_documents_report_no_migration_steps() {
    let report = hbr_model::migrate_config(
        "[project]\nname = \"A\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("v1 documents are current");
    assert_eq!(report.from_version, CONFIG_SCHEMA_VERSION);
    assert_eq!(report.to_version, CONFIG_SCHEMA_VERSION);
    assert!(report.steps.is_empty(), "no historical versions exist yet");
    let diff = report.render_diff();
    assert!(
        diff.contains("no migration"),
        "the migrate diff says the document is current: {diff}"
    );
}

#[test]
fn migration_steps_render_key_level_diffs() {
    let step = hbr_model::MigrationStep {
        from_version: 1,
        to_version: 2,
        summary: "rename cache.dir to cache.root",
        changes: vec![hbr_model::MigrationChange {
            kind: hbr_model::ChangeKind::Renamed {
                from: "cache.dir".to_owned(),
                to: "cache.root".to_owned(),
            },
        }],
    };
    let rendered = step.render();
    assert!(rendered.contains("cache.dir"), "the old key: {rendered}");
    assert!(rendered.contains("cache.root"), "the new key: {rendered}");
    assert!(rendered.contains("rename"), "the change kind: {rendered}");
}
