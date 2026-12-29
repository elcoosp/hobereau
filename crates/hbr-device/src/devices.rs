//! The simctl device-list reader and the deterministic destination
//! resolver (HM-88 A1): the recorded
//! `{devices: {<runtime>: [<records>]}}` envelope parses into typed
//! records, and a parsed
//! [`DestinationSpec`] resolves to exactly one simulator UDID — by id
//! when the spec names one, else by name against the highest matching
//! runtime (`OS=latest` rides the same comparison), with a stable
//! UDID tie-break so identical inputs resolve identically every time.
//!
//! Plan pin, quoted verbatim from `milestones/HM-88.md`:
//!
//! > **A1** "run resolves a DestinationSpec to a simulator UDID
//! > deterministically (fixture device lists) and boots only if
//! > needed."

use hbr_model::DestinationSpec;
use serde_json::Value;

use crate::error::{DeviceError, DeviceResult};

/// The state a simulator device sits in (the documented
/// `simctl list devices` state strings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// `Shutdown`: the device is not booted (the run boots it).
    Shutdown,
    /// `Booting`: the device is mid-boot (the run waits on bootstatus).
    Booting,
    /// `Booted`: the device already runs (the run must not boot again).
    Booted,
}

impl DeviceState {
    /// Maps a documented wire state to its typed outcome; `None` for
    /// undocumented strings (the parse layer refuses them with the
    /// typed diagnostic).
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "Shutdown" => Some(Self::Shutdown),
            "Booting" => Some(Self::Booting),
            "Booted" => Some(Self::Booted),
            _ => None,
        }
    }

    /// The wire text of the state.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shutdown => "Shutdown",
            Self::Booting => "Booting",
            Self::Booted => "Booted",
        }
    }
}

/// One parsed simulator device record (one entry of the
/// `simctl list devices --json` envelope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRecord {
    /// The device UDID (`udid`) — the `CoreSimulator` identifier every
    /// verb hangs under.
    pub udid: String,
    /// The device name (`name`, e.g. `iPhone 15`).
    pub name: String,
    /// The device state (`state`).
    pub state: DeviceState,
    /// The runtime identifier the record hangs under (the envelope's
    /// runtime key, e.g. `com.apple.CoreSimulator.SimRuntime.iOS-18-0`).
    pub runtime: String,
    /// The device type identifier (`deviceTypeIdentifier`).
    pub device_type: String,
    /// Whether the device is available for use (`isAvailable`).
    pub is_available: bool,
}

/// Parses a `simctl list devices --json` body into the typed records,
/// in document order.
///
/// # Errors
///
/// [`DeviceError::DeviceListUnreadable`] when the body is not the
/// documented envelope (unparseable JSON, no `devices` object, a
/// record without its udid/name/state, or an undocumented state
/// string).
pub fn parse_device_list(body: &str) -> DeviceResult<Vec<DeviceRecord>> {
    crate::check_json_size(body.len())
        .map_err(|detail| DeviceError::DeviceListUnreadable { detail })?;
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DeviceError::DeviceListUnreadable {
            detail: detail.to_string(),
        })?;
    let devices = envelope
        .get("devices")
        .and_then(Value::as_object)
        .ok_or_else(|| DeviceError::DeviceListUnreadable {
            detail: "the body carries no devices object".to_owned(),
        })?;
    let mut records = Vec::new();
    for (runtime, entries) in devices {
        let entries = entries
            .as_array()
            .ok_or_else(|| DeviceError::DeviceListUnreadable {
                detail: format!("the runtime {runtime} carries no device array"),
            })?;
        for entry in entries {
            records.push(parse_record(runtime, entry)?);
        }
    }
    Ok(records)
}

/// Parses one device record.
fn parse_record(runtime: &str, entry: &Value) -> DeviceResult<DeviceRecord> {
    let field = |key: &str| -> DeviceResult<String> {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| DeviceError::DeviceListUnreadable {
                detail: format!("a {runtime} record carries no {key} string"),
            })
    };
    let state_wire = field("state")?;
    let state =
        DeviceState::from_wire(&state_wire).ok_or_else(|| DeviceError::DeviceListUnreadable {
            detail: format!(
                "the device state {state_wire:?} is not a documented simctl state \
                 (Shutdown, Booting, Booted)"
            ),
        })?;
    Ok(DeviceRecord {
        udid: field("udid")?,
        name: field("name")?,
        state,
        runtime: runtime.to_owned(),
        device_type: entry
            .get("deviceTypeIdentifier")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_default(),
        is_available: entry
            .get("isAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Extracts the numeric version out of a runtime identifier
/// (`com.apple.CoreSimulator.SimRuntime.iOS-18-0` → `(18, 0)`); `None`
/// for identifiers the tooling does not emit in that shape.
#[must_use]
pub fn parse_runtime_version(runtime: &str) -> Option<(u32, u32)> {
    let tail = runtime.rsplit('.').next()?;
    let mut parts = tail.split('-');
    let _os = parts.next()?;
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor))
}

/// A resolved destination: the device the spec names and whether the
/// run must boot it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedDevice {
    /// The matched device record.
    pub record: DeviceRecord,
    /// Whether the run needs to boot (the state is not already
    /// `Booted`).
    pub boot_needed: bool,
}

/// Resolves a parsed [`DestinationSpec`] against the device list (A1):
/// deterministic by construction — the spec's `id` names the UDID
/// directly; otherwise the spec's `name` matches the record names, the
/// spec's `OS` filters the runtime (`latest` or an absent OS take the
/// highest runtime version), and the tie-break is the lowest UDID in
/// lexical order. A spec naming neither a name nor an id refuses
/// typed.
///
/// # Errors
///
/// [`DeviceError::SpecInvalid`] when the spec names neither a device
/// name nor an id; [`DeviceError::DeviceUnmatched`] when no available
/// device matches the search.
pub fn resolve_destination(
    spec: &DestinationSpec,
    devices: &[DeviceRecord],
) -> DeviceResult<ResolvedDevice> {
    // The id form resolves directly (the UDID is the match).
    if let Some(id) = spec.id.as_deref().filter(|text| !text.is_empty()) {
        let record = devices
            .iter()
            .find(|record| record.udid == id)
            .ok_or_else(|| DeviceError::DeviceUnmatched {
                detail: format!("no device carries the id {id}"),
            })?;
        return Ok(ResolvedDevice {
            boot_needed: record.state != DeviceState::Booted,
            record: record.clone(),
        });
    }
    let name = spec
        .name
        .as_deref()
        .filter(|text| !text.is_empty())
        .ok_or_else(|| DeviceError::SpecInvalid {
            detail: "the destination must name a device (a name or an id)".to_owned(),
        })?;
    let mut candidates: Vec<&DeviceRecord> = devices
        .iter()
        .filter(|record| record.is_available && record.name == name)
        .collect();
    if candidates.is_empty() {
        return Err(DeviceError::DeviceUnmatched {
            detail: format!("no available device is named {name:?}"),
        });
    }
    // The OS filter: `latest` (or absent) takes the highest runtime
    // version; a concrete version matches it exactly.
    match spec.os.as_deref().filter(|text| !text.is_empty()) {
        None | Some("latest") => {
            let best = candidates
                .iter()
                .filter_map(|record| parse_runtime_version(&record.runtime))
                .max();
            candidates.retain(|record| parse_runtime_version(&record.runtime) == best);
        }
        Some(version) => {
            let wanted = parse_runtime_version(&format!("iOS-{version}")).ok_or_else(|| {
                DeviceError::SpecInvalid {
                    detail: format!("the OS value {version:?} is not a runtime version"),
                }
            })?;
            candidates.retain(|record| parse_runtime_version(&record.runtime) == Some(wanted));
            if candidates.is_empty() {
                return Err(DeviceError::DeviceUnmatched {
                    detail: format!("no device named {name:?} runs iOS {version}"),
                });
            }
        }
    }
    // The stable tie-break: the lowest UDID in lexical order.
    candidates.sort_by(|a, b| a.udid.cmp(&b.udid));
    let record = candidates[0].clone();
    Ok(ResolvedDevice {
        boot_needed: record.state != DeviceState::Booted,
        record,
    })
}

#[cfg(test)]
mod tests {
    use super::{DeviceState, parse_device_list, parse_runtime_version, resolve_destination};
    use crate::error::DeviceError;
    use hbr_model::DestinationSpec;

    const DEVICES: &str = include_str!("../../../fixtures/device/simctl-devices.json");

    #[test]
    fn the_device_list_parses_in_document_order_with_typed_states() {
        let records = parse_device_list(DEVICES).expect("the fixture parses");
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].udid, "11111111-1111-1111-1111-111111111111");
        assert_eq!(records[0].state, DeviceState::Shutdown);
        assert_eq!(records[1].state, DeviceState::Booted);
        assert_eq!(
            records[2].runtime,
            "com.apple.CoreSimulator.SimRuntime.iOS-18-0"
        );
        assert!(records[1].is_available);
    }

    #[test]
    fn the_runtime_version_parses_out_of_the_identifier() {
        assert_eq!(
            parse_runtime_version("com.apple.CoreSimulator.SimRuntime.iOS-18-0"),
            Some((18, 0))
        );
        assert_eq!(
            parse_runtime_version("com.apple.CoreSimulator.SimRuntime.iOS-17-5"),
            Some((17, 5))
        );
        assert_eq!(parse_runtime_version("nonsense"), None);
    }

    #[test]
    fn malformed_device_lists_refuse_with_the_list_diagnostic() {
        for body in [
            "not json",
            "{}",
            r#"{"devices": 3}"#,
            r#"{"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-18-0": [{"udid": "X"}]}}"#,
            r#"{"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-18-0": [{"udid": "X", "name": "Y", "state": "ZOMBIE"}]}}"#,
        ] {
            match parse_device_list(body) {
                Err(DeviceError::DeviceListUnreadable { .. }) => {}
                other => panic!("a malformed body refuses typed, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_resolution_takes_the_highest_runtime_and_never_errors_on_ties() {
        let records = parse_device_list(DEVICES).expect("the fixture parses");
        // OS=latest (and an absent OS) take the highest runtime: the
        // iOS 18.0 `iPhone 15`, not the iOS 17.5 one.
        for os in [None, Some("latest")] {
            let spec = DestinationSpec {
                platform: Some("iOS Simulator".to_owned()),
                generic: false,
                variant: None,
                arch: None,
                device: None,
                name: Some("iPhone 15".to_owned()),
                id: None,
                os: os.map(str::to_owned),
            };
            let resolved = resolve_destination(&spec, &records).expect("the spec resolves");
            assert_eq!(
                resolved.record.udid, "33333333-3333-3333-3333-333333333333",
                "the highest runtime wins deterministically"
            );
            assert!(resolved.boot_needed);
        }
    }

    #[test]
    fn the_id_form_resolves_directly_and_a_booted_device_needs_no_boot() {
        let records = parse_device_list(DEVICES).expect("the fixture parses");
        let spec = DestinationSpec {
            platform: Some("iOS Simulator".to_owned()),
            generic: false,
            variant: None,
            arch: None,
            device: None,
            name: None,
            id: Some("22222222-2222-2222-2222-222222222222".to_owned()),
            os: None,
        };
        let resolved = resolve_destination(&spec, &records).expect("the spec resolves");
        assert_eq!(resolved.record.name, "iPhone 15 Pro");
        assert!(
            !resolved.boot_needed,
            "an already-Booted device never boots again"
        );
    }

    #[test]
    fn unmatched_and_invalid_specs_refuse_typed() {
        let records = parse_device_list(DEVICES).expect("the fixture parses");
        let spec = DestinationSpec {
            platform: Some("iOS Simulator".to_owned()),
            generic: false,
            variant: None,
            arch: None,
            device: None,
            name: Some("iPhone 99".to_owned()),
            id: None,
            os: None,
        };
        assert!(matches!(
            resolve_destination(&spec, &records),
            Err(DeviceError::DeviceUnmatched { .. })
        ));
        let empty = DestinationSpec {
            platform: Some("iOS Simulator".to_owned()),
            generic: false,
            variant: None,
            arch: None,
            device: None,
            name: None,
            id: None,
            os: None,
        };
        assert!(matches!(
            resolve_destination(&empty, &records),
            Err(DeviceError::SpecInvalid { .. })
        ));
    }
}
