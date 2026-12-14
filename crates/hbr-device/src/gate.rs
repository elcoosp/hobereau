//! The profile-vs-device gate (HM-89 A4): before any backend verb
//! contacts the device, the build's provisioning profile must list the
//! device's UDID in its `ProvisionedDevices`. The parse rides the real
//! `hbr-sign` profile reader (HM-81's seam — no mirror) and the refusal
//! carries the profile's own name and the device UDID, the "matching
//! explanation" the pin demands. The full profile matching (team,
//! bundle identifier, entitlements, expiry) is HM-81's
//! `hbr_sign::provisioning::match_profile` contract at the
//! build-validation layer; this gate is the install-time device check.
//!
//! Plan pin, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A4** "Installing a build signed with a profile not containing
//! > the device UDID fails with the matching explanation before
//! > contacting the device."

use hbr_sign::profile::{ProfileDocument, parse_profile_document};

use crate::error::{DeviceError, DeviceResult};

/// Runs the gate: the profile bytes (the `.mobileprovision` CMS
/// wrapper, the build's `embedded.mobileprovision`) parse through the
/// real reader and must provision `device_udid` — either the UDID
/// rides the profile's `ProvisionedDevices` array or the profile
/// provisions all devices (the wildcard distribution form). The
/// parsed document returns so the caller can reuse the profile's
/// identity without a second parse.
///
/// # Errors
///
/// [`DeviceError::ProfileUnreadable`] when the profile bytes do not
/// parse (the reader's own diagnostics ride the detail);
/// [`DeviceError::ProfileDeviceMismatch`] when the parsed profile does
/// not list the device — the profile's `Name` and the device UDID ride
/// the refusal.
pub fn gate_profile_for_device(
    profile_bytes: &[u8],
    device_udid: &str,
) -> DeviceResult<ProfileDocument> {
    let document =
        parse_profile_document(profile_bytes).map_err(|error| DeviceError::ProfileUnreadable {
            detail: error.to_string(),
        })?;
    let provisions = document.provisions_all_devices
        || document
            .provisioned_devices
            .iter()
            .any(|udid| udid == device_udid);
    if provisions {
        Ok(document)
    } else {
        Err(DeviceError::ProfileDeviceMismatch {
            profile: document.name.clone(),
            device: device_udid.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::gate_profile_for_device;

    /// The recorded profile fixture (hbr-sign's HM-81 corpus): a
    /// development profile provisioning exactly one UDID.
    const PROFILE: &[u8] =
        include_bytes!("../../hbr-sign/tests/fixtures/hm81/profile_development.mobileprovision");

    #[test]
    fn the_gate_passes_the_provisioned_udid_and_refuses_the_rest() {
        let document = gate_profile_for_device(PROFILE, "00001111-002233445566778899AABBCC")
            .expect("the provisioned UDID passes");
        assert_eq!(document.provisioned_devices.len(), 1);
        let err = gate_profile_for_device(PROFILE, "00005555-FFFFFFFF")
            .expect_err("the unlisted UDID refuses");
        let (profile, device) = match &err {
            crate::error::DeviceError::ProfileDeviceMismatch { profile, device } => {
                (profile.clone(), device.clone())
            }
            other => panic!("expected ProfileDeviceMismatch, got {other:?}"),
        };
        assert!(profile.contains("dev.elcoosp.hello"));
        assert_eq!(device, "00005555-FFFFFFFF");
    }
}
