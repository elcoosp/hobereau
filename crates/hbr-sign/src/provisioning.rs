//! The provisioning-profile matching engine (HM-81 slices b/c): the six
//! rules the plan names — team, bundle-id wildcard, entitlements
//! subset, certificate containment, devices, expiry — every rejected
//! candidate explained with the failing rule and a concrete fix
//! guidance, plus the standalone entitlement absence validator (A2).
//! The clock is a plain `now_unix` argument: no wall clock inside the
//! rules, so the explain output is byte-deterministic.

use std::collections::BTreeMap;

use hbr_resources::{PlistValue, parse_apple_date};

use crate::profile::ProfileDocument;

/// The Apple epoch (2001-01-01T00:00:00Z) in UNIX seconds: the offset
/// between the request's `now_unix` and the plist date values. Mirrors
/// `hbr_resources`' private constant (the value is the format's
/// contract, not a choice).
const APPLE_EPOCH_UNIX: i64 = 978_307_200;

/// The matching rules, in the fixed evaluation order the explain
/// output reports (`team`, `bundle-id`, `entitlements`, `certificate`,
/// `devices`, `expiry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchRule {
    /// The profile's team identifiers must carry the request's team.
    Team,
    /// The profile's `AppID` must match the request's bundle id (exact
    /// or `prefix.*` wildcard with the dot boundary).
    BundleId,
    /// Every requested entitlement must be granted (present and
    /// value-compatible).
    Entitlements,
    /// The signing certificate fingerprint must be among the profile's
    /// embedded certificates.
    Certificate,
    /// A device-bound profile must contain the request's device.
    Devices,
    /// The profile's `ExpirationDate` must cover the request's now.
    Expiry,
}

impl MatchRule {
    /// The stable rule name the explain output and the goldens carry.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::BundleId => "bundle-id",
            Self::Entitlements => "entitlements",
            Self::Certificate => "certificate",
            Self::Devices => "devices",
            Self::Expiry => "expiry",
        }
    }
}

/// One failing rule for one candidate: the rule, what mismatched, and
/// the concrete next step (the A4 fix guidance).
#[derive(Clone, Debug, PartialEq)]
pub struct RuleRefusal {
    /// The failing rule.
    pub rule: MatchRule,
    /// What mismatched (deterministic text, no wall clock).
    pub detail: String,
    /// The concrete remediation step.
    pub fix_guidance: String,
}

/// One candidate's verdict: accepted, or the collected refusals (every
/// failing rule, in evaluation order — not just the first miss).
#[derive(Clone, Debug, PartialEq)]
pub struct CandidateReport {
    /// The candidate's UUID.
    pub uuid: String,
    /// The candidate's name.
    pub name: String,
    /// Whether the candidate passes every rule.
    pub accepted: bool,
    /// The failing rules with their explanations.
    pub refusals: Vec<RuleRefusal>,
}

/// The app-side matching input: what the build wants to sign, the
/// device it targets, the certificate it signs with, and the fixed
/// now (the clock seam).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchRequest {
    /// The bundle identifier the build carries.
    pub bundle_id: String,
    /// The team the build signs under.
    pub team_id: String,
    /// The entitlements the app requests (the Info.plist entitlements
    /// or the manifest's entitlement set).
    pub entitlements: BTreeMap<String, PlistValue>,
    /// The device UDID the build installs to, when known.
    pub device_udid: Option<String>,
    /// The SHA-1 fingerprint of the signing certificate DER (the
    /// codesign identity naming convention), when known.
    pub signing_fingerprint: Option<String>,
    /// The evaluation instant as UNIX seconds (the fixed clock; never a
    /// wall clock inside the rules).
    pub now_unix: u64,
}

/// Matches one profile against the request: the report carries every
/// failing rule in evaluation order. A profile is accepted only when
/// the refusals are empty.
#[must_use]
pub fn match_profile(request: &MatchRequest, profile: &ProfileDocument) -> CandidateReport {
    let refusals: Vec<RuleRefusal> = [
        team_refusal(request, profile),
        bundle_id_refusal(request, profile),
        entitlements_refusal(request, profile),
        certificate_refusal(request, profile),
        devices_refusal(request, profile),
        expiry_refusal(request, profile),
    ]
    .into_iter()
    .flatten()
    .collect();
    let accepted = refusals.is_empty();
    CandidateReport {
        uuid: profile.uuid.clone(),
        name: profile.name.clone(),
        accepted,
        refusals,
    }
}

/// The team rule: the profile must name the request's team.
fn team_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    if profile.team_identifiers.is_empty() {
        return Some(RuleRefusal {
            rule: MatchRule::Team,
            detail: "the profile carries no team identifier".to_owned(),
            fix_guidance: "re-download the profile from the Apple developer portal; the \
                           TeamIdentifier array must carry the signing team"
                .to_owned(),
        });
    }
    if profile
        .team_identifiers
        .iter()
        .any(|team| team == &request.team_id)
    {
        return None;
    }
    Some(RuleRefusal {
        rule: MatchRule::Team,
        detail: format!(
            "the profile teams {:?} do not carry {}",
            profile.team_identifiers, request.team_id
        ),
        fix_guidance: "match the profile against the team it was issued for, or download \
                       the profile from that team's portal page"
            .to_owned(),
    })
}

/// The bundle-id rule: the profile's `AppID` must match the request's
/// bundle id exactly or through the wildcard.
fn bundle_id_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    if bundle_id_matches(
        profile.application_identifier.as_deref(),
        &request.team_id,
        &request.bundle_id,
    ) {
        return None;
    }
    Some(RuleRefusal {
        rule: MatchRule::BundleId,
        detail: format!(
            "the profile AppID {:?} does not match the bundle id {:?}",
            profile.application_identifier, request.bundle_id
        ),
        fix_guidance: "match the bundle id against the profile's AppID exactly, or \
                       download a wildcard profile whose AppID suffix is .* for the \
                       bundle prefix"
            .to_owned(),
    })
}

/// The entitlements rule: every requested key must be granted with a
/// compatible value. The two identity entitlements are excluded:
/// `application-identifier` IS the `AppID` the bundle-id rule matched
/// (concrete bundle id against the wildcard `AppID`) and
/// `team-identifier` is the team the team rule matched — a plain string
/// comparison here would double-refuse the identity keys the wildcard
/// `AppID` legitimately covers.
fn entitlements_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    let mut ungranted = Vec::new();
    for (key, value) in &request.entitlements {
        if matches!(key.as_str(), "application-identifier" | "team-identifier") {
            continue;
        }
        let covered = profile
            .entitlements
            .get(key)
            .is_some_and(|granted| entitlement_covered(granted, value));
        if !covered {
            ungranted.push(key.clone());
        }
    }
    if ungranted.is_empty() {
        return None;
    }
    Some(RuleRefusal {
        rule: MatchRule::Entitlements,
        detail: format!("the profile does not grant {ungranted:?}"),
        fix_guidance: "drop the ungranted entitlements from the app, or download a \
                       profile (or App ID configuration) that grants them"
            .to_owned(),
    })
}

/// The certificate rule: the signing fingerprint must be among the
/// profile's embedded certificates.
fn certificate_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    let Some(fingerprint) = &request.signing_fingerprint else {
        return None;
    };
    if profile
        .certificate_fingerprints
        .iter()
        .any(|carried| carried == fingerprint)
    {
        return None;
    }
    Some(RuleRefusal {
        rule: MatchRule::Certificate,
        detail: format!(
            "the signing certificate {fingerprint} is not among the profile's {} embedded \
             certificate(s)",
            profile.certificate_fingerprints.len()
        ),
        fix_guidance: "sign with a certificate the profile embeds, or re-download the \
                       profile after adding the certificate (or the distribution identity) \
                       to the team"
            .to_owned(),
    })
}

/// The devices rule: a device-bound profile must contain the request's
/// device (an enterprise `ProvisionsAllDevices` profile and a
/// distribution profile with no device list are not device-bound).
fn devices_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    if profile.provisions_all_devices || profile.provisioned_devices.is_empty() {
        return None;
    }
    match &request.device_udid {
        Some(udid) if profile.provisioned_devices.contains(udid) => None,
        Some(udid) => Some(RuleRefusal {
            rule: MatchRule::Devices,
            detail: format!(
                "the device {udid} is not among the profile's {} provisioned device(s)",
                profile.provisioned_devices.len()
            ),
            fix_guidance: "register the device on the team's devices page and re-download \
                           the profile, or install to a provisioned device"
                .to_owned(),
        }),
        None => Some(RuleRefusal {
            rule: MatchRule::Devices,
            detail: format!(
                "the profile is bound to {} provisioned device(s) and the request names no \
                 device",
                profile.provisioned_devices.len()
            ),
            fix_guidance: "name the target device in the request, or use a distribution \
                           profile that is not device-bound"
                .to_owned(),
        }),
    }
}

/// The expiry rule: the profile's `ExpirationDate` must cover the
/// request's fixed now (both are Apple-epoch seconds; the request
/// arrives as UNIX seconds and offsets by the epoch).
fn expiry_refusal(request: &MatchRequest, profile: &ProfileDocument) -> Option<RuleRefusal> {
    let Some(text) = &profile.expiration_date else {
        return None;
    };
    let now_apple = i64::try_from(request.now_unix).unwrap_or(i64::MAX) - APPLE_EPOCH_UNIX;
    // The textual round-trip converts the whole-second instant to f64
    // without a narrowing `as` cast (pedantic) — the same trick
    // `hbr_resources::PlistValue::date_text` uses in the reverse
    // direction; both values are whole seconds well inside f64's exact
    // range.
    let now = format!("{now_apple}")
        .parse::<f64>()
        .unwrap_or(f64::INFINITY);
    match parse_apple_date(text) {
        Some(expires) if expires < now => Some(RuleRefusal {
            rule: MatchRule::Expiry,
            detail: format!("the profile expired at {text}"),
            fix_guidance: "renew the profile in the Apple developer portal and \
                           re-download it; expired profiles never install"
                .to_owned(),
        }),
        Some(_) => None,
        None => Some(RuleRefusal {
            rule: MatchRule::Expiry,
            detail: format!(
                "the profile ExpirationDate {text:?} is outside the canonical date subset"
            ),
            fix_guidance: "re-download the profile; the ExpirationDate must be a canonical \
                           ISO-8601 UTC date"
                .to_owned(),
        }),
    }
}

/// Matches a candidate list in search order: one report per candidate,
/// the order preserved (the search-directory order is the report
/// order, so the explain output is stable).
#[must_use]
pub fn match_profiles(
    request: &MatchRequest,
    profiles: &[ProfileDocument],
) -> Vec<CandidateReport> {
    profiles
        .iter()
        .map(|profile| match_profile(request, profile))
        .collect()
}

/// The A2 entitlement validator: every entitlement the app requests but
/// the profile does not grant, sorted (the `BTreeMap` iteration order).
/// A granted key with an incompatible value also reports (the profile
/// does not grant THAT value).
#[must_use]
pub fn validate_entitlements(
    requested: &BTreeMap<String, PlistValue>,
    profile_entitlements: &BTreeMap<String, PlistValue>,
) -> Vec<String> {
    requested
        .iter()
        .filter(|(key, value)| {
            !profile_entitlements
                .get(*key)
                .is_some_and(|granted| entitlement_covered(granted, value))
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// The `AppID` bundle-id match: `TEAMID.rest` where `rest` equals the
/// bundle id, or `rest` is `prefix.*` matching every bundle id that
/// starts `prefix.` (the dot boundary: `dev.elcoosp.*` does NOT match
/// `dev.elcoospother`), or `rest` is `*` (the team-wide form).
fn bundle_id_matches(application_identifier: Option<&str>, team: &str, bundle_id: &str) -> bool {
    let Some(app_id) = application_identifier else {
        return false;
    };
    let Some(rest) = app_id
        .strip_prefix(team)
        .and_then(|tail| tail.strip_prefix('.'))
    else {
        return false;
    };
    if rest == "*" {
        return true;
    }
    match rest.strip_suffix(".*") {
        Some(prefix) => bundle_id.starts_with(&format!("{prefix}.")),
        None => rest == bundle_id,
    }
}

/// Whether one granted profile value covers one requested value: equal
/// strings, the `*` wildcard string, equal booleans/integers, and
/// array containment (the requested items must all appear; a `*`
/// element grants any item of that kind).
fn entitlement_covered(granted: &PlistValue, requested: &PlistValue) -> bool {
    match (granted, requested) {
        (PlistValue::String(pattern), PlistValue::String(value)) => {
            pattern == "*" || pattern == value
        }
        (PlistValue::Bool(granted), PlistValue::Bool(requested)) => granted == requested,
        (PlistValue::Integer(granted), PlistValue::Integer(requested)) => granted == requested,
        (PlistValue::Array(granted), PlistValue::Array(requested)) => {
            requested.iter().all(|item| {
                granted.iter().any(|carried| {
                    carried == item
                        || matches!(carried, PlistValue::String(wildcard) if wildcard == "*")
                })
            })
        }
        _ => false,
    }
}

/// Renders the explain output as pretty JSON — the machine-readable A1
/// golden form (candidate order preserved, refusals in evaluation
/// order).
///
/// # Panics
///
/// Never for the reports this module produces: the shape is a plain
/// object tree of strings and booleans.
#[must_use]
pub fn explain_json(reports: &[CandidateReport]) -> String {
    let value = serde_json::json!(
        reports
            .iter()
            .map(|report| {
                serde_json::json!({
                    "uuid": report.uuid,
                    "name": report.name,
                    "accepted": report.accepted,
                    "refusals": report
                        .refusals
                        .iter()
                        .map(|refusal| {
                            serde_json::json!({
                                "rule": refusal.rule.name(),
                                "detail": refusal.detail,
                                "fix_guidance": refusal.fix_guidance,
                            })
                        })
                        .collect::<Vec<_>>(),
                })
            })
            .collect::<Vec<_>>()
    );
    serde_json::to_string_pretty(&value).expect("the explain report serializes")
}
