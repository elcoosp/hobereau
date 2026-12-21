//! HM-129 pin suite, slice d (the reference image recipe, A4): the
//! golden VM image recipe's DECLARED fingerprint contract — the manifest
//! the recipe must reproduce through a real worker probe. The equality
//! engine speaks the farm's own vocabulary: the declared side is a
//! checked-in manifest whose property names are the REAL wire constants
//! (`hbr.toolchain-fingerprint` / `hbr.sdk-fingerprint`, HM-99 A2), the
//! probe side is a real [`WorkerAgent`] advertisement (the replay path
//! here, the in-image enrollment on the T4 lane).
//!
//! The checked-in manifest ships UNRECORDED (the T4 lane records the
//! digests — the HM-39/40 captures pattern: the lane's artifacts land as
//! a human commit, never a faked T4 result), and the verdict refuses a
//! vacuous pass over an unrecorded declaration.

use std::fs;

use hbr_diag::codes::{
    REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH, REMOTE_WORKER_IMAGE_RECIPE_INVALID,
};
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::image::{DeclaredFingerprint, ImageVerdict, recipe_verdict};
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;

/// HM-129 A4, quoted verbatim:
/// "A reference image recipe produces a worker image whose probe
/// fingerprint equals the declared one (T4)."
const PIN_A4: &str = "A reference image recipe produces a worker image \
whose probe fingerprint equals the declared one (T4).";

/// The checked-in manifest the reference recipe validates against (the
/// REAL artifact under `tools/worker-image/`, not a copy).
fn checked_in_manifest_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/worker-image/declared-fingerprint.json")
}

/// Two distinct 64-hex BLAKE3-shaped digests for the recorded cases.
const TOOLCHAIN_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SDK_DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn other_toolchain_digest() -> String {
    let flipped: String = TOOLCHAIN_DIGEST
        .chars()
        .map(|c| if c == 'a' { 'c' } else { 'a' })
        .collect();
    flipped
}

/// A recorded manifest body for the scratch-dir cases.
fn recorded_manifest(toolchain: &str, sdk: &str) -> String {
    format!(
        r#"{{
  "schema": "worker-image-declared-v1",
  "image": "hobereau-worker-macos",
  "base_image": "ghcr.io/cirruslabs/macos-sonoma-xcode:latest",
  "toolchain": "the Xcode toolchain of the pinned base image",
  "properties": [
    {{ "name": "{PROPERTY_SDK_FINGERPRINT}", "value": "{sdk}" }},
    {{ "name": "{PROPERTY_TOOLCHAIN_FINGERPRINT}", "value": "{toolchain}" }}
  ]
}}
"#
    )
}

/// A4 (T2 half, the equality engine): the probe fingerprint equals the
/// declared one when the enrollment replay carries the manifest's own
/// digests — the same comparison the T4 lane enforces over the image's
/// real probe.
#[test]
fn a4_the_probe_fingerprint_equals_the_declared_one_on_a_matching_enrollment() {
    println!("pin: {PIN_A4}");
    let manifest = recorded_manifest(TOOLCHAIN_DIGEST, SDK_DIGEST);
    let declared = DeclaredFingerprint::parse(&manifest).expect("the recorded manifest parses");
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: TOOLCHAIN_DIGEST.to_owned(),
        sdk: Some(SDK_DIGEST.to_owned()),
    });
    let verdict = recipe_verdict(&agent, &declared);
    assert_eq!(
        verdict,
        ImageVerdict::Equal,
        "the probe fingerprint equals the declared one"
    );

    // The sdk-less advertisement of a base without an SDK fingerprint
    // matches a declaration that names only the toolchain property.
    let toolchain_only = format!(
        r#"{{
  "schema": "worker-image-declared-v1",
  "image": "hobereau-worker-macos",
  "base_image": "ghcr.io/cirruslabs/macos-sonoma-base:latest",
  "toolchain": "the Xcode toolchain of the pinned base image",
  "properties": [
    {{ "name": "{PROPERTY_TOOLCHAIN_FINGERPRINT}", "value": "{TOOLCHAIN_DIGEST}" }}
  ]
}}
"#
    );
    let declared = DeclaredFingerprint::parse(&toolchain_only).expect("parses");
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: TOOLCHAIN_DIGEST.to_owned(),
        sdk: None,
    });
    assert_eq!(
        recipe_verdict(&agent, &declared),
        ImageVerdict::Equal,
        "the sdk-less advertisement matches the toolchain-only declaration"
    );
}

/// A4 (T2 half): a probe fingerprint that differs from the declared one
/// refuses typed (`HBR-1921`) — a worker image is never accepted on a
/// fingerprint the manifest does not declare.
#[test]
fn a4_a_mismatching_image_refuses_typed() {
    println!("pin: {PIN_A4}");
    let manifest = recorded_manifest(TOOLCHAIN_DIGEST, SDK_DIGEST);
    let declared = DeclaredFingerprint::parse(&manifest).expect("parses");
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: other_toolchain_digest(),
        sdk: Some(SDK_DIGEST.to_owned()),
    });
    match recipe_verdict(&agent, &declared) {
        ImageVerdict::Mismatch { detail } => {
            assert!(
                detail.contains(PROPERTY_TOOLCHAIN_FINGERPRINT),
                "the mismatch names the offending property: {detail}"
            );
        }
        other => panic!("a differing digest must refuse: {other:?}"),
    }

    // The typed path through the error enum carries HBR-1921.
    let error = hbr_remote::RemoteError::WorkerImageMismatch {
        detail: String::from("required hbr.toolchain-fingerprint"),
    };
    assert_eq!(
        error.diagnostic().code().raw(),
        REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH,
        "the mismatch maps to HBR-1921"
    );
}

/// A4 (T2 half, the honesty gate): the checked-in manifest ships
/// UNRECORDED — the T4 lane records the digests — and the verdict
/// refuses a vacuous pass over it. An unrecorded declaration is never
/// "equal": the lane runs or the row does not claim A4.
#[test]
fn a4_the_checked_in_manifest_ships_unrecorded_and_refuses_a_vacuous_pass() {
    println!("pin: {PIN_A4}");
    let path = checked_in_manifest_path();
    let body = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("the checked-in manifest exists at {path:?}: {error}"));
    let declared = DeclaredFingerprint::parse(&body)
        .expect("the checked-in manifest parses through the real schema");
    assert!(
        !declared.is_recorded(),
        "the shipped manifest is unrecorded until the T4 lane records it"
    );
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: TOOLCHAIN_DIGEST.to_owned(),
        sdk: Some(SDK_DIGEST.to_owned()),
    });
    assert!(
        matches!(
            recipe_verdict(&agent, &declared),
            ImageVerdict::Unrecorded { .. }
        ),
        "an unrecorded declaration never passes vacuously"
    );
    // The property names are the REAL wire constants, sorted.
    let names: Vec<&str> = declared
        .properties()
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        names,
        vec![PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT],
        "the manifest speaks exactly the advertisement vocabulary"
    );
}

/// The manifest contract is fail-closed: an unknown property name, an
/// unsorted property list, a missing toolchain fingerprint or a
/// recorded value that is not 64-hex refuses typed (`HBR-1920`) — the
/// manifest is the image's identity contract, never a best-effort hint.
#[test]
fn the_manifest_contract_refuses_malformed_declarations_typed() {
    let wrong_name = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"swift.fingerprint","value":"{TOOLCHAIN_DIGEST}"}}]}}"#
    );
    let unsorted = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"{TOOLCHAIN_DIGEST}"}},
{{"name":"{PROPERTY_SDK_FINGERPRINT}","value":"{SDK_DIGEST}"}}]}}"#
    );
    let no_toolchain = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"{PROPERTY_SDK_FINGERPRINT}","value":"{SDK_DIGEST}"}}]}}"#
    );
    let short_hex = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"abc"}}]}}"#
    );
    let wrong_schema = format!(
        r#"{{"schema":"worker-image-v2","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"{TOOLCHAIN_DIGEST}"}}]}}"#
    );
    for (label, body) in [
        ("unknown property name", wrong_name.as_str()),
        ("unsorted properties", unsorted.as_str()),
        ("missing toolchain fingerprint", no_toolchain.as_str()),
        ("non-hex recorded value", short_hex.as_str()),
        ("unknown schema", wrong_schema.as_str()),
    ] {
        let error = DeclaredFingerprint::parse(body).expect_err(label);
        assert_eq!(
            error.diagnostic().code().raw(),
            REMOTE_WORKER_IMAGE_RECIPE_INVALID,
            "{label} refuses HBR-1920"
        );
    }

    // Duplicate properties refuse too.
    let duplicate = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"i","base_image":"b",
"toolchain":"t","properties":[{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"{TOOLCHAIN_DIGEST}"}},
{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"{TOOLCHAIN_DIGEST}"}}]}}"#
    );
    assert!(
        DeclaredFingerprint::parse(&duplicate).is_err(),
        "a duplicated property refuses"
    );
}

/// The T4 real-tool tier (A.12): the reference recipe builds the image
/// (`packer build`), the recipe's in-guest enrollment probe posts the
/// record, and the record's fingerprints EQUAL the declared ones. The
/// workflow (`.github/workflows/worker-image.yml`) runs `packer build`
/// and hands the downloaded record over via `HBR_WORKER_IMAGE_RECORD`;
/// never a session gate.
#[test]
#[cfg(feature = "worker-image-t4")]
#[ignore = "the real image build runs on the macOS worker-image lane only"]
fn a4_t4_the_built_image_probes_to_the_declared_fingerprint() {
    println!("pin: {PIN_A4}");
    let record_path = std::env::var("HBR_WORKER_IMAGE_RECORD")
        .expect("the lane sets HBR_WORKER_IMAGE_RECORD to the downloaded enrollment record");
    let record = fs::read_to_string(&record_path)
        .unwrap_or_else(|error| panic!("the enrollment record exists at {record_path}: {error}"));

    // The record is the enrollment schema the in-guest edge posts: the
    // sorted advertisement properties of the image's own probe.
    let value: serde_json::Value =
        serde_json::from_str(&record).expect("the record is the enrollment JSON");
    assert_eq!(
        value["schema"], "worker-enrollment-record-v1",
        "the record is the real enrollment edge's output"
    );
    let properties = value["properties"].as_array().expect("properties array");
    let mut toolchain: Option<String> = None;
    let mut sdk: Option<String> = None;
    for property in properties {
        let name = property["name"].as_str().expect("property name");
        let digest = property["value"].as_str().expect("property value");
        if name == PROPERTY_TOOLCHAIN_FINGERPRINT {
            toolchain = Some(digest.to_owned());
        } else if name == PROPERTY_SDK_FINGERPRINT {
            sdk = Some(digest.to_owned());
        }
    }
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: toolchain.expect("the image's probe posted its toolchain fingerprint"),
        sdk,
    });

    // The A4 equality, through the same engine the T2 pins exercise.
    let body = fs::read_to_string(checked_in_manifest_path()).expect("the manifest ships");
    let declared = DeclaredFingerprint::parse(&body).expect("the manifest parses");
    assert!(
        declared.is_recorded(),
        "the lane's manifest records the digests before the T4 equality runs"
    );
    assert_eq!(
        recipe_verdict(&agent, &declared),
        ImageVerdict::Equal,
        "the image's probe fingerprint equals the declared one"
    );
}
