//! The HM-81 slice-d pin suite (`hbr-dist`, the App Store Connect client
//! foundation). The A3 pin rides the real interfaces: the token is signed
//! with the real P-256 key and verified against its own public key, the
//! requests are byte-compared, the write gate refuses through the real
//! client posture, and the recorded fixture replays through the real
//! [`AscTransport`] seam (the canary).

use hbr_dist::{
    ASC_AUDIENCE, AscAuth, AscClient, AscMethod, AscRequest, AscTransport, CreateProfileSpec,
    DeleteProfileSpec, DistError, ProfileType, ProfilesQuery, TOKEN_LIFETIME_SECONDS, WriteMode,
    WriteOp, parse_resource_refs,
};
use hbr_model::Secret;
// The ES256 verification rides the `Verifier` trait method.
use p256::ecdsa::signature::Verifier;

/// The fixed "now" of the ASC pins: 2026-01-01T00:00:00Z (the same fixed
/// clock the hbr-sign matching goldens ride).
const PIN_NOW_UNIX: u64 = 1_767_225_600;

/// The fixed demo key material: 32 bytes of 0x42, a valid P-256 scalar.
/// The bytes never print (the auth debug shape hides them, HM-79 A5).
fn demo_auth() -> AscAuth {
    let demo_key = Secret::new(vec![0x42; 32]);
    AscAuth::from_raw_scalar(
        "HBRDEMOKEY",
        "00000000-0000-0000-0000-000000000000",
        &demo_key,
    )
    .expect("the fixed scalar builds the auth")
}

/// **A3** "ASC requests are built and signed deterministically given a
/// fixed clock; write operations require --allow-writes and are dry-run
/// by default." (T2, the deterministic half): building the same read
/// twice at the fixed clock yields byte-identical URL, headers and body;
/// a different clock changes only the token claims, not the query.
#[test]
fn a3_t2_asc_requests_are_built_and_signed_deterministically_given_a_fixed_clock() {
    let client = AscClient::new(demo_auth());
    let query = ProfilesQuery {
        profile_type: Some(ProfileType::IosAppAdHoc),
        bundle_id: Some("dev.elcoosp.app".to_owned()),
    };
    let first = client
        .list_profiles(PIN_NOW_UNIX, &query)
        .expect("the read builds");
    let second = client
        .list_profiles(PIN_NOW_UNIX, &query)
        .expect("the read builds");
    assert_eq!(first, second, "same inputs, same request bytes");
    // The query keys ride the ecosystem-standard raw form
    // (`filter[profileType]=…`, what fastlane and the recorded fixtures
    // send); the values are percent-encoded by the builder.
    assert_eq!(
        first.url(),
        "https://api.appstoreconnect.com/v1/profiles?filter[profileType]=IOS_APP_ADHOC&filter[bundleId]=dev.elcoosp.app"
    );
    assert_eq!(first.method, AscMethod::Get);
    assert_eq!(first.body, None);

    let later = client
        .list_profiles(PIN_NOW_UNIX + 600, &query)
        .expect("the read builds");
    assert_eq!(first.path, later.path);
    assert_eq!(first.query, later.query);
    assert_ne!(
        first.bearer_jwt, later.bearer_jwt,
        "the token moves with the clock"
    );
    assert_ne!(first, later);
}

/// **A3** (T2, the signed half): the bearer token is a three-part JWS
/// whose header names `alg ES256`, `kid` and `typ JWT`, whose claims
/// carry the fixed-clock `iat`, the 1200-second `exp` window, the issuer
/// and the ASC audience — and whose signature verifies against the key's
/// own public half over the signing input.
#[test]
fn a3_t2_the_bearer_token_is_an_es256_jws_that_verifies_against_the_key() {
    let auth = demo_auth();
    let token = auth.bearer_token(PIN_NOW_UNIX).expect("the token signs");
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3, "the compact serialization has three parts");

    let header: serde_json::Value =
        serde_json::from_slice(&hbr_dist::decode(parts[0]).expect("the header decodes"))
            .expect("the header is JSON");
    assert_eq!(header["alg"], "ES256");
    assert_eq!(header["kid"], "HBRDEMOKEY");
    assert_eq!(header["typ"], "JWT");

    let claims: serde_json::Value =
        serde_json::from_slice(&hbr_dist::decode(parts[1]).expect("the claims decode"))
            .expect("the claims are JSON");
    assert_eq!(claims["iss"], auth.issuer_id());
    assert_eq!(claims["aud"], ASC_AUDIENCE);
    assert_eq!(claims["iat"], PIN_NOW_UNIX);
    assert_eq!(
        u64::try_from(claims["exp"].as_i64().expect("exp is a number")).expect("exp fits"),
        PIN_NOW_UNIX + TOKEN_LIFETIME_SECONDS,
        "the token lives the documented 20 minutes"
    );

    // The real crypto check: the ECDSA signature over the signing input
    // verifies against the key's own public half (RFC 6979 keeps the
    // signature deterministic, so the bytes are golden-stable too).
    let signing_key =
        p256::ecdsa::SigningKey::from_bytes(p256::FieldBytes::from_slice(&[0x42_u8; 32]))
            .expect("the demo scalar parses");
    let verifying_key = p256::ecdsa::VerifyingKey::from(&signing_key);
    let signature = p256::ecdsa::Signature::from_slice(
        &hbr_dist::decode(parts[2]).expect("the signature decodes"),
    )
    .expect("the 64-byte r||s form parses");
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    verifying_key
        .verify(signing_input.as_bytes(), &signature)
        .expect("the ES256 signature verifies");
}

/// **A3** (T2, the write-gate half): the default client is dry-run — a
/// write refuses with `HBR-1503` and the `--allow-writes` remediation,
/// while `plan_write` previews the exact request; with writes allowed the
/// emitted request is byte-identical to the preview.
#[test]
fn a3_t2_write_operations_are_dry_run_by_default_and_require_allow_writes() {
    let op = WriteOp::DeleteProfile(DeleteProfileSpec {
        id: "PROFILE-9".to_owned(),
    });

    let dry_run_client = AscClient::new(demo_auth());
    assert_eq!(dry_run_client.write_mode(), WriteMode::DryRun);
    let refused = dry_run_client
        .write(PIN_NOW_UNIX, &op)
        .expect_err("the dry-run posture refuses writes");
    assert!(matches!(refused, DistError::WritesBlocked { .. }));
    let diagnostic = refused.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-1503");
    assert!(
        diagnostic.remediation().contains("--allow-writes"),
        "the remediation names the flag: {}",
        diagnostic.remediation()
    );
    assert_eq!(
        op.summary(),
        "DELETE /v1/profiles/PROFILE-9 (delete profile)"
    );

    // The dry run still previews: the plan is available without the flag.
    let planned = dry_run_client
        .plan_write(PIN_NOW_UNIX, &op)
        .expect("the plan builds in dry-run");
    assert_eq!(planned.method, AscMethod::Delete);
    assert_eq!(planned.path, "/v1/profiles/PROFILE-9");
    assert_eq!(planned.body, None);

    // With --allow-writes the emitted request is the planned request.
    let writing_client = AscClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    assert_eq!(writing_client.write_mode(), WriteMode::AllowWrites);
    let emitted = writing_client
        .write(PIN_NOW_UNIX, &op)
        .expect("the write emits with writes allowed");
    assert_eq!(emitted, planned);
}

/// **A3** (T2, the write body): a `create profile` write carries the
/// JSON:API envelope (type `profiles`, the attributes, the related
/// bundleIds/certificates/devices) and builds byte-identically twice —
/// the deterministic-create half of the pin.
#[test]
fn a3_t2_the_create_profile_write_builds_a_deterministic_json_api_body() {
    let op = WriteOp::CreateProfile(CreateProfileSpec {
        name: "hobereau adhoc 2026-01".to_owned(),
        profile_type: ProfileType::IosAppAdHoc,
        bundle_id_resource_id: "BUNDLE-1".to_owned(),
        certificate_resource_ids: vec!["CERT-1".to_owned(), "CERT-2".to_owned()],
        device_resource_ids: vec!["DEVICE-1".to_owned()],
    });
    let client = AscClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    let first = client.write(PIN_NOW_UNIX, &op).expect("the write emits");
    let second = client.write(PIN_NOW_UNIX, &op).expect("the write emits");
    assert_eq!(first, second, "same inputs, same write bytes");
    assert_eq!(first.method, AscMethod::Post);
    assert_eq!(first.path, "/v1/profiles");
    let body = first.body.as_deref().expect("the create carries a body");
    let parsed: serde_json::Value = serde_json::from_str(body).expect("the body is JSON");
    assert_eq!(parsed["data"]["type"], "profiles");
    assert_eq!(
        parsed["data"]["attributes"]["name"],
        "hobereau adhoc 2026-01"
    );
    assert_eq!(parsed["data"]["attributes"]["profileType"], "IOS_APP_ADHOC");
    assert_eq!(
        parsed["data"]["relationships"]["bundleId"]["data"]["id"],
        "BUNDLE-1"
    );
    assert_eq!(
        parsed["data"]["relationships"]["certificates"]["data"][0]["id"],
        "CERT-1"
    );
    assert_eq!(
        parsed["data"]["relationships"]["devices"]["data"][0]["type"],
        "devices"
    );
    assert_eq!(first.headers()[0].0, "Authorization");
    assert!(first.headers()[0].1.starts_with("Bearer eyJ"));
}

/// **A3** (T2, the golden): the token bytes at the fixed clock are
/// golden-stable (RFC 6979 deterministic ECDSA over the fixed claims).
#[test]
fn a3_t2_the_fixed_clock_token_is_golden_stable() {
    let token = demo_auth()
        .bearer_token(PIN_NOW_UNIX)
        .expect("the token signs");
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm81_asc_jwt.txt"
    );
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &token).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the token golden is present");
    assert_eq!(token, golden, "the token bytes match the golden");
}

/// **A3** (T2, the canary): a recorded fixture replays through the real
/// [`AscTransport`] seam — the client's built request reaches the
/// transport with its bearer header, and the JSON:API envelope parses
/// back into resource references in document order.
#[test]
fn a3_t2_a_recorded_fixture_replays_through_the_transport_seam() {
    struct RecordedProfilesTransport {
        fixture: String,
    }
    impl AscTransport for RecordedProfilesTransport {
        fn send(&self, request: &AscRequest) -> Result<hbr_dist::AscResponse, DistError> {
            assert_eq!(request.method, AscMethod::Get);
            assert_eq!(request.path, "/v1/profiles");
            assert_eq!(request.headers()[0].0, "Authorization");
            Ok(hbr_dist::AscResponse {
                status: 200,
                body: self.fixture.clone(),
            })
        }
    }
    let fixture = serde_json::json!({
        "data": [
            {"id": "PROFILE-A", "type": "profiles",
             "attributes": {"name": "hobereau adhoc", "profileType": "IOS_APP_ADHOC"}},
            {"id": "PROFILE-B", "type": "profiles",
             "attributes": {"name": "hobereau store", "profileType": "IOS_APP_STORE"}},
        ],
    })
    .to_string();
    let transport = RecordedProfilesTransport {
        fixture: fixture.clone(),
    };
    let client = AscClient::new(demo_auth());
    let request = client
        .list_profiles(PIN_NOW_UNIX, &ProfilesQuery::default())
        .expect("the read builds");
    let response = transport.send(&request).expect("the fixture replays");
    assert_eq!(response.status, 200);
    let refs = parse_resource_refs(&response.body).expect("the envelope parses");
    assert_eq!(
        refs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["PROFILE-A", "PROFILE-B"]
    );
    assert!(
        refs.iter().all(|r| r.resource_type == "profiles"),
        "every reference carries the profiles type"
    );
}
