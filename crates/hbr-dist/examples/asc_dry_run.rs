//! The HM-81 slice-d demo: the App Store Connect client foundation runs
//! end to end on any host — the signed token, the reads, the dry-run
//! write gate and the recorded-fixture transport. No socket opens (the
//! real HTTPS edge is the T3 lane); the transport seam replays a
//! recorded JSON:API envelope.

use hbr_dist::{
    AscClient, AscMethod, AscRequest, AscResponse, AscTransport, CreateProfileSpec, DistError,
    DistResult, ProfileType, ProfilesQuery, WriteMode, WriteOp, parse_resource_refs,
};
use hbr_model::Secret;

/// The fixed demo clock: 2026-01-01T00:00:00Z.
const DEMO_NOW_UNIX: u64 = 1_767_225_600;

/// A recorded-fixture transport: it never opens a socket, it returns the
/// canned profiles envelope for any request (the T2 canary shape).
struct RecordedProfilesTransport {
    envelope: String,
}

impl AscTransport for RecordedProfilesTransport {
    fn send(&self, _request: &AscRequest) -> DistResult<AscResponse> {
        Ok(AscResponse {
            status: 200,
            body: self.envelope.clone(),
        })
    }
}

fn main() {
    // The demo credential: a raw 32-byte P-256 scalar (production keys
    // arrive as the decoded `.p8` PKCS#8 DER via `AscAuth::from_pkcs8_der`).
    // It rides the HM-79 `Secret` — it zeroizes on drop and never formats.
    let demo_key = Secret::new(vec![0x42; 32]);
    let auth = hbr_dist::AscAuth::from_raw_scalar(
        "HBRDEMOKEY",
        "00000000-0000-0000-0000-000000000000",
        &demo_key,
    )
    .expect("the demo scalar builds the auth");

    // 1. A read: the request is built and signed deterministically for the
    //    fixed clock (A3, the deterministic half).
    let client = AscClient::new(auth);
    let query = ProfilesQuery {
        profile_type: Some(ProfileType::IosAppAdHoc),
        bundle_id: Some("dev.elcoosp.app".to_owned()),
    };
    let request = client
        .list_profiles(DEMO_NOW_UNIX, &query)
        .expect("the read builds");
    println!("read  : {}", request.summary());
    println!("url   : {}", request.url());
    let bearer = request
        .headers()
        .into_iter()
        .find(|(name, _)| *name == "Authorization")
        .map(|(_, value)| value)
        .expect("the request carries the bearer header");
    println!("auth  : {}… ({} bytes)", &bearer[..48], bearer.len());

    // 2. The dry-run write gate (A3, the write half): the default posture
    //    refuses, the preview still shows the exact request.
    let op = WriteOp::CreateProfile(CreateProfileSpec {
        name: "hobereau adhoc 2026-01".to_owned(),
        profile_type: ProfileType::IosAppAdHoc,
        bundle_id_resource_id: "BUNDLE-1".to_owned(),
        certificate_resource_ids: vec!["CERT-1".to_owned()],
        device_resource_ids: vec!["DEVICE-1".to_owned()],
    });
    match client.write(DEMO_NOW_UNIX, &op) {
        Err(error @ DistError::WritesBlocked { .. }) => {
            let diagnostic = error.diagnostic();
            println!(
                "write : refused — {} ({})",
                diagnostic.message(),
                diagnostic.code()
            );
            println!("fix   : {}", diagnostic.remediation());
        }
        outcome => panic!("the dry-run posture must refuse writes: {outcome:?}"),
    }
    let planned = client
        .plan_write(DEMO_NOW_UNIX, &op)
        .expect("the plan builds");
    println!("plan  : {} body={}", planned.summary(), {
        let body = planned.body.as_deref().unwrap_or("");
        body.chars().take(72).collect::<String>()
    });

    // 3. With --allow-writes the emitted request is byte-identical to the
    //    plan; the recorded fixture replays it and parses back.
    let writing_client = AscClient::with_write_mode(
        hbr_dist::AscAuth::from_raw_scalar(
            "HBRDEMOKEY",
            "00000000-0000-0000-0000-000000000000",
            &demo_key,
        )
        .expect("the demo scalar builds the auth"),
        WriteMode::AllowWrites,
    );
    let emitted = writing_client
        .write(DEMO_NOW_UNIX, &op)
        .expect("the write emits with writes allowed");
    assert_eq!(emitted.method, AscMethod::Post);
    assert_eq!(emitted, planned, "the emitted request matches the plan");

    let envelope = serde_json::json!({
        "data": [
            {"id": "PROFILE-A", "type": "profiles",
             "attributes": {"name": "hobereau adhoc", "profileType": "IOS_APP_ADHOC"}},
        ],
    })
    .to_string();
    let transport = RecordedProfilesTransport { envelope };
    let response = transport.send(&planned).expect("the fixture replays");
    let refs = parse_resource_refs(&response.body).expect("the envelope parses");
    println!(
        "canary: {} — {} profile(s): {}",
        response.status,
        refs.len(),
        refs.iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
}
