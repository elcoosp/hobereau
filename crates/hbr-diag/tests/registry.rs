//! HM-01 registry contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-01 A1): "Diagnostic codes are
//! HBR-4-digit, registered in an append-only registry; codes are never reused
//! or renumbered."

use std::collections::BTreeSet;
use std::str::FromStr;

use hbr_diag::{Code, Registry};

#[test]
fn a1_registry_codes_are_four_digit_unique_and_ascending() {
    let registry = Registry::load(&embedded_registry()).expect("embedded registry validates");
    assert!(!registry.entries().is_empty(), "registry must not be empty");

    let mut seen = BTreeSet::new();
    let mut prev: Option<Code> = None;
    for entry in registry.entries() {
        let raw = entry.code().to_string();
        assert_eq!(raw.len(), 8, "code must be exactly HBR-XXXX: {raw}");
        assert!(
            raw.starts_with("HBR-"),
            "code must carry the HBR- prefix: {raw}"
        );
        assert!(
            raw[4..].bytes().all(|b| b.is_ascii_digit()),
            "code must be 4 digits: {raw}"
        );
        assert!(seen.insert(entry.code()), "codes are never reused: {raw}");
        if let Some(prev) = prev {
            assert!(
                entry.code() > &prev,
                "codes are strictly ascending (append-only order): {raw}"
            );
        }
        prev = Some(*entry.code());
        assert!(!entry.crate_name().is_empty(), "entry must name its crate");
        assert!(
            !entry.message().is_empty(),
            "entry must have a message template"
        );
        assert!(
            !entry.remediation().is_empty(),
            "entry must have a remediation template"
        );
    }
}

#[test]
fn a1_registry_codes_respect_owner_ranges() {
    // ARCHITECTURE.md §8 range table (now declared as data in the registry's
    // [[block]] tables, HM-06 A3): every code sits inside one of its owner
    // crate's declared blocks.
    let registry = Registry::load(&embedded_registry()).expect("embedded registry validates");
    for entry in registry.entries() {
        let raw = entry.code().raw();
        let owned = registry
            .blocks_for(entry.crate_name())
            .iter()
            .any(|(first, last)| raw >= *first && raw <= *last);
        assert!(
            owned,
            "code {} must sit inside a declared block of {}",
            entry.code(),
            entry.crate_name()
        );
    }
}

#[test]
fn a1_renumbering_a_code_fails_validation() {
    // "never reused or renumbered": a registry with a duplicate code must be
    // rejected by validation, not silently accepted.
    let duplicate = embedded_registry().replace("code = \"HBR-0002\"", "code = \"HBR-0001\"");
    let error = Registry::load(&duplicate).expect_err("duplicate codes must fail validation");
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0001").unwrap()
    );
}

#[test]
fn a1_out_of_range_code_fails_validation() {
    // An hbr-diag code outside the 00xx range must fail validation.
    let out_of_range = embedded_registry().replace("code = \"HBR-0002\"", "code = \"HBR-0102\"");
    let error = Registry::load(&out_of_range).expect_err("out-of-range codes must fail");
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0001").unwrap()
    );
}

fn embedded_registry() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/registry.toml"))
        .expect("registry.toml exists next to the crate manifest")
}
