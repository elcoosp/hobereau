//! The registry freshness ratchet (HM-54's "Registry staleness" risk
//! mitigation: "docs-check ties registry to milestone files"): every
//! unsupported-feature entry's planned milestone must exist as a
//! milestone file, its code must be registered in the append-only
//! diagnostic registry under the owning crate, and the table must stay
//! ascending. HM-117 generates the docs page from the same data.

use std::path::PathBuf;

use hbr_diag::{Code, registry};
use hbr_import::{REGISTRY, Severity, registry_json};

/// Every entry's planned milestone file exists (staleness ratchet).
#[test]
fn every_registry_entry_names_an_existing_milestone() {
    let milestones = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../milestones");
    for entry in REGISTRY {
        let file = milestones.join(format!("{}.md", entry.milestone));
        assert!(
            file.exists(),
            "registry entry {} names milestone {} which has no file",
            entry.feature,
            entry.milestone
        );
    }
}

/// Every entry's code is registered, its name matches, and the feature's
/// severity matches the entry kind (blocked = a new 29xx code, gated =
/// the owning crate's existing code).
#[test]
fn every_registry_entry_code_is_registered_with_the_recorded_name() {
    let registry = registry();
    for entry in REGISTRY {
        let code = Code::new(entry.code);
        let registered = registry.entry(code).unwrap_or_else(|| {
            panic!(
                "code {} of {} must be registered",
                entry.code_label, entry.feature
            )
        });
        assert_eq!(
            registered.name(),
            entry.name,
            "entry {} records name {} but the registry carries {}",
            entry.feature,
            entry.name,
            registered.name()
        );
        match entry.severity {
            Severity::Blocked => {
                assert!(
                    (2900..3000).contains(&entry.code),
                    "blocked features carry the hbr-import 29xx block: {}",
                    entry.code_label
                );
            }
            Severity::Gated => {
                assert_ne!(
                    registered.crate_name(),
                    "hbr-import",
                    "gated features reuse the owning crate's code: {}",
                    entry.code_label
                );
            }
        }
    }
}

/// The table stays strictly ascending by code (the render order).
#[test]
fn the_registry_table_is_strictly_ascending_by_code() {
    for pair in REGISTRY.windows(2) {
        assert!(
            pair[0].code < pair[1].code,
            "codes must ascend: {} then {}",
            pair[0].code_label,
            pair[1].code_label
        );
    }
}

/// The doc-shared JSON dump mirrors the table: one object per entry with
/// the fixed key set (HM-117's data contract).
#[test]
fn the_doc_shared_json_dump_mirrors_the_table() {
    let value = registry_json();
    let array = value.as_array().expect("registry_json is an array");
    assert_eq!(array.len(), REGISTRY.len());
    let keys = [
        "feature",
        "code",
        "name",
        "severity",
        "milestone",
        "workaround",
    ];
    for (json_entry, entry) in array.iter().zip(REGISTRY) {
        let object = json_entry.as_object().expect("each entry is an object");
        for key in keys {
            assert!(
                object.contains_key(key),
                "entry {} misses the {key} key",
                entry.feature
            );
        }
        assert_eq!(object["feature"], entry.feature);
        assert_eq!(object["code"], entry.code_label);
        assert_eq!(object["milestone"], entry.milestone);
        assert_eq!(object["severity"], entry.severity.as_str());
    }
}
