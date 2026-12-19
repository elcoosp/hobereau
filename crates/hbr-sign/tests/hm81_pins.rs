//! The HM-81 pin suite: provisioning profiles and the App Store Connect
//! client foundation. Slice a (the profile container codec) lands first;
//! slices b/c (matching explanations, entitlement validation) and d (the
//! ASC client in `hbr-dist`) grow this suite.

use std::collections::BTreeMap;

use hbr_resources::PlistValue;
use hbr_sign::{
    CodeSignIdentity, MatchRequest, decode_der_entitlements, match_profiles,
    parse_profile_document, seal_profile_document, verify_profile_cms,
};

/// The PKCS#12 fixture password (a throwaway test identity, never a
/// secret; the fixture README records the producer and the password).
const FIXTURE_PASSWORD: &str = "hbr-test-pass";

/// Loads the openssl-produced PKCS#12 fixture (the HM-80 recorded
/// identity: the test CA chain, leaf first).
fn fixture_pkcs12() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/identity.p12"
    ))
    .expect("the openssl-produced PKCS#12 fixture is present")
}

/// Reads one of the generated XML profile fixtures (the T2 lane: the
/// spec-conformant plist carrying the recorded test-CA chain; the real
/// Apple recordings stay the macOS T3 lane).
fn fixture_profile(name: &str) -> Vec<u8> {
    let path = format!(
        "{env}/tests/fixtures/hm81/{name}",
        env = env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).expect("the HM-81 profile fixture is present")
}

/// **Slice a** (the container codec — the substrate the A1 explain
/// golden and the A4 expiry/cert rules read): the signed profile
/// container parses and its CMS wrapper verifies against the embedded
/// chain — signature valid, the messageDigest covering the extracted
/// plist content, the chain verified, the leaf fingerprint the codesign
/// naming convention.
///
/// Pin, quoted verbatim (the pin this substrate feeds):
/// > **A4** "Expired or certificate-mismatched profiles are rejected with
/// > fix guidance."
#[test]
fn slice_a_t2_signed_profile_container_parses_and_verifies() {
    let xml = fixture_profile_text("profile_development.mobileprovision");
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let sealed =
        seal_profile_document(&identity, &xml, 1_767_225_600).expect("the profile document seals");
    let document = parse_profile_document(&sealed).expect("the sealed container parses");
    assert_eq!(
        document.name,
        "iOS Team Provisioning Profile: dev.elcoosp.hello"
    );
    assert_eq!(document.uuid, "9d3f4a2b-7c1e-4a5b-8f2d-6e0c9a1b2d3f");
    assert_eq!(document.team_identifiers, vec!["TEAM8Q3K9P".to_owned()]);
    assert_eq!(
        document.application_identifier.as_deref(),
        Some("TEAM8Q3K9P.dev.elcoosp.hello")
    );
    assert_eq!(document.platforms, vec!["iOS".to_owned()]);
    assert_eq!(
        document.expiration_date.as_deref(),
        Some("2027-01-15T09:30:00Z")
    );
    assert_eq!(
        document.provisioned_devices,
        vec!["00001111-002233445566778899AABBCC".to_owned()]
    );
    assert!(!document.provisions_all_devices);
    // The entitlements ride through as the plist tree (slice c validates
    // them; the DER agreement is the HM-80 codec's job).
    let entitlements = &document.entitlements;
    assert_eq!(entitlements.len(), 3);
    assert_eq!(
        entitlements.get("application-identifier"),
        Some(&PlistValue::String(
            "TEAM8Q3K9P.dev.elcoosp.hello".to_owned()
        ))
    );
    assert_eq!(
        entitlements.get("get-task-allow"),
        Some(&PlistValue::Bool(true))
    );
    // The wrapper verifies: signature, digest coverage, chain.
    let verification = verify_profile_cms(&sealed).expect("the CMS verifies");
    assert!(verification.signature_valid, "the CMS signature is valid");
    assert!(
        verification.directory_hash_matched,
        "the digest covers the plist"
    );
    assert!(verification.chain_verified, "the embedded chain resolves");
    // The leaf fingerprint: the codesign identity naming convention
    // (SHA-1 over the DER leaf), surfaced for the cert-containment rule.
    assert!(
        document
            .certificate_fingerprints
            .iter()
            .any(|fingerprint| Some(fingerprint) == verification.signer_fingerprint.as_ref()),
        "the signer fingerprint appears among the profile certificates"
    );
}

/// **Slice a**: the raw unsigned XML form (a `.mobileprovision` written
/// without the CMS wrapper) parses to the same document shape — the
/// search-directory lane and the recorded Apple form share one codec.
#[test]
fn slice_a_t2_unsigned_xml_profile_parses_to_the_same_document() {
    let document = parse_profile_document(&fixture_profile(
        "profile_wildcard_distribution.mobileprovision",
    ))
    .expect("the unsigned profile parses");
    assert_eq!(document.name, "Wildcard Distribution: dev.elcoosp.*");
    assert_eq!(document.uuid, "2b7e1c4a-5d9f-4b3a-a1c8-7e2f0d9b3c4a");
    assert_eq!(
        document.application_identifier.as_deref(),
        Some("TEAM8Q3K9P.dev.elcoosp.*")
    );
    assert_eq!(document.provisioned_devices, Vec::<String>::new());
    assert!(!document.provisions_all_devices);
    assert_eq!(document.certificate_fingerprints.len(), 2);
    // The entitlements map derives the DER agreement input (HM-80 A2's
    // codec consumes the same tree).
    let der_value = profile_der_value(&document.entitlements);
    let der_bytes = hbr_sign::encode_der_entitlements(&der_value);
    let decoded = decode_der_entitlements(&der_bytes).expect("the DER form decodes");
    assert_eq!(
        decoded,
        hbr_sign::DerPlistValue::Dictionary(vec![
            (
                "application-identifier".to_owned(),
                hbr_sign::DerPlistValue::String("TEAM8Q3K9P.dev.elcoosp.*".to_owned())
            ),
            (
                "get-task-allow".to_owned(),
                hbr_sign::DerPlistValue::Bool(false)
            ),
        ]),
        "the XML entitlements map into the DER subset"
    );
}

/// **Slice a** (typed refusal): bytes that are neither CMS nor plist
/// refuse `HBR-1414` — the container is unreadable.
#[test]
fn slice_a_t2_an_unreadable_container_refuses_typed() {
    let error =
        parse_profile_document(b"not a profile at all").expect_err("the garbage container refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1414");
}

/// **Slice a** (typed refusal): a CMS container whose payload plist
/// lacks the required keys (`Name`, `UUID`) refuses `HBR-1416` — the
/// payload is structurally not a provisioning profile.
#[test]
fn slice_a_t2_a_payload_without_required_keys_refuses_typed() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let minimal = "<plist version=\"1.0\"><dict><key>Name</key><string>x</string></dict></plist>";
    let sealed =
        seal_profile_document(&identity, minimal, 1_767_225_600).expect("the payload seals");
    let error = parse_profile_document(&sealed).expect_err("the payload refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1416");
    // And a raw XML form refuses the same way.
    let raw_error =
        parse_profile_document(minimal.as_bytes()).expect_err("the raw payload refuses");
    assert_eq!(raw_error.diagnostic().code().to_string(), "HBR-1416");
}

/// **Slice a** (typed refusal): a CMS container whose signature does not
/// verify refuses `HBR-1415` — the wrapper is invalid, the profile
/// cannot be trusted.
#[test]
fn slice_a_t2_a_broken_cms_wrapper_refuses_typed() {
    let xml = fixture_profile_text("profile_development.mobileprovision");
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let mut sealed =
        seal_profile_document(&identity, &xml, 1_767_225_600).expect("the profile document seals");
    // Flip a byte deep in the signature value.
    let last = sealed.len() - 4;
    sealed[last] ^= 0xFF;
    let error = verify_profile_cms(&sealed).expect_err("the wrapper refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1415");
}

/// Reads one of the generated XML profile fixtures as text (the seal
/// side needs the exact bytes).
fn fixture_profile_text(name: &str) -> String {
    String::from_utf8(fixture_profile(name)).expect("the fixture is UTF-8")
}

/// Maps the profile's entitlements tree into the HM-80 DER subset (the
/// same mapping the A2 agreement golden rides).
fn profile_der_value(entitlements: &BTreeMap<String, PlistValue>) -> hbr_sign::DerPlistValue {
    // The DER dict is a sorted `Vec<(String, …)>`; the BTreeMap iteration
    // order IS the sorted order.
    let mut entries = Vec::new();
    for (key, value) in entitlements {
        let mapped = match value {
            PlistValue::String(text) => hbr_sign::DerPlistValue::String(text.clone()),
            PlistValue::Bool(flag) => hbr_sign::DerPlistValue::Bool(*flag),
            PlistValue::Array(items) => {
                let mut mapped_items = Vec::new();
                for item in items {
                    if let PlistValue::String(text) = item {
                        mapped_items.push(hbr_sign::DerPlistValue::String(text.clone()));
                    }
                }
                hbr_sign::DerPlistValue::Array(mapped_items)
            }
            _ => continue,
        };
        entries.push((key.clone(), mapped));
    }
    hbr_sign::DerPlistValue::Dictionary(entries)
}

/// The fixed "now" of the matching goldens: 2026-01-01T00:00:00Z. The
/// clock seam is a plain u64 argument — no wall clock inside the rules
/// (the workspace rule: never wall-clock anything keyed or cached).
const MATCH_NOW_UNIX: u64 = 1_767_225_600;

/// The provisioned device the request targets (the fixture profile's
/// device list carries it).
const MATCH_DEVICE: &str = "00001111-002233445566778899AABBCC";

/// Builds the matching request over the development fixture: exact
/// bundle id, the recorded team, the development entitlement set, the
/// provisioned device and the identity's leaf fingerprint (the
/// certificate-containment input).
fn match_request(identity: &CodeSignIdentity) -> MatchRequest {
    MatchRequest {
        bundle_id: "dev.elcoosp.hello".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::from([
            (
                "application-identifier".to_owned(),
                PlistValue::String("TEAM8Q3K9P.dev.elcoosp.hello".to_owned()),
            ),
            ("get-task-allow".to_owned(), PlistValue::Bool(true)),
        ]),
        device_udid: Some(MATCH_DEVICE.to_owned()),
        signing_fingerprint: Some(identity.leaf_fingerprint_sha1()),
        now_unix: MATCH_NOW_UNIX,
    }
}

/// **A1** (T2): the matcher explains every rejected candidate profile
/// with the failing rule — the golden `explain` output over the four
/// fixtures: the exact dev profile accepts, the wildcard accepts, the
/// other-team profile refuses the team rule, the expired profile
/// refuses the expiry rule. Regenerate with `HBR_UPDATE_GOLDENS=1`.
///
/// Pin, quoted verbatim:
/// > **A1** "Profile matching explains every rejected candidate profile
/// > with the failing rule (golden explain output)."
#[test]
fn a1_t2_match_explains_every_rejected_candidate_with_the_failing_rule() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let profiles = [
        "profile_development.mobileprovision",
        "profile_wildcard_distribution.mobileprovision",
        "profile_other_team.mobileprovision",
        "profile_expired.mobileprovision",
    ]
    .iter()
    .map(|name| parse_profile_document(&fixture_profile(name)).expect("the fixture parses"))
    .collect::<Vec<_>>();
    let reports = match_profiles(&match_request(&identity), &profiles);
    assert_eq!(reports.len(), 4, "one report per candidate, in order");
    assert!(reports[0].accepted, "the dev profile accepts");
    // The rejections: exactly the failing rule, with the fix guidance.
    // The development request asks get-task-allow, which the
    // distribution wildcard does not grant — the refusal names it.
    assert!(!reports[1].accepted);
    assert_eq!(
        reports[1]
            .refusals
            .iter()
            .map(|refusal| refusal.rule.name())
            .collect::<Vec<_>>(),
        vec!["entitlements"],
        "the distribution wildcard refuses the development entitlement"
    );
    assert!(!reports[2].accepted);
    assert_eq!(
        reports[2]
            .refusals
            .iter()
            .map(|refusal| refusal.rule.name())
            .collect::<Vec<_>>(),
        vec!["team", "bundle-id"],
        "the other-team profile refuses the team rule AND the bundle-id rule (its AppID \
         carries the other team)"
    );
    assert!(!reports[3].accepted);
    assert_eq!(
        reports[3]
            .refusals
            .iter()
            .map(|refusal| refusal.rule.name())
            .collect::<Vec<_>>(),
        vec!["expiry"],
        "the expired profile refuses the expiry rule (the certificates still match)"
    );
    let explain = hbr_sign::explain_json(&reports);
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm81_match_explain.json"
    );
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &explain).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the explain golden is present");
    assert_eq!(explain, golden, "the explain output matches the golden");
}

/// **A1** (T2, the wildcard boundary): `dev.elcoosp.*` does NOT match
/// `dev.elcoospother` — the wildcard suffix needs the dot (Apple's
/// documented `AppID` semantics), and `TEAMID.*` matches any bundle id of
/// the team.
#[test]
fn a1_t2_the_wildcard_suffix_needs_the_dot_boundary() {
    let wildcard = parse_profile_document(&fixture_profile(
        "profile_wildcard_distribution.mobileprovision",
    ))
    .expect("the fixture parses");
    let request = MatchRequest {
        bundle_id: "dev.elcoospother".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::from([(
            "application-identifier".to_owned(),
            PlistValue::String("TEAM8Q3K9P.dev.elcoospother".to_owned()),
        )]),
        device_udid: None,
        signing_fingerprint: None,
        now_unix: MATCH_NOW_UNIX,
    };
    let report = hbr_sign::match_profile(&request, &wildcard);
    assert!(
        report
            .refusals
            .iter()
            .any(|refusal| refusal.rule.name() == "bundle-id"),
        "the dotless sibling refuses the bundle-id rule"
    );
    let any_bundle_request = MatchRequest {
        bundle_id: "anything.else".to_owned(),
        ..star_request(&wildcard)
    };
    let star_report = hbr_sign::match_profile(&any_bundle_request, &star_profile());
    assert!(star_report.accepted, "TEAMID.* matches any bundle id");
    // The distribution wildcard accepts a matching distribution request:
    // concrete bundle id under the wildcard, no development
    // entitlement, no device.
    let dist_request = MatchRequest {
        bundle_id: "dev.elcoosp.hello".to_owned(),
        ..star_request(&wildcard)
    };
    let dist_report = hbr_sign::match_profile(&dist_request, &wildcard);
    assert!(
        dist_report.accepted,
        "the wildcard accepts the dist request"
    );
}
/// **A4** (T2): the expired profile is rejected with fix guidance, and
/// the certificate-mismatched request (an unknown signing fingerprint)
/// is rejected with fix guidance — both refusals name the rule and the
/// concrete next step.
///
/// Pin, quoted verbatim:
/// > **A4** "Expired or certificate-mismatched profiles are rejected
/// > with fix guidance."
#[test]
fn a4_t2_expired_and_certificate_mismatched_profiles_reject_with_fix_guidance() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let expired = parse_profile_document(&fixture_profile("profile_expired.mobileprovision"))
        .expect("the fixture parses");
    // The request NOW sits after the expired profile's ExpirationDate.
    let request = MatchRequest {
        bundle_id: "dev.elcoosp.hello".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::from([(
            "application-identifier".to_owned(),
            PlistValue::String("TEAM8Q3K9P.dev.elcoosp.hello".to_owned()),
        )]),
        device_udid: Some(MATCH_DEVICE.to_owned()),
        signing_fingerprint: Some(identity.leaf_fingerprint_sha1()),
        now_unix: 1_867_225_600, // 2029-01-08: past the 2025 expiry
    };
    let report = hbr_sign::match_profile(&request, &expired);
    assert!(!report.accepted, "the expired profile rejects");
    let expiry = report
        .refusals
        .iter()
        .find(|refusal| refusal.rule.name() == "expiry")
        .expect("the expiry rule refuses");
    assert!(
        expiry.fix_guidance.contains("re-download"),
        "the guidance names the concrete step: {}",
        expiry.fix_guidance
    );
    // The certificate mismatch: a valid profile, an unknown signer.
    let dev = parse_profile_document(&fixture_profile("profile_development.mobileprovision"))
        .expect("the fixture parses");
    let mismatched = MatchRequest {
        bundle_id: "dev.elcoosp.hello".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::from([(
            "application-identifier".to_owned(),
            PlistValue::String("TEAM8Q3K9P.dev.elcoosp.hello".to_owned()),
        )]),
        device_udid: Some(MATCH_DEVICE.to_owned()),
        signing_fingerprint: Some("0000000000000000000000000000000000000000".to_owned()),
        now_unix: MATCH_NOW_UNIX,
    };
    let mismatch_report = hbr_sign::match_profile(&mismatched, &dev);
    assert!(!mismatch_report.accepted, "the mismatch rejects");
    let certificate = mismatch_report
        .refusals
        .iter()
        .find(|refusal| refusal.rule.name() == "certificate")
        .expect("the certificate rule refuses");
    assert!(
        certificate.fix_guidance.contains("certificate"),
        "the guidance names the certificate step: {}",
        certificate.fix_guidance
    );
}

/// **A2** (T2): the entitlement validator reports ALL entitlements
/// requested by the app but absent from the profile — the full absence
/// list, not the first miss (the fixture request carries three keys,
/// two of them ungranted).
///
/// Pin, quoted verbatim:
/// > **A2** "Entitlement validation reports all entitlements requested
/// > by the app but absent from the profile."
#[test]
fn a2_t2_entitlement_validation_reports_all_absent_entitlements() {
    let dev = parse_profile_document(&fixture_profile("profile_development.mobileprovision"))
        .expect("the fixture parses");
    let requested = BTreeMap::from([
        (
            "application-identifier".to_owned(),
            PlistValue::String("TEAM8Q3K9P.dev.elcoosp.hello".to_owned()),
        ),
        ("get-task-allow".to_owned(), PlistValue::Bool(true)),
        (
            "com.apple.developer.something".to_owned(),
            PlistValue::String("granted-value".to_owned()),
        ),
        (
            "com.apple.developer.other".to_owned(),
            PlistValue::Bool(false),
        ),
    ]);
    let absent = hbr_sign::validate_entitlements(&requested, &dev.entitlements);
    assert_eq!(
        absent,
        vec![
            "com.apple.developer.other".to_owned(),
            "com.apple.developer.something".to_owned(),
        ],
        "both absent keys report, sorted; the granted keys stay silent"
    );
}

/// A shared wildcard request body (the `..`-update base).
fn star_request(_profile: &hbr_sign::ProfileDocument) -> MatchRequest {
    MatchRequest {
        bundle_id: String::new(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::new(),
        device_udid: None,
        signing_fingerprint: None,
        now_unix: MATCH_NOW_UNIX,
    }
}

/// A `TEAMID.*` profile built in memory (the wildcard-for-everything
/// shape App Store Connect issues as "iOS Team Provisioning Profile").
fn star_profile() -> hbr_sign::ProfileDocument {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>Name</key><string>Team Wildcard</string>
  <key>UUID</key><string>c0ffee00-1234-4567-89ab-cdef00000001</string>
  <key>TeamIdentifier</key><array><string>TEAM8Q3K9P</string></array>
  <key>ApplicationIdentifierPrefix</key><array><string>TEAM8Q3K9P</string></array>
  <key>Entitlements</key><dict>
    <key>application-identifier</key><string>TEAM8Q3K9P.*</string>
  </dict>
  <key>ExpirationDate</key><date>2036-01-01T00:00:00Z</date>
</dict>
</plist>
"#;
    parse_profile_document(xml.as_bytes()).expect("the in-memory profile parses")
}
