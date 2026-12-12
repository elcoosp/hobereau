//! HM-07 `hobereau.toml` manifest loader tests (docs/ARCHITECTURE.md §7).

use hbr_model::{LinkBackend, Manifest, Platform};

/// The §7 phase-1 schema example, verbatim except the optional `developer_dir`
/// comment line.
const SCHEMA_EXAMPLE: &str = r#"
[project]
name = "HelloApp"
platforms = ["macos"]
min_os = "13.0"

[toolchain]
developer_dir = "/Applications/Xcode.app/Contents/Developer"

[link]
backend = "auto"
peregrine = ""

[cache]
dir = "~/.cache/hobereau"
verify = false

[build]
jobs = 0
"#;

#[test]
fn section_7_schema_example_parses_field_by_field() {
    let manifest = Manifest::from_toml_str(SCHEMA_EXAMPLE).expect("§7 example parses");
    assert_eq!(manifest.project.name, "HelloApp");
    assert_eq!(manifest.project.platforms, vec![Platform::MacOs]);
    assert_eq!(manifest.project.min_os, "13.0");
    assert_eq!(
        manifest
            .toolchain
            .as_ref()
            .and_then(|t| t.developer_dir.as_deref()),
        Some("/Applications/Xcode.app/Contents/Developer")
    );
    assert_eq!(manifest.link.backend, LinkBackend::Auto);
    assert_eq!(manifest.link.peregrine, "");
    assert_eq!(manifest.cache.dir, "~/.cache/hobereau");
    assert!(!manifest.cache.verify);
    assert_eq!(manifest.build.jobs, 0);
}

#[test]
fn minimal_manifest_fills_the_documented_defaults() {
    let manifest = Manifest::from_toml_str(
        "[project]\nname = \"Solo\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("minimal manifest parses");
    assert_eq!(
        manifest.link.backend,
        LinkBackend::Auto,
        "backend defaults to auto"
    );
    assert_eq!(
        manifest.link.peregrine, "",
        "peregrine path defaults to empty"
    );
    assert_eq!(
        manifest.cache.dir, "~/.cache/hobereau",
        "cache dir default (§7)"
    );
    assert!(!manifest.cache.verify, "verify defaults to false");
    assert_eq!(manifest.build.jobs, 0, "0 = num_cpus (§7)");
    assert!(
        manifest.toolchain.is_none(),
        "toolchain section is optional"
    );
}

#[test]
fn missing_project_fields_fail_with_hbr_0401() {
    for broken in [
        "[link]\nbackend = \"auto\"\n",
        "[project]\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
        "[project]\nname = \"NoPlatforms\"\nmin_os = \"13.0\"\n",
        "[project]\nname = \"NoMinOs\"\nplatforms = [\"macos\"]\n",
    ] {
        let error = Manifest::from_toml_str(broken).expect_err("missing fields fail closed");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0401",
            "manifest violation is HBR-0401: {error}"
        );
    }
}

#[test]
fn unknown_backend_value_fails_with_hbr_0401() {
    let error = Manifest::from_toml_str(
        "[project]\nname = \"X\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[link]\nbackend = \"gold\"\n",
    )
    .expect_err("unknown backend fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0401");
    assert!(
        error.diagnostic().message().contains("gold"),
        "the offending value is named: {error}"
    );
}

#[test]
fn unknown_platform_value_fails_with_hbr_0404() {
    // HM-66 widened the set (ios, tvos, watchos, visionos, catalyst join
    // macos); a name outside the set still fails closed with the
    // registered model code.
    let error = Manifest::from_toml_str(
        "[project]\nname = \"X\"\nplatforms = [\"windowsce\"]\nmin_os = \"13.0\"\n",
    )
    .expect_err("unknown platform fails");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0404",
        "platform violations use the registered model code"
    );
    assert!(
        error.diagnostic().message().contains("windowsce"),
        "the offending value is named: {error}"
    );
}

#[test]
fn parsing_is_deterministic() {
    let first = Manifest::from_toml_str(SCHEMA_EXAMPLE).expect("first parse");
    let second = Manifest::from_toml_str(SCHEMA_EXAMPLE).expect("second parse");
    assert_eq!(first, second, "two runs produce identical manifests");
}

#[test]
fn every_backend_value_round_trips() {
    for (text, expected) in [
        ("auto", LinkBackend::Auto),
        ("peregrine", LinkBackend::Peregrine),
        ("ld64", LinkBackend::Ld64),
    ] {
        let manifest = Manifest::from_toml_str(&format!(
            "[project]\nname = \"X\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[link]\nbackend = \"{text}\"\n"
        ))
        .expect("backend parses");
        assert_eq!(manifest.link.backend, expected);
    }
}

#[test]
fn unknown_top_level_keys_are_tolerated_for_additive_schema_changes() {
    // §7: "phase-1 schema; additive changes only" — older parsers tolerate
    // keys written by newer versions instead of failing closed on them.
    let manifest = Manifest::from_toml_str(
        "[project]\nname = \"X\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nfuture_key = true\n",
    )
    .expect("additive keys are tolerated");
    assert_eq!(manifest.project.name, "X");
}
