//! The export flow (HM-83 slice c): one supported [`ExportMethod`] plus
//! the parsed [`ExportOptions`] select the export's provisioning profile
//! and certificate type through the real HM-81 matcher
//! (`hbr_sign::provisioning`) — or fail carrying the profile-matching
//! explanation. The class table below is the T2 lane: the recorded
//! `xcodebuild` oracle fixtures decide the residual store/developer-id
//! ambiguity on the macOS T3 lane (reported in Drift).
//!
//! Plan pin, quoted verbatim from `milestones/HM-83.md`:
//!
//! > **A2** "Export with each supported method selects the matching
//! > profile and certificate type or fails with the profile-matching
//! > explanation."

use std::collections::BTreeMap;

use hbr_resources::PlistValue;
use hbr_sign::provisioning::{CandidateReport, MatchRequest, match_profile};

use crate::error::{DistError, DistResult};
use crate::export_options::{ExportMethod, ExportOptions};

/// The profile class an export method accepts (the T2 classification:
/// the class is read off the profile document — `get-task-allow`, the
/// device list, `ProvisionsAllDevices`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileClass {
    /// A development profile (`get-task-allow` true) — the debugging flow.
    Development,
    /// An ad-hoc distribution profile (device-bound) — the release-testing
    /// flow.
    AdHoc,
    /// An enterprise in-house profile (`ProvisionsAllDevices`) — the
    /// enterprise flow.
    Enterprise,
    /// A device-less distribution profile — the App Store Connect and
    /// Developer ID flows (the certificate type distinguishes them).
    Distribution,
}

impl ProfileClass {
    /// The stable class name the explanations and the plans carry.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::AdHoc => "ad-hoc",
            Self::Enterprise => "enterprise",
            Self::Distribution => "distribution",
        }
    }
}

/// Classifies a profile document (the class the matcher matches against):
/// `get-task-allow` wins (development), then `ProvisionsAllDevices`
/// (enterprise), then a non-empty device list (ad-hoc), else the
/// device-less distribution class.
#[must_use]
pub fn profile_class(profile: &hbr_sign::ProfileDocument) -> ProfileClass {
    let get_task_allow = matches!(
        profile.entitlements.get("get-task-allow"),
        Some(PlistValue::Bool(true))
    );
    if get_task_allow {
        ProfileClass::Development
    } else if profile.provisions_all_devices {
        ProfileClass::Enterprise
    } else if !profile.provisioned_devices.is_empty() {
        ProfileClass::AdHoc
    } else {
        ProfileClass::Distribution
    }
}

impl ExportMethod {
    /// The profile classes the method accepts, in the fixed preference
    /// order the selection reports (the first class that yields a
    /// passing candidate wins).
    #[must_use]
    pub fn accepted_classes(self) -> &'static [ProfileClass] {
        match self {
            Self::ReleaseTesting => &[ProfileClass::AdHoc],
            Self::Debugging => &[ProfileClass::Development],
            Self::Enterprise => &[ProfileClass::Enterprise],
            // The two store lanes take the same device-less class; the
            // certificate type is what distinguishes them.
            Self::AppStoreConnect | Self::DeveloperId => &[ProfileClass::Distribution],
        }
    }

    /// The certificate type the method exports with (the documented
    /// distribution identities; an explicit `signingCertificate` key
    /// overrides).
    #[must_use]
    pub fn certificate_type(self) -> &'static str {
        match self {
            Self::AppStoreConnect | Self::ReleaseTesting => "Apple Distribution",
            Self::Debugging => "Apple Development",
            Self::Enterprise => "iPhone Distribution",
            Self::DeveloperId => "Developer ID Application",
        }
    }
}

/// The app-side export input: what is being exported, under which team,
/// with which signing material — the fields the HM-81 [`MatchRequest`]
/// needs, plus the fixed clock (C.3: never a wall clock).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRequest {
    /// The bundle identifier the exported app carries.
    pub bundle_id: String,
    /// The team the export signs under (an explicit `teamID` option
    /// overrides this at match time).
    pub team_id: String,
    /// The entitlements the app requests (the HM-81 entitlements rule
    /// checks every one against the profile's grants).
    pub entitlements: BTreeMap<String, PlistValue>,
    /// The SHA-1 fingerprint of the signing certificate DER, when known
    /// (the HM-81 certificate rule).
    pub signing_fingerprint: Option<String>,
    /// The device UDID the export installs to, when known (the HM-81
    /// devices rule).
    pub device_udid: Option<String>,
    /// The evaluation instant as UNIX seconds (the fixed clock).
    pub now_unix: u64,
}

/// The selected export: the method, the matched profile and the
/// certificate/signing posture the IPA export carries.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPlan {
    /// The export method.
    pub method: ExportMethod,
    /// The class the matched profile was selected from.
    pub profile_class: ProfileClass,
    /// The profile's UUID (the search-directory identity).
    pub profile_uuid: String,
    /// The profile's name.
    pub profile_name: String,
    /// The certificate type the export signs with (the method's default
    /// or the explicit `signingCertificate` option).
    pub certificate_type: String,
    /// The signing style (`manual`/`automatic`: the explicit option or
    /// the method's implied default).
    pub signing_style: String,
    /// Whether symbols upload (the `uploadSymbols` option; the documented
    /// default is true).
    pub upload_symbols: bool,
}

/// Plans the export: selects the class-matching profile through the real
/// HM-81 matcher. The `provisioningProfiles` map pins the profile by
/// name for the request's bundle id when present; the candidates run in
/// their given (search) order and the first accepted one wins. Every
/// failure carries the matcher's explanation — the per-candidate
/// refusals with rule, detail and fix guidance (A2).
///
/// # Errors
///
/// [`DistError::NoMatchingProfile`] when the map names an absent
/// profile, no candidate has the method's class, or no class-matching
/// candidate passes the matcher.
pub fn plan_export(
    method: ExportMethod,
    options: &ExportOptions,
    request: &ExportRequest,
    profiles: &[hbr_sign::ProfileDocument],
) -> DistResult<ExportPlan> {
    // The map pins the profile by name for this bundle id; an entry
    // naming an absent profile refuses with the naming detail.
    let pinned = options
        .provisioning_profiles
        .iter()
        .find(|(bundle_id, _)| bundle_id == &request.bundle_id)
        .map(|(_, name)| name);
    let candidates: Vec<&hbr_sign::ProfileDocument> = match pinned {
        Some(name) => {
            let named: Vec<&hbr_sign::ProfileDocument> = profiles
                .iter()
                .filter(|profile| &profile.name == name)
                .collect();
            if named.is_empty() {
                return Err(DistError::NoMatchingProfile {
                    explanation: format!(
                        "the provisioningProfiles map pins {pinned:?} for {id:?} but no \
                         candidate profile carries that name",
                        id = request.bundle_id
                    ),
                });
            }
            named
        }
        None => profiles.iter().collect(),
    };

    // The class filter narrows to the method's profile classes; the
    // explanation reports the candidates the matcher saw, so a class
    // miss still carries the profile-matching explanation.
    let class_matched: Vec<&hbr_sign::ProfileDocument> = candidates
        .iter()
        .copied()
        .filter(|profile| method.accepted_classes().contains(&profile_class(profile)))
        .collect();
    if class_matched.is_empty() {
        let classes = method
            .accepted_classes()
            .iter()
            .map(|class| class.name())
            .collect::<Vec<_>>()
            .join(", ");
        let saw = candidates
            .iter()
            .map(|profile| profile_class(profile).name())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(DistError::NoMatchingProfile {
            explanation: format!(
                "the {method_text} export needs a {classes} profile and the candidates \
                 are {saw}",
                method_text = method.as_str()
            ),
        });
    }

    // The real HM-81 matcher decides: the team (the explicit teamID
    // option overrides), the bundle-id wildcard, the entitlements
    // subset, the certificate containment, the devices, the expiry —
    // the first accepted candidate in search order wins.
    let match_request = MatchRequest {
        bundle_id: request.bundle_id.clone(),
        team_id: options
            .team_id
            .clone()
            .unwrap_or_else(|| request.team_id.clone()),
        entitlements: request.entitlements.clone(),
        device_udid: request.device_udid.clone(),
        signing_fingerprint: request.signing_fingerprint.clone(),
        now_unix: request.now_unix,
    };
    let reports: Vec<CandidateReport> = class_matched
        .iter()
        .map(|profile| match_profile(&match_request, profile))
        .collect();
    let accepted = reports
        .iter()
        .zip(&class_matched)
        .find(|(report, _)| report.accepted);
    let Some((report, profile)) = accepted else {
        return Err(DistError::NoMatchingProfile {
            explanation: hbr_sign::explain_json(&reports),
        });
    };

    Ok(ExportPlan {
        method,
        profile_class: profile_class(profile),
        profile_uuid: report.uuid.clone(),
        profile_name: report.name.clone(),
        certificate_type: options
            .signing_certificate
            .clone()
            .unwrap_or_else(|| method.certificate_type().to_owned()),
        signing_style: options
            .signing_style
            .clone()
            .unwrap_or_else(|| method.implied_signing_style().to_owned()),
        upload_symbols: options.upload_symbols.unwrap_or(true),
    })
}

#[cfg(test)]
mod tests {
    use super::{ExportRequest, ProfileClass, plan_export, profile_class};
    use crate::export_options::{ExportMethod, ExportOptions};
    use hbr_sign::{ProfileDocument, parse_profile_document};

    /// A minimal development profile document (the class reader is what
    /// the unit test pins; the full flow rides the pin suite).
    fn development_profile() -> ProfileDocument {
        let bytes = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>Name</key><string>Dev</string>
<key>UUID</key><string>uuid-dev</string>
<key>Entitlements</key><dict>
<key>get-task-allow</key><true/>
</dict>
</dict></plist>"#;
        parse_profile_document(bytes).expect("the profile parses")
    }

    #[test]
    fn the_class_reader_ranks_get_task_allow_over_the_other_signals() {
        let profile = development_profile();
        assert_eq!(
            profile_class(&profile),
            ProfileClass::Development,
            "get-task-allow wins over every other signal"
        );
    }

    #[test]
    fn an_empty_candidate_set_refuses_naming_the_needed_class() {
        let request = ExportRequest {
            bundle_id: "dev.elcoosp.myapp".to_owned(),
            team_id: "TEAM8Q3K9P".to_owned(),
            entitlements: std::collections::BTreeMap::new(),
            signing_fingerprint: None,
            device_udid: None,
            now_unix: 1_767_225_600,
        };
        let error = plan_export(
            ExportMethod::Enterprise,
            &ExportOptions::default(),
            &request,
            &[],
        )
        .expect_err("an empty candidate set refuses");
        assert!(
            error.to_string().contains("enterprise"),
            "the refusal names the needed class: {error}"
        );
    }
}
