//! The HM-125 unstable tier: experimental features are reachable only
//! via the `--unstable` flag or the `[unstable]` features table, and
//! `hobereau unstable list` names every registered feature with its
//! gate state (A3). The registry is append-only like the diagnostic
//! registry: a feature leaves the list only when the milestone that
//! stabilizes it says so, never by silent removal.

use std::fmt::Write as _;

use serde_json::Value;

use crate::error::CliError;

/// The schema the `unstable list` document carries.
pub const UNSTABLE_LIST_SCHEMA: &str = "hobereau-unstable-list-v1";

/// One registered experimental feature: the name the gates take, the
/// description the list renders and the release that registered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnstableFeature {
    /// The gate name (`--unstable remote-cache`).
    pub name: &'static str,
    /// What enabling it makes reachable.
    pub description: &'static str,
    /// The release that registered the feature.
    pub since: &'static str,
    /// The surface the feature gates (the `HBR-0934` detail).
    pub surface: &'static str,
}

/// The registry (append-only; HM-125 registered the first feature).
pub const FEATURES: &[UnstableFeature] = &[UnstableFeature {
    name: "remote-cache",
    description: "the REAPI remote cache tier: `cache prefetch --remote URL` fetches \
                  a plan's action-entry blobs through the real `HttpCasBackend` HTTP \
                  client (hbr-remote), content-verified into the local CAS",
    since: "v0.9",
    surface: "cache prefetch --remote",
}];

/// Is the named feature registered? An unregistered name in a gate is a
/// usage error (`--unstable typo` never silently no-ops).
#[must_use]
pub fn registered(name: &str) -> bool {
    FEATURES.iter().any(|feature| feature.name == name)
}

/// The gate check (A3's "reachable only via"): the feature must be
/// registered AND enabled by at least one of the two gates — the
/// `--unstable` argv flags (repeatable) or the `[unstable] features`
/// table the layered config resolved. Otherwise the typed
/// [`CliError::UnstableDisabled`] refusal (`HBR-0934`).
///
/// # Errors
///
/// [`CliError::Usage`] for an unregistered name (the typo refuses at
/// usage level, exit 2); [`CliError::UnstableDisabled`] when registered
/// but gated off.
pub fn ensure_enabled(
    feature: &str,
    cli_flags: &[String],
    table_features: &[String],
) -> Result<(), CliError> {
    let Some(spec) = FEATURES.iter().find(|spec| spec.name == feature) else {
        return Err(CliError::Usage {
            detail: format!(
                "--unstable {feature:?} is not a registered feature; `hobereau unstable \
                 list` names the registry"
            ),
        });
    };
    let enabled = cli_flags.iter().any(|name| name == spec.name)
        || table_features.iter().any(|name| name == spec.name);
    if enabled {
        Ok(())
    } else {
        Err(CliError::UnstableDisabled {
            feature: spec.name.to_owned(),
            surface: spec.surface.to_owned(),
        })
    }
}

/// The union of both gates: the features the argv flags and the
/// `[unstable]` table enable together (the `unstable list` document's
/// `enabled` field and the gate checks both read this set).
#[must_use]
pub fn enabled_features(cli_flags: &[String], table_features: &[String]) -> Vec<String> {
    FEATURES
        .iter()
        .filter(|spec| {
            cli_flags.iter().any(|name| name == spec.name)
                || table_features.iter().any(|name| name == spec.name)
        })
        .map(|spec| spec.name.to_owned())
        .collect()
}

/// The schema-versioned `unstable list` document: every registered
/// feature with its description, gate surfaces and enabled state.
#[must_use]
pub fn list_json(cli_flags: &[String], table_features: &[String]) -> Value {
    let enabled = enabled_features(cli_flags, table_features);
    let features: Vec<Value> = FEATURES
        .iter()
        .map(|spec| {
            serde_json::json!({
                "name": spec.name,
                "description": spec.description,
                "since": spec.since,
                "gates": ["--unstable <feature>", "[unstable] features"],
                "surface": spec.surface,
                "enabled": enabled.iter().any(|name| name == spec.name),
            })
        })
        .collect();
    serde_json::json!({
        "schema": UNSTABLE_LIST_SCHEMA,
        "features": features,
    })
}

/// The `unstable list` human rendering: one line per feature, the
/// enabled state first.
#[must_use]
pub fn render_human(cli_flags: &[String], table_features: &[String]) -> String {
    let enabled = enabled_features(cli_flags, table_features);
    let mut out = String::from("registered unstable features:\n");
    for spec in FEATURES {
        let state = if enabled.iter().any(|name| name == spec.name) {
            "enabled"
        } else {
            "disabled"
        };
        let _ = writeln!(
            out,
            "  {state:>8}  {} — {} (since {}, gates: --unstable <feature>, [unstable] \
             features)",
            spec.name, spec.description, spec.since
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_refuses_registered_but_disabled_and_unknown_names() {
        assert!(ensure_enabled("remote-cache", &["remote-cache".to_owned()], &[]).is_ok());
        assert!(ensure_enabled("remote-cache", &[], &["remote-cache".to_owned()]).is_ok());
        let error = ensure_enabled("remote-cache", &[], &[]).expect_err("gated off");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("the unstable feature \"remote-cache\" is not enabled"),
            "{error}"
        );
        let unknown = ensure_enabled("no-such-feature", &["no-such-feature".to_owned()], &[])
            .expect_err("unregistered");
        assert!(matches!(unknown, CliError::Usage { .. }), "{unknown}");
    }

    #[test]
    fn the_list_document_is_schema_versioned_and_honest() {
        let value = list_json(&["remote-cache".to_owned()], &[]);
        assert_eq!(value["schema"], UNSTABLE_LIST_SCHEMA);
        assert_eq!(value["features"][0]["enabled"], true, "the flag enabled it");
        let disabled = list_json(&[], &[]);
        assert_eq!(
            disabled["features"][0]["enabled"], false,
            "no gate, no enablement"
        );
    }
}
