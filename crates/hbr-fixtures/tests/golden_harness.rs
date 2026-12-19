//! HM-08 golden harness contract tests.
//!
//! Plan pin (milestones/HM-08.md A3, quoted verbatim): "Goldens update only when
//! `HBR_UPDATE_GOLDENS=1`."

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_fixtures::{GoldenMode, golden_check_pretty_json, golden_check_str_with};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-fixtures-golden-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

#[test]
fn a3_compare_mode_fails_on_mismatch_and_keeps_the_file() {
    let root = scratch("mismatch");
    let path = root.join("render.json");
    std::fs::write(&path, "v1\n").expect("seed golden");

    let error = golden_check_str_with(&path, "v2", GoldenMode::Compare)
        .expect_err("mismatching render must fail");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        Code::new(303),
        "golden mismatch is HBR-0303"
    );
    assert!(
        diagnostic.message().contains("golden mismatch"),
        "message names the condition: {:?}",
        diagnostic.message()
    );
    let expected = diagnostic
        .context()
        .get("expected")
        .expect("expected digest");
    let actual = diagnostic.context().get("actual").expect("actual digest");
    assert_ne!(expected, actual, "digests differ for differing bytes");

    // The golden file is untouched by a failed comparison.
    assert_eq!(
        std::fs::read_to_string(&path).expect("golden intact"),
        "v1\n"
    );
}

#[test]
fn a3_update_mode_rewrites_and_the_next_compare_passes() {
    let root = scratch("update");
    let path = root.join("render.json");

    golden_check_str_with(&path, "first", GoldenMode::Update).expect("update writes");
    assert_eq!(
        std::fs::read_to_string(&path).expect("golden exists"),
        "first\n"
    );

    golden_check_str_with(&path, "first", GoldenMode::Compare).expect("matching compare");

    golden_check_str_with(&path, "second generation", GoldenMode::Update).expect("update rewrites");
    assert_eq!(
        std::fs::read_to_string(&path).expect("golden exists"),
        "second generation\n"
    );
}

#[test]
fn a3_only_exact_1_enables_update_from_env() {
    // Mirrors std::env without unsafe set_var (edition 2024 forbids it under
    // the workspace-wide unsafe_code = "forbid").
    let env_updates = std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1");
    let expected = if env_updates {
        GoldenMode::Update
    } else {
        GoldenMode::Compare
    };
    assert_eq!(
        GoldenMode::from_env(),
        expected,
        "only HBR_UPDATE_GOLDENS=1 updates"
    );
}

#[test]
fn a3_pretty_json_goldens_are_deterministic() {
    let root = scratch("json");
    let path = root.join("report.json");
    let value = serde_json::json!({
        "reproducible": true,
        "targets": ["App", "Lib"],
        "checks": { "sdk": "ok", "tools": "ok" }
    });

    golden_check_pretty_json(&path, &value, GoldenMode::Update).expect("update writes");
    let first = std::fs::read_to_string(&path).expect("golden exists");
    golden_check_pretty_json(&path, &value, GoldenMode::Compare).expect("compare passes");

    let other = serde_json::json!({ "targets": ["Lib", "App"], "reproducible": true });
    let error = golden_check_pretty_json(&path, &other, GoldenMode::Compare)
        .expect_err("differing JSON must fail");
    assert_eq!(error.diagnostic().code(), Code::new(303));
    drop(first);
}
