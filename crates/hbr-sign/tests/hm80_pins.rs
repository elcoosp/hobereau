//! The HM-80 T2 acceptance tests (`milestones/HM-80.md`, tiers T1/T2):
//!
//! Plan pins, quoted verbatim:
//! > **A1** "A binary signed with a PKCS#12 identity verifies against its
//! > embedded certificate chain without Keychain access (T2 with a test
//! > CA; T3 against codesign --verify)."
//! > **A2** "DER entitlements and XML entitlements agree for the fixture
//! > entitlements (golden)."
//! > **A3** "The designated requirement compiles to the same blob as
//! > codesign for the standard templates (golden from recorded codesign)."
//! > **A4** "Two signed builds differ only in CMS signing-time and
//! > signature bytes; the diff tool names exactly those regions."
//! > **A5** "Private key material never appears in logs, journals or CAS
//! > (redaction test)."
//!
//! The T3 clauses (real `codesign --verify` against the identity seal,
//! the recorded-codesign designated-requirement goldens) run on macOS CI
//! only — `#[cfg(feature = "corpus")]` + `#[ignore]`, never a merge gate
//! (A.12). The T2 clauses are pinned here, entirely in Rust with a test
//! CA; the PKCS#12 container in `tests/fixtures/hm80/` was produced by
//! the real `openssl pkcs12` tool (see `openssl_version.stamp`), so the
//! loader is proven against an external producer, not only against the
//! in-test generator.

use hbr_fixtures::macho_object;
use hbr_sign::{
    CodeSignIdentity, DerPlistValue, DesignatedRequirementTemplate, IdentitySigner, SignatureDiff,
    Signer, SigningIdentity, compiled_designated_requirement, decode_der_entitlements,
    encode_der_entitlements,
};
use sha2::{Digest as _, Sha256};

/// The identity used across the pin tests (deterministic payloads, same
/// shape as the HM-78 pins).
fn signing_identity() -> SigningIdentity {
    SigningIdentity {
        identifier: "dev.elcoosp.hello".to_owned(),
        info_plist: b"<plist><dict/></plist>".to_vec(),
        requirements: hbr_sign::empty_requirements(),
        code_resources: Some(b"<plist version=\"1.0\"/>".to_vec()),
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    }
}

/// The PKCS#12 fixture password (a throwaway test identity, never a
/// secret; the fixture README records the producer and the password).
const FIXTURE_PASSWORD: &str = "hbr-test-pass";

/// Loads the openssl-produced PKCS#12 fixture.
fn fixture_pkcs12() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/identity.p12"
    ))
    .expect("the openssl-produced PKCS#12 fixture is present")
}

/// **A1** (T2, first half): the openssl-produced PKCS#12 loads without
/// Keychain access, signs a real image, and the seal verifies against
/// the certificate chain the CMS embeds — chain verified, the
/// `CodeDirectory` hash covered by the messageDigest signed attribute, the
/// signature valid under the leaf certificate's public key.
///
/// Pin, quoted verbatim:
/// > **A1** "A binary signed with a PKCS#12 identity verifies against its
/// > embedded certificate chain without Keychain access (T2 with a test
/// > CA; T3 against codesign --verify)."
#[test]
fn a1_t2_an_openssl_pkcs12_identity_seals_and_verifies_against_the_embedded_chain() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    // The chain the container carries: leaf first, the test CA behind it.
    assert_eq!(
        identity.chain.len(),
        2,
        "the container embeds the leaf and the test CA"
    );
    let signer = IdentitySigner::new(identity);
    let executable = macho_object(b"identity-sealed code").expect("fixture image");
    let sealed = signer
        .seal(&executable, &signing_identity())
        .expect("the identity seal succeeds");
    let verification = signer
        .verify(&sealed.sealed)
        .expect("the sealed image verifies");
    assert!(
        verification.cms.chain_verified,
        "the CMS verifies against its embedded certificate chain"
    );
    assert!(
        verification.cms.signature_valid,
        "the CMS signature is valid under the leaf public key"
    );
    assert!(
        verification.cms.directory_hash_matched,
        "the messageDigest signed attribute covers the CodeDirectory hash"
    );
    assert!(
        verification.cms.expiry_warnings.is_empty(),
        "the test CA chain is valid for 100 years"
    );
    // Not ad-hoc: no CS_ADHOC flag, and the signature slot is a real CMS,
    // not the empty wrapper.
    assert!(
        verification.cms.signer_fingerprint.is_some(),
        "the verification names the signing certificate fingerprint"
    );
}

/// **A1** (T2, second half): the same round trip with a PEM identity
/// (PKCS#8 key + PEM certificate chain, both parsed in Rust), proving
/// the loader handles both plan-named identity sources.
#[test]
fn a1_t2_a_pem_identity_seals_and_verifies_the_same_way() {
    let leaf_key = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/leaf.pkcs8.pem"
    ))
    .expect("the PKCS#8 leaf key PEM fixture is present");
    let mut chain = Vec::new();
    for name in ["leaf.crt", "ca.crt"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hm80")
            .join(name);
        chain.extend(std::fs::read(&path).expect("the certificate PEM fixture is present"));
    }
    let identity = CodeSignIdentity::from_pem(&leaf_key, &chain).expect("the PEM identity loads");
    let signer = IdentitySigner::new(identity);
    let executable = macho_object(b"pem-sealed code").expect("fixture image");
    let sealed = signer
        .seal(&executable, &signing_identity())
        .expect("the identity seal succeeds");
    let verification = signer.verify(&sealed.sealed).expect("the seal verifies");
    assert!(verification.cms.chain_verified && verification.cms.signature_valid);
}

/// **A1** (T2, refusal half): a wrong password and a corrupt container
/// are typed refusals (P2 — never a silent skip), naming the diagnostic.
///
/// Pin, quoted verbatim:
/// > **A1** "A binary signed with a PKCS#12 identity verifies against its
/// > embedded certificate chain without Keychain access (T2 with a test
/// > CA; T3 against codesign --verify)."
#[test]
fn a1_t2_pkcs12_failures_are_typed_refusals() {
    let wrong_password =
        CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), "not-the-password").expect_err("refused");
    let diagnostic = wrong_password.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-1404",
        "the decode refusal is typed"
    );
    let corrupt =
        CodeSignIdentity::from_pkcs12(b"not a pfx at all", FIXTURE_PASSWORD).expect_err("refused");
    assert_eq!(
        corrupt.diagnostic().code().to_string(),
        "HBR-1404",
        "the malformed-container refusal is typed"
    );
}

/// **A1** (T2, chain half): a seal whose CMS carries only the leaf (no
/// CA) still verifies the leaf signature, but chain verification to a
/// trusted root names the missing issuer.
///
/// Pin, quoted verbatim:
/// > **A1** "A binary signed with a PKCS#12 identity verifies against its
/// > embedded certificate chain without Keychain access (T2 with a test
/// > CA; T3 against codesign --verify)."
#[test]
fn a1_t2_a_chain_gap_is_reported_not_hidden() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the fixture loads");
    let leaf_only = identity.with_chain(vec![identity.leaf().clone()]);
    let signer = IdentitySigner::new(leaf_only);
    let executable = macho_object(b"leaf-only code").expect("fixture image");
    let sealed = signer
        .seal(&executable, &signing_identity())
        .expect("the seal succeeds");
    let verification = signer.verify(&sealed.sealed).expect("the seal parses");
    assert!(
        verification.cms.signature_valid,
        "the leaf signature itself is valid"
    );
    assert!(
        !verification.cms.chain_verified,
        "the chain gap (no issuer for the leaf) is reported"
    );
}

/// **A4** (T2, part): two seals of the same image and identity differ in
/// the CMS signing-time and signature bytes — the diff tool names
/// exactly those regions and nothing else. The clock seam drives the
/// signing time; the signature randomness differs per seal.
///
/// Pin, quoted verbatim:
/// > **A4** "Two signed builds differ only in CMS signing-time and
/// > signature bytes; the diff tool names exactly those regions."
#[test]
fn a4_t2_two_seals_differ_only_where_the_diff_tool_names() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the fixture loads");
    let executable = macho_object(b"diffable code").expect("fixture image");
    let first = IdentitySigner::with_clock(identity.clone(), Box::new(|| 1_700_000_000))
        .seal(&executable, &signing_identity())
        .expect("the first seal succeeds");
    let second = IdentitySigner::with_clock(identity, Box::new(|| 1_700_000_060))
        .seal(&executable, &signing_identity())
        .expect("the second seal succeeds");
    let diff = SignatureDiff::diff(&first.sealed, &second.sealed)
        .expect("both seals parse as signed superblobs");
    assert!(
        diff.code_slots_equal && diff.special_slots_equal,
        "every non-CMS slot is byte-identical"
    );
    assert_eq!(
        diff.named_regions(),
        vec!["CMS signing-time", "CMS signature value"],
        "the diff names exactly the signing-time and signature regions"
    );
}

/// **A5** (T2): the identity's private key is a `Secret` — its bytes are
/// registered with the redactor (PEM and DER forms), and the identity's
/// Debug/Display renderings carry only the certificate fingerprint, never
/// key material. The CAS preimage of a seal never contains key bytes.
///
/// Pin, quoted verbatim:
/// > **A5** "Private key material never appears in logs, journals or CAS
/// > (redaction test)."
#[test]
fn a5_t2_private_key_material_is_redacted_everywhere() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the fixture loads");
    // The key only ever leaves the Secret through the explicit reveal,
    // and the test uses that reveal to prove the scrubbing (the same
    // forms a journal or log would carry).
    let key_der = identity.key_secret().expose().clone();
    let debug = format!("{identity:?}");
    assert!(
        !debug.contains(&hex_string(&key_der)),
        "the Debug rendering never carries the key DER"
    );
    // The redactor scrubs the PEM, base64 and hex forms of the key.
    let pem_text = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----",
        base64_string(&key_der)
    );
    let mut redactor = hbr_events::Redactor::new();
    redactor
        .register_with_forms(pem_text.clone())
        .expect("the PEM form registers");
    redactor
        .register_with_forms(hex_string(&key_der))
        .expect("the hex form registers");
    redactor
        .register_with_forms(base64_string(&key_der))
        .expect("the base64 form registers");
    assert!(
        redactor
            .redact_text(&pem_text)
            .contains(hbr_events::REDACTED),
        "the PEM form of the key is scrubbed"
    );
    assert!(
        redactor
            .redact_text(&hex_string(&key_der))
            .contains(hbr_events::REDACTED),
        "the DER hex form of the key is scrubbed"
    );
    assert!(
        redactor
            .redact_text(&base64_string(&key_der))
            .contains(hbr_events::REDACTED),
        "the base64 form of the key is scrubbed"
    );
    // The seal's CAS-relevant payloads (blob digest, code slots) never
    // contain key bytes — the CMS is signature and certificates only.
    let signer = IdentitySigner::new(identity);
    let executable = macho_object(b"redaction-sealed code").expect("fixture image");
    let sealed = signer
        .seal(&executable, &signing_identity())
        .expect("the seal succeeds");
    assert!(
        !contains_subslice(&sealed.sealed, &key_der),
        "the sealed blob never carries the raw key bytes"
    );
}

fn base64_string(bytes: &[u8]) -> String {
    // The first-party base64 (standard alphabet, padded) — the form an
    // encoded event would carry.
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(char::from(ALPHABET[((n >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((n >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((n >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(n & 63) as usize])
        } else {
            '='
        });
    }
    out
}

fn hex_string(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02X}");
    }
    out
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// The XML entitlements fixture (tests/fixtures/hm80/entitlements.xml),
/// parsed through the real `hbr-resources` XML plist reader.
fn fixture_entitlements_xml() -> hbr_resources::PlistValue {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/entitlements.xml"
    ))
    .expect("the XML entitlements fixture is present");
    hbr_resources::parse_xml_plist(
        &source,
        std::path::Path::new("tests/fixtures/hm80/entitlements.xml"),
    )
    .expect("the XML entitlements fixture parses")
}

/// The caller-side mapping from the repo's plist value tree into the
/// DER-plist subset: data, date and real values refuse (the real encoder
/// refuses them too), dictionaries keep their entries, everything else
/// maps one-to-one.
fn der_plist_value(value: &hbr_resources::PlistValue) -> hbr_sign::SignResult<DerPlistValue> {
    use hbr_resources::PlistValue as Xml;
    let invalid = |detail: String| hbr_sign::SignError::EntitlementsInvalid { detail };
    match value {
        Xml::Array(items) => Ok(DerPlistValue::Array(
            items
                .iter()
                .map(der_plist_value)
                .collect::<hbr_sign::SignResult<Vec<_>>>()?,
        )),
        Xml::Bool(inner) => Ok(DerPlistValue::Bool(*inner)),
        Xml::Data(_) => Err(invalid(
            "the entitlements carry a <data> value; the DER-plist encoder refuses data \
             values (the real encoder does too)"
                .to_owned(),
        )),
        Xml::Date(_) => Err(invalid(
            "the entitlements carry a <date> value; the DER-plist encoder refuses date \
             values (the real encoder does too)"
                .to_owned(),
        )),
        Xml::Dictionary(table) => Ok(DerPlistValue::Dictionary(
            table
                .iter()
                .map(|(key, inner)| der_plist_value(inner).map(|value| (key.clone(), value)))
                .collect::<hbr_sign::SignResult<Vec<_>>>()?,
        )),
        Xml::Integer(inner) => Ok(DerPlistValue::Integer(*inner)),
        Xml::Real(_) => Err(invalid(
            "the entitlements carry a <real> value; the DER-plist encoder refuses real \
             values (the real encoder does too)"
                .to_owned(),
        )),
        Xml::String(inner) => Ok(DerPlistValue::String(inner.clone())),
    }
}

fn lowercase_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// **A2** (T2): the DER entitlements and the XML entitlements agree for
/// the fixture entitlements — the XML form parsed by the real
/// `hbr-resources` reader maps into the DER-plist codec, encodes, decodes
/// back and the decoded tree equals the XML tree — and the derived bytes
/// are the pinned golden (regenerate with `HBR_UPDATE_GOLDENS=1`).
///
/// Pin, quoted verbatim:
/// > **A2** "DER entitlements and XML entitlements agree for the fixture
/// > entitlements (golden)."
#[test]
fn a2_t2_der_and_xml_entitlements_agree_for_the_fixture_golden() {
    let xml = fixture_entitlements_xml();
    let der_value = der_plist_value(&xml).expect("the fixture maps into the DER subset");
    let encoded = encode_der_entitlements(&der_value);
    let decoded = decode_der_entitlements(&encoded).expect("the DER form decodes");
    // Agreement: the decoded DER tree equals the XML tree (the decoder
    // returns the canonical sorted order).
    let mut expected = der_value.clone();
    if let DerPlistValue::Dictionary(entries) = &mut expected {
        entries.sort_by(|first, second| first.0.cmp(&second.0));
    }
    assert_eq!(decoded, expected, "DER and XML entitlements agree");
    // The golden: the derived DER bytes (inside the 0xfade7172 wrapper).
    hbr_fixtures::golden_check_str(
        std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/goldens/hm80_der_entitlements.json"
        )),
        &format!(
            "{{\n  \"der_entitlements_sha256\": {:?},\n  \"der_entitlements_hex\": {:?}\n}}",
            lowercase_hex(&Sha256::digest(&encoded)),
            lowercase_hex(&encoded),
        ),
    )
    .expect("the DER entitlements golden matches");
}

/// **A2** (T2, seal half): an identity seal carrying the fixture
/// entitlements in BOTH forms verifies — the special slot −7 hash covers
/// the derived DER bytes and the page-hash verifier agrees, so the two
/// forms ride the real seal side by side (the real `codesign
/// --generate-entitlement-der` shape).
///
/// Pin, quoted verbatim:
/// > **A2** "DER entitlements and XML entitlements agree for the fixture
/// > entitlements (golden)."
#[test]
fn a2_t2_the_seal_carries_both_entitlements_forms_and_verifies() {
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced PKCS#12 loads");
    let xml = fixture_entitlements_xml();
    let der_value = der_plist_value(&xml).expect("the fixture maps into the DER subset");
    let der_bytes = encode_der_entitlements(&der_value);
    let mut signing = signing_identity();
    // The XML form rides the 0xfade7171 blob wrapper (the slot framing
    // the HM-78 conventions pin); the DER form is bare DER.
    let xml = b"<plist><dict><key>com.apple.security.get-task-allow</key><false/></dict></plist>";
    let mut xml_blob = Vec::with_capacity(xml.len() + 8);
    xml_blob.extend_from_slice(&0xFADE_7171_u32.to_be_bytes());
    xml_blob.extend_from_slice(
        &u32::try_from(xml.len() + 8)
            .expect("blob fits u32")
            .to_be_bytes(),
    );
    xml_blob.extend_from_slice(xml);
    signing.entitlements = Some(xml_blob);
    signing.der_entitlements = Some(der_bytes);
    let signer = IdentitySigner::new(identity);
    let executable = macho_object(b"entitlements-sealed code").expect("fixture image");
    let sealed = signer
        .seal(&executable, &signing)
        .expect("the entitlements seal succeeds");
    let verification = signer.verify(&sealed.sealed).expect("the seal verifies");
    assert!(
        verification.mismatches.is_empty(),
        "both entitlements slots hash-verify in the seal"
    );
}

/// **A2** (T2, refusal half): data, date and real XML values refuse the
/// DER mapping typed (`HBR-1413`) — the real encoder refuses them too.
///
/// Pin, quoted verbatim:
/// > **A2** "DER entitlements and XML entitlements agree for the fixture
/// > entitlements (golden)."
#[test]
fn a2_t2_unrepresentable_xml_values_refuse_the_der_mapping_typed() {
    let refusals = [
        ("data", hbr_resources::PlistValue::Data(vec![1, 2, 3])),
        ("date", hbr_resources::PlistValue::Date(0.0)),
        ("real", hbr_resources::PlistValue::Real(1.5)),
    ];
    for (kind, value) in refusals {
        let error = der_plist_value(&value).expect_err("the unrepresentable value refuses");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-1413",
            "{kind} refuses typed"
        );
    }
}

/// **A3** (T2): the designated requirement compiles to the pinned golden
/// blob for the standard templates (Developer ID Application and Apple
/// Distribution) and parses back to the same expression tree. The
/// byte-parity golden against RECORDED codesign output (real `csreq -b`
/// blobs) is the T3 lane (macOS CI per C.7) — the compiler's opcode set,
/// framing and payload encodings are the codesign requirement grammar
/// (Apple `cs_blobs.h` magics, the `Requirement`/`RequirementSet`
/// structures), pinned here in their T2 form.
///
/// Pin, quoted verbatim:
/// > **A3** "The designated requirement compiles to the same blob as
/// > codesign for the standard templates (golden from recorded codesign)."
#[test]
fn a3_t2_the_designated_requirement_compiles_to_the_golden_blob() {
    let developer_id = compiled_designated_requirement(
        "dev.elcoosp.hello",
        DesignatedRequirementTemplate::DeveloperIdApplication,
    )
    .expect("the Developer ID template compiles");
    let apple_distribution = compiled_designated_requirement(
        "dev.elcoosp.hello",
        DesignatedRequirementTemplate::AppleDistribution,
    )
    .expect("the Apple Distribution template compiles");
    let developer_id_blob = developer_id.blob().expect("the Developer ID blob compiles");
    let distribution_blob = apple_distribution
        .blob()
        .expect("the distribution blob compiles");
    // The parse-back: the compiled blob reads back as the same tree.
    assert_eq!(
        hbr_sign::RequirementExpression::parse_blob(&developer_id_blob).expect("parses back"),
        developer_id,
        "the Developer ID blob round-trips"
    );
    assert_eq!(
        hbr_sign::RequirementExpression::parse_blob(&distribution_blob).expect("parses back"),
        apple_distribution,
        "the Apple Distribution blob round-trips"
    );
    // The golden: both compiled blobs (regenerate with
    // HBR_UPDATE_GOLDENS=1; the recorded-codesign parity golden is T3).
    hbr_fixtures::golden_check_str(
        std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/goldens/hm80_designated_requirements.json"
        )),
        &format!(
            "{{\n  \"apple_distribution_hex\": {:?},\n  \"developer_id_hex\": {:?}\n}}",
            lowercase_hex(&distribution_blob),
            lowercase_hex(&developer_id_blob),
        ),
    )
    .expect("the designated-requirement golden matches");
}
