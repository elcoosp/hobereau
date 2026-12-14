//! The HM-81 runnable demo: load the fixture profiles, match them
//! against a request and print the explain output (A1's golden shape).
//! Uses fakes on Linux — the fixtures carry the recorded test-CA chain;
//! no Apple service is contacted.

use std::collections::BTreeMap;

use hbr_resources::PlistValue;
use hbr_sign::{MatchRequest, explain_json, match_profiles, parse_profile_document};

fn main() {
    // The search-directory lane: the fixture profiles stand in for
    // ~/Library/MobileDevice/Provisioning Profiles (the real dirs are
    // macOS; the codec is host-free).
    let names = [
        "profile_development.mobileprovision",
        "profile_wildcard_distribution.mobileprovision",
        "profile_other_team.mobileprovision",
        "profile_expired.mobileprovision",
    ];
    let profiles = names
        .iter()
        .map(|name| {
            let path = format!("{}/tests/fixtures/hm81/{name}", env!("CARGO_MANIFEST_DIR"));
            let bytes = std::fs::read(&path).expect("the fixture profile is present");
            parse_profile_document(&bytes).expect("the fixture parses")
        })
        .collect::<Vec<_>>();
    for profile in &profiles {
        println!(
            "profile {}: team(s) {:?}, app id {}",
            profile.uuid,
            profile.team_identifiers,
            profile
                .application_identifier
                .as_deref()
                .unwrap_or("(none)")
        );
    }

    // The request: a distribution-style build of the demo app (the
    // fixed clock keeps the explain output reproducible; the rules
    // never read a wall clock).
    let request = MatchRequest {
        bundle_id: "dev.elcoosp.hello".to_owned(),
        team_id: "TEAM8Q3K9P".to_owned(),
        entitlements: BTreeMap::from([(
            "application-identifier".to_owned(),
            PlistValue::String("TEAM8Q3K9P.dev.elcoosp.hello".to_owned()),
        )]),
        device_udid: None,
        signing_fingerprint: Some(profiles[0].certificate_fingerprints[0].clone()),
        now_unix: 1_767_225_600, // 2026-01-01T00:00:00Z
    };
    let reports = match_profiles(&request, &profiles);
    println!("\nexplain output (A1 golden shape):");
    println!("{}", explain_json(&reports));
    let accepted = reports
        .iter()
        .filter(|report| report.accepted)
        .map(|report| report.uuid.clone())
        .collect::<Vec<_>>();
    println!("\naccepted: {accepted:?}");
}
