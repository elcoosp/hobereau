//! The device selection (HM-89 A2): a parsed [`CoreDeviceRecord`] list
//! resolves one device by UDID, ECID or name — an exact UDID or ECID is
//! unique per physical device, so those selectors resolve at most one
//! record; a name may match several (the real fleet reuses names), and
//! the ambiguity refuses with every candidate named so the caller can
//! switch to the UDID. Identical inputs resolve identically: the
//! candidate order is the tool's report order and the ambiguity sort is
//! stable on the UDID.
//!
//! Plan pin, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A2** "Device selection by name, UDID or ECID reports ambiguity
//! > with candidates."

use crate::devicectl::CoreDeviceRecord;
use crate::error::{DeviceCandidate, DeviceError, DeviceResult};

/// The selector the run carries: exactly one of the three documented
/// forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceSelector {
    /// The user-visible device name (`deviceProperties.name`).
    Name(String),
    /// The hardware UDID (`hardwareProperties.udid`).
    Udid(String),
    /// The decimal ECID (`hardwareProperties.ecid`).
    Ecid(u64),
}

impl DeviceSelector {
    /// The selector's own text for the refusal details.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            DeviceSelector::Name(name) => format!("name {name:?}"),
            DeviceSelector::Udid(udid) => format!("UDID {udid:?}"),
            DeviceSelector::Ecid(ecid) => format!("ECID {ecid}"),
        }
    }
}

/// Resolves exactly one device from the parsed records: UDID and ECID
/// selectors match the hardware identifiers, the name selector matches
/// the device properties. Zero matches refuse unmatched; more than one
/// refuse ambiguous with the candidate list (UDID order, the stable
/// tie-break).
///
/// # Errors
///
/// [`DeviceError::SelectionUnmatched`] when no record matches;
/// [`DeviceError::SelectionAmbiguous`] with the candidate summaries
/// when several match.
pub fn select_device<'a>(
    devices: &'a [CoreDeviceRecord],
    selector: &DeviceSelector,
) -> DeviceResult<&'a CoreDeviceRecord> {
    let matches: Vec<&CoreDeviceRecord> = devices
        .iter()
        .filter(|device| match selector {
            DeviceSelector::Name(name) => device.properties.name.as_deref() == Some(name),
            DeviceSelector::Udid(udid) => device.hardware.udid.as_deref() == Some(udid),
            DeviceSelector::Ecid(ecid) => device.hardware.ecid == Some(*ecid),
        })
        .collect();
    match matches.as_slice() {
        [] => Err(DeviceError::SelectionUnmatched {
            detail: format!(
                "{} matched none of the {} records the list carried",
                selector.describe(),
                devices.len()
            ),
        }),
        [device] => Ok(device),
        many => {
            let mut candidates: Vec<DeviceCandidate> = many
                .iter()
                .map(|device| DeviceCandidate {
                    udid: device
                        .hardware
                        .udid
                        .clone()
                        .unwrap_or_else(|| "(no UDID)".to_owned()),
                    name: device
                        .properties
                        .name
                        .clone()
                        .unwrap_or_else(|| "(no name)".to_owned()),
                    ecid: device.hardware.ecid,
                    identifier: device.identifier.clone(),
                })
                .collect();
            // The stable candidate order: UDID ascending. Identical
            // inputs list the candidates identically.
            candidates.sort_by(|a, b| a.udid.cmp(&b.udid));
            Err(DeviceError::SelectionAmbiguous { candidates })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DeviceSelector, select_device};
    use crate::devicectl::{
        ConnectionProperties, CoreDeviceRecord, DeviceProperties, HardwareProperties,
    };
    use crate::error::DeviceError;

    fn record(identifier: &str, udid: &str, name: &str, ecid: u64) -> CoreDeviceRecord {
        CoreDeviceRecord {
            identifier: identifier.to_owned(),
            visibility_class: Some("default".to_owned()),
            connection: ConnectionProperties::default(),
            properties: DeviceProperties {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            hardware: HardwareProperties {
                udid: Some(udid.to_owned()),
                ecid: Some(ecid),
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_udid_and_an_ecid_match_at_most_one_record() {
        let devices = vec![
            record("ID-1", "UDID-1", "iPhone SE", 11),
            record("ID-2", "UDID-2", "iPhone SE", 22),
        ];
        let by_udid = select_device(&devices, &DeviceSelector::Udid("UDID-2".to_owned()))
            .expect("the unique UDID resolves");
        assert_eq!(by_udid.identifier, "ID-2");
        let by_ecid =
            select_device(&devices, &DeviceSelector::Ecid(11)).expect("the unique ECID resolves");
        assert_eq!(by_ecid.identifier, "ID-1");
    }

    #[test]
    fn the_candidate_order_is_the_stable_udid_sort() {
        let devices = vec![
            record("ID-2", "UDID-B", "iPhone SE", 22),
            record("ID-1", "UDID-A", "iPhone SE", 11),
        ];
        let err = select_device(&devices, &DeviceSelector::Name("iPhone SE".to_owned()))
            .expect_err("the shared name refuses ambiguous");
        let candidates = if let DeviceError::SelectionAmbiguous { candidates } = &err {
            candidates.clone()
        } else {
            panic!("expected SelectionAmbiguous, got {err:?}");
        };
        assert_eq!(
            candidates[0].udid, "UDID-A",
            "the sort is the stable UDID order"
        );
        assert_eq!(candidates[1].udid, "UDID-B");
    }
}
