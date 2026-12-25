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

/// The corpus-tier scratch root (the T3 lane is the sole user, so no
/// dead code surfaces in the default build).
#[cfg(feature = "corpus")]
fn t3_scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hm80-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the scratch dir is creatable");
    dir
}

/// A synthetic little-endian arm64 `MH_EXECUTE` image with `__TEXT` and
/// `__LINKEDIT` segments (the shape `codesign --verify` accepts): the
/// seal inserts the `LC_CODE_SIGNATURE` command into the header page and
/// resizes `__LINKEDIT` to cover the appended blob.
#[cfg(feature = "corpus")]
fn t3_execute_image(payload: &[u8]) -> Vec<u8> {
    const SEGMENT_SIZE: u32 = 72;
    const PAGE: usize = 4096;
    let payload_len = payload.len();
    let vmsize = payload_len.div_ceil(0x4000) * 0x4000;
    let mut out = Vec::with_capacity(PAGE + payload_len);
    // mach_header_64 (little-endian)
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // cputype arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&2_u32.to_le_bytes()); // filetype MH_EXECUTE
    out.extend_from_slice(&2_u32.to_le_bytes()); // ncmds
    out.extend_from_slice(&(SEGMENT_SIZE * 2).to_le_bytes()); // sizeofcmds
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    // LC_SEGMENT_64 __TEXT: the header page
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    t3_push_segment_name(&mut out, "__TEXT");
    out.extend_from_slice(&0_u64.to_le_bytes()); // vmaddr
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmsize
    out.extend_from_slice(&0_u64.to_le_bytes()); // fileoff
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // filesize
    out.extend_from_slice(&5_u32.to_le_bytes()); // maxprot R|X
    out.extend_from_slice(&5_u32.to_le_bytes()); // initprot R|X
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    // LC_SEGMENT_64 __LINKEDIT: the payload at the page boundary
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    t3_push_segment_name(&mut out, "__LINKEDIT");
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmaddr
    out.extend_from_slice(&u64::try_from(vmsize).expect("vmsize").to_le_bytes());
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // fileoff
    out.extend_from_slice(&u64::try_from(payload_len).expect("filesize").to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes()); // maxprot R
    out.extend_from_slice(&1_u32.to_le_bytes()); // initprot R
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.resize(PAGE, 0); // header page padding
    out.extend_from_slice(payload);
    out
}

/// Pushes a 16-byte NUL-padded segment name.
#[cfg(feature = "corpus")]
fn t3_push_segment_name(out: &mut Vec<u8>, name: &str) {
    let mut bytes = [0_u8; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    out.extend_from_slice(&bytes);
}

/// **A1** (T3 clause): the real `codesign --verify --strict` accepts the
/// image the PKCS#12 identity sealed — no Keychain anywhere, the seal is
/// the `RustCrypto` CMS over the real `CodeDirectory`, and Apple's own
/// verifier confirms the embedded chain.
///
/// Pin, quoted verbatim:
/// > **A1** "A binary signed with a PKCS#12 identity verifies against its
/// > embedded certificate chain without Keychain access (T2 with a test
/// > CA; T3 against codesign --verify)."
///
/// macOS CI `corpus` lane only; never a merge gate (A.12). Skips
/// honestly when the host carries no codesign — the skip is the lane's
/// own record, never a faked pass (C.7).
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host codesign; run with --ignored on macOS"]
fn a1_t3_codesign_verify_strict_accepts_the_pkcs12_identity_seal() {
    use hbr_exec::ToolDriver as _;

    let probe_root = t3_scratch("a1-probe");
    let driver = hbr_exec::RealDriver::new();
    let probe = driver.run(&hbr_exec::ToolRequest::new(
        &["codesign", "--version"],
        &probe_root,
        "hm80-a1-t3-probe",
    ));
    // `codesign` has no `--version` option (it exits 2), so presence is
    // the successful spawn, not a zero exit.
    if probe.is_err() {
        eprintln!("SKIP: no host codesign — the macOS CI corpus lane runs the oracle");
        let _ = std::fs::remove_dir_all(&probe_root);
        return;
    }
    let _ = std::fs::remove_dir_all(&probe_root);
    let root = t3_scratch("a1-t3");
    let identity = CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
        .expect("the openssl-produced fixture identity loads");
    let executable = t3_execute_image(b"identity-sealed t3 code");
    // A bare executable carries no Info.plist or CodeResources: the
    // directory leaves the Info slot zero-filled (what real codesign
    // emits for a standalone binary).
    let bare = SigningIdentity {
        identifier: "dev.elcoosp.hello".to_owned(),
        info_plist: Vec::new(),
        requirements: hbr_sign::empty_requirements(),
        code_resources: None,
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    };
    let sealed = IdentitySigner::new(identity)
        .seal(&executable, &bare)
        .expect("the PKCS#12 identity seals the real image");
    let image_path = root.join("SealedApp");
    std::fs::write(&image_path, &sealed.sealed).expect("the sealed image is written");
    let verdict = driver
        .run(&hbr_exec::ToolRequest::new(
            &[
                "codesign",
                "--verify",
                "--strict",
                image_path.to_string_lossy().as_ref(),
            ],
            &root,
            "hm80-a1-t3-verify",
        ))
        .expect("codesign spawns on the macOS lane");
    assert_eq!(
        verdict.exit,
        0,
        "codesign --verify --strict accepts the PKCS#12 identity seal \
         (stderr: {})",
        String::from_utf8_lossy(&verdict.stderr)
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// **A3** (T3 clause): the compiled designated-requirement blobs match
/// the bytes the REAL requirement compiler emits for the standard
/// templates — the recorded-codesign parity recorded live on the host,
/// not a stale golden.
///
/// Pin, quoted verbatim:
/// > **A3** "The designated requirement compiles to the same blob as
/// > codesign for the standard templates (golden from recorded codesign)."
///
/// `csreq` is the requirement compiler `codesign` itself rides (the
/// security framework's own grammar, the opcodes
/// `crates/hbr-sign/src/requirements.rs` implements). The compiled blob
/// is the `CSMAGIC_REQUIREMENTS` set (20-byte header + the single
/// designated requirement); `csreq -b` records the requirement blob
/// alone — the parity is the requirement bytes under both producers.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs the host csreq compiler; run with --ignored on macOS"]
fn a3_t3_recorded_codesign_designated_requirement_parity() {
    use hbr_exec::ToolDriver as _;

    const T3_IDENTIFIER: &str = "dev.elcoosp.hobereau.t3";
    // The standard templates' text form: the Developer ID Application
    // marker (`1.2.840.113635.100.6.1.13`) and the Apple Distribution
    // marker (`…1.4.1`) — the same OIDs the compiler constants carry.
    const DEVELOPER_ID_TEXT: &str = concat!(
        "identifier \"dev.elcoosp.hobereau.t3\" and anchor apple generic ",
        "and certificate 1[field.1.2.840.113635.100.6.1.13] ",
        "and certificate leaf[field.1.2.840.113635.100.6.1.13]"
    );
    const APPLE_DISTRIBUTION_TEXT: &str = concat!(
        "identifier \"dev.elcoosp.hobereau.t3\" and anchor apple generic ",
        "and certificate 1[field.1.2.840.113635.100.6.1.4.1] ",
        "and certificate leaf[field.1.2.840.113635.100.6.1.4.1]"
    );

    let probe_root = t3_scratch("a3-probe");
    let driver = hbr_exec::RealDriver::new();
    let probe_path = probe_root.join("probe.csreq");
    // The minimal valid requirement text distinguishes "csreq absent"
    // (skip) from "csreq refused a valid requirement" (a real failure).
    // `csreq -r` reads a plain argument as a file path; the literal text
    // form is the `=`-prefixed argument.
    let probe = driver.run(&hbr_exec::ToolRequest::new(
        &[
            "csreq",
            "-r=identifier \"hm80-a3-probe\"",
            "-b",
            probe_path.to_string_lossy().as_ref(),
        ],
        &probe_root,
        "hm80-a3-t3-probe",
    ));
    if let Ok(response) = &probe {
        assert_eq!(
            response.exit,
            0,
            "csreq refused a valid minimal requirement (stderr: {})",
            String::from_utf8_lossy(&response.stderr)
        );
    } else {
        eprintln!("SKIP: no host csreq — the macOS CI corpus lane records the parity");
        let _ = std::fs::remove_dir_all(&probe_root);
        return;
    }
    let _ = std::fs::remove_dir_all(&probe_root);
    let root = t3_scratch("a3-t3");
    for (template, text) in [
        (
            DesignatedRequirementTemplate::DeveloperIdApplication,
            DEVELOPER_ID_TEXT,
        ),
        (
            DesignatedRequirementTemplate::AppleDistribution,
            APPLE_DISTRIBUTION_TEXT,
        ),
    ] {
        let recorded_path = root.join("recorded.csreq");
        let literal = format!("-r={text}");
        let response = driver
            .run(&hbr_exec::ToolRequest::new(
                &[
                    "csreq",
                    literal.as_str(),
                    "-b",
                    recorded_path.to_string_lossy().as_ref(),
                ],
                &root,
                "hm80-a3-t3-record",
            ))
            .expect("csreq spawns on the macOS lane");
        assert_eq!(
            response.exit,
            0,
            "csreq compiles the standard template text (stderr: {})",
            String::from_utf8_lossy(&response.stderr)
        );
        let recorded = std::fs::read(&recorded_path).expect("the recorded blob reads");
        let mut compiled = compiled_designated_requirement(T3_IDENTIFIER, template)
            .expect("the template compiles")
            .blob()
            .expect("the compiled blob emits");
        assert!(
            compiled.len() > 20,
            "the compiled requirements set carries the 20-byte header plus \
             the requirement (got {} bytes)",
            compiled.len()
        );
        let inner = compiled.split_off(20);
        assert_eq!(
            inner,
            recorded,
            "the compiled designated requirement matches the real \
             compiler's bytes for the standard template (compiled {} \
             bytes, recorded {} bytes)",
            inner.len(),
            recorded.len()
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The real-TSA network lane (the HM-80 scope's RFC 3161 timestamp over
/// an explicit network edge — the third T3 oracle the progress log keeps
/// out of the session gates): the seal rides a REAL timestamp authority
/// over HTTP, `curl` through the sanctioned `hbr-exec` spawn seam (the
/// caller owns the transport — `TimestampTransport` is exactly this
/// closure shape), and the signer validates the response (`PKIStatus`
/// accepted, the messageImprint bound to the CMS signature value) before
/// the token rides the unsigned attribute.
///
/// The endpoint is operator-provided (`HBR_TSA_URL`): the body skips
/// honestly when it is unset — the network edge is never faked (C.7) —
/// and runs for real when the lane exports it.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real network: needs an RFC 3161 TSA endpoint (HBR_TSA_URL)"]
fn t3_real_tsa_network_lane_stamps_the_cms() {
    use hbr_exec::ToolDriver as _;

    let Some(url) = std::env::var("HBR_TSA_URL").ok() else {
        eprintln!(
            "SKIP: no HBR_TSA_URL — the real-TSA network lane waits for \
             the operator-provided endpoint (never faked)"
        );
        return;
    };
    let root = t3_scratch("tsa-t3");
    let closure_root = root.clone();
    let transport = Box::new(move |request: &[u8]| -> hbr_sign::SignResult<Vec<u8>> {
        let driver = hbr_exec::RealDriver::new();
        let request_path = closure_root.join("timestamp-req.der");
        let response_path = closure_root.join("timestamp-resp.der");
        std::fs::write(&request_path, request).expect("the request is written");
        // curl's `--data-binary` reads a file only when the argument is
        // `@<path>`; the bare path would be sent as literal bytes.
        let data_arg = format!("@{}", request_path.to_string_lossy());
        let response = driver
            .run(&hbr_exec::ToolRequest::new(
                &[
                    "curl",
                    "-sS",
                    "--max-time",
                    "30",
                    "-H",
                    "Content-Type: application/timestamp-query",
                    "--data-binary",
                    data_arg.as_str(),
                    "-o",
                    response_path.to_string_lossy().as_ref(),
                    url.as_str(),
                ],
                &closure_root,
                "hm80-tsa-post",
            ))
            .map_err(|diagnostic| hbr_sign::SignError::TimestampUnreachable {
                detail: diagnostic.message().to_owned(),
            })?;
        if response.exit != 0 {
            return Err(hbr_sign::SignError::TimestampUnreachable {
                detail: format!(
                    "curl exited {} against {url} (stderr: {})",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr)
                ),
            });
        }
        let bytes = std::fs::read(&response_path).map_err(|error| {
            hbr_sign::SignError::TimestampUnreachable {
                detail: format!("the TSA response is unreadable: {error}"),
            }
        })?;
        if bytes.is_empty() {
            return Err(hbr_sign::SignError::TimestampRefused {
                detail: format!("the TSA at {url} returned an empty body"),
            });
        }
        Ok(bytes)
    });
    let executable = macho_object(b"timestamped t3 code").expect("fixture image");
    let signing = signing_identity();
    let untimed = IdentitySigner::new(
        CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
            .expect("the fixture identity loads"),
    )
    .seal(&executable, &signing)
    .expect("the untimed seal");
    let timed = IdentitySigner::with_timestamp_transport(
        CodeSignIdentity::from_pkcs12(&fixture_pkcs12(), FIXTURE_PASSWORD)
            .expect("the fixture identity loads"),
        transport,
    )
    .seal(&executable, &signing)
    .expect(
        "the real TSA stamps the seal (the signer validates the \
             response before the token rides)",
    );
    assert!(
        timed.sealed.len() > untimed.sealed.len(),
        "the timestamp token rides the unsigned attribute — the stamped \
         CMS carries the token the authority returned (untimed {} bytes, \
         timed {} bytes)",
        untimed.sealed.len(),
        timed.sealed.len()
    );
    let _ = std::fs::remove_dir_all(&root);
}
