//! Runnable demo of HM-80 (`hbr-sign` II): identity sealing through the
//! [`IdentitySigner`] — a PKCS#12 identity loads without Keychain access,
//! seals a Mach-O image, the seal verifies against the CMS's embedded
//! certificate chain, the DER entitlements derive from the XML form
//! (A2), the designated requirement compiles for the standard templates
//! (A3) and two seals differ exactly where the diff tool names (A4). The
//! identity is the checked-in test-CA fixture (produced by the real
//! `openssl pkcs12` tool) — no Keychain, no Apple tool, the whole demo
//! runs on Linux with fakes.
//!
//! Run: `cargo run -p hbr-sign --example sign_identity`

use hbr_sign::{
    CodeSignIdentity, DesignatedRequirementTemplate, IdentitySigner, SignatureDiff, Signer,
    SigningIdentity, compiled_designated_requirement, decode_der_entitlements,
    encode_der_entitlements,
};

fn main() {
    // A synthetic little-endian arm64 `MH_OBJECT` image (the fixture
    // path seals these without load-command edits). Defined first:
    // nested items exist from the start of the scope (pedantic).
    fn macho_execute_image(payload: &[u8]) -> Vec<u8> {
        let mut image = Vec::new();
        image.extend_from_slice(&0xfeed_facf_u32.to_le_bytes()); // magic
        image.extend_from_slice(&0x01_00_00_0c_u32.to_le_bytes()); // cputype arm64
        image.extend_from_slice(&0x00_00_00_00_u32.to_le_bytes()); // cpusubtype
        image.extend_from_slice(&0x0000_0001_u32.to_le_bytes()); // filetype MH_OBJECT
        image.extend_from_slice(&0x0000_0000_u32.to_le_bytes()); // ncmds
        image.extend_from_slice(&0x0000_0000_u32.to_le_bytes()); // sizeofcmds
        image.extend_from_slice(&0x0000_0000_u32.to_le_bytes()); // flags
        image.extend_from_slice(&[0_u8; 4]); // reserved
        image.extend_from_slice(payload);
        image
    }

    // The identity: the openssl-produced PKCS#12 fixture (the test CA
    // chain, leaf first). The loader parses RFC 7292 in Rust and verifies
    // the container MAC — no `security` tool, no Keychain (A1).
    let container = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/identity.p12"
    ))
    .expect("the fixture identity is present (cargo run from the crate)");
    let identity = CodeSignIdentity::from_pkcs12(&container, "hbr-test-pass")
        .expect("the PKCS#12 identity loads");
    println!(
        "identity: leaf sha1 {} over {} certificate(s)",
        identity.leaf_fingerprint_sha1(),
        identity.chain.len()
    );

    // The DER entitlements derive from the XML form (A2): the fixture
    // XML parses through the repo's plist reader, maps into the
    // DER-plist subset and encodes; decoding agrees with the XML tree.
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hm80/entitlements.xml"
    ))
    .expect("the fixture entitlements are present");
    let xml_tree = hbr_resources::parse_xml_plist(
        &xml,
        std::path::Path::new("tests/fixtures/hm80/entitlements.xml"),
    )
    .expect("the XML entitlements parse");
    let der_value = der_plist_value(&xml_tree).expect("the XML values map into the DER subset");
    let der_bytes = encode_der_entitlements(&der_value);
    let decoded = decode_der_entitlements(&der_bytes).expect("the DER form decodes");
    println!(
        "entitlements: {} XML keys -> {} DER bytes, decode agrees: {}",
        match &der_value {
            hbr_sign::DerPlistValue::Dictionary(entries) => entries.len(),
            _ => 0,
        },
        der_bytes.len(),
        decoded == sorted(&der_value)
    );

    // The designated requirement compiles for the standard templates
    // (A3): the Developer ID Application shape over this identifier.
    let requirement = compiled_designated_requirement(
        "dev.elcoosp.hello",
        DesignatedRequirementTemplate::DeveloperIdApplication,
    )
    .expect("the designated requirement compiles");
    let requirement_blob = requirement.blob().expect("the blob compiles");
    println!(
        "designated requirement: {} blob bytes (Developer ID Application template)",
        requirement_blob.len()
    );

    // The signing identity payload: identifier + special slots, with the
    // XML entitlements blob (the 0xfade7171 wrapper) and the derived DER
    // bytes (slot −7) side by side — the real --generate-entitlement-der
    // shape.
    let xml_blob_xml = b"<plist><dict/></plist>";
    let mut xml_blob = Vec::with_capacity(xml_blob_xml.len() + 8);
    xml_blob.extend_from_slice(&0xFADE_7171_u32.to_be_bytes());
    xml_blob.extend_from_slice(
        &u32::try_from(xml_blob_xml.len() + 8)
            .expect("fits")
            .to_be_bytes(),
    );
    xml_blob.extend_from_slice(xml_blob_xml);
    let signing = SigningIdentity {
        identifier: "dev.elcoosp.hello".to_owned(),
        info_plist: b"<plist><dict><key>CFBundleIdentifier</key>\
                      <string>dev.elcoosp.hello</string></dict></plist>"
            .to_vec(),
        requirements: hbr_sign::empty_requirements(),
        code_resources: Some(b"<plist version=\"1.0\"><dict/></plist>".to_vec()),
        entitlements: Some(xml_blob),
        der_entitlements: Some(der_bytes.clone()),
        runtime: true,
    };

    // Seal: the identity signer signs the CodeDirectory digest with the
    // fixture key, the CMS rides the BlobWrapper slot (A1). Two seals at
    // two fixed instants differ exactly in the CMS signing-time and
    // signature bytes (A4); the diff tool names exactly those regions.
    let executable = macho_execute_image(b"identity-sealed payload for the demo\n");
    let first = IdentitySigner::with_clock(identity.clone(), Box::new(|| 1_700_000_000))
        .seal(&executable, &signing)
        .expect("the first seal succeeds");
    let second = IdentitySigner::with_clock(identity, Box::new(|| 1_700_000_060))
        .seal(&executable, &signing)
        .expect("the second seal succeeds");
    println!(
        "sealed: {} bytes, mechanism {:?}, blob sha256 {}",
        first.sealed.len(),
        first.mechanism,
        first.blob_sha256
    );

    // Verify: the page hashes and the CMS chain verify against the
    // embedded certificates (A1).
    let verification = hbr_sign::verify_image(&first.sealed).expect("the seal verifies");
    println!(
        "verified: identifier {}, cms chain_verified {} signature_valid {} (signer sha1 {})",
        verification.identifier,
        verification.cms.chain_verified,
        verification.cms.signature_valid,
        verification
            .cms
            .signer_fingerprint
            .clone()
            .unwrap_or_default()
    );

    // Diff: two identity seals differ exactly where the tool names (A4).
    let diff = SignatureDiff::diff(&first.sealed, &second.sealed).expect("both seals parse");
    println!(
        "diff: code slots equal {}, special slots equal {}, regions {:?}",
        diff.code_slots_equal,
        diff.special_slots_equal,
        diff.named_regions()
    );
}

/// The decoded DER tree comes back with the keys in the canonical sorted
/// order; the XML tree maps to the same order for the agreement print.
fn sorted(value: &hbr_sign::DerPlistValue) -> hbr_sign::DerPlistValue {
    match value {
        hbr_sign::DerPlistValue::Dictionary(entries) => {
            let mut sorted: Vec<(String, hbr_sign::DerPlistValue)> = entries
                .iter()
                .map(|(key, inner)| (key.clone(), sorted(inner)))
                .collect();
            sorted.sort_by(|first, second| first.0.cmp(&second.0));
            hbr_sign::DerPlistValue::Dictionary(sorted)
        }
        hbr_sign::DerPlistValue::Array(items) => {
            hbr_sign::DerPlistValue::Array(items.iter().map(sorted).collect())
        }
        other => other.clone(),
    }
}

/// The caller-side mapping from the repo's plist value tree into the
/// DER-plist subset (the reference implementation the A2 pin test
/// drives; data, date and real values refuse — the real encoder refuses
/// them too).
fn der_plist_value(
    value: &hbr_resources::PlistValue,
) -> hbr_sign::SignResult<hbr_sign::DerPlistValue> {
    use hbr_resources::PlistValue as Xml;
    let invalid = |detail: String| hbr_sign::SignError::EntitlementsInvalid { detail };
    match value {
        Xml::Array(items) => Ok(hbr_sign::DerPlistValue::Array(
            items
                .iter()
                .map(der_plist_value)
                .collect::<hbr_sign::SignResult<Vec<_>>>()?,
        )),
        Xml::Bool(inner) => Ok(hbr_sign::DerPlistValue::Bool(*inner)),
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
        Xml::Dictionary(table) => Ok(hbr_sign::DerPlistValue::Dictionary(
            table
                .iter()
                .map(|(key, inner)| der_plist_value(inner).map(|value| (key.clone(), value)))
                .collect::<hbr_sign::SignResult<Vec<_>>>()?,
        )),
        Xml::Integer(inner) => Ok(hbr_sign::DerPlistValue::Integer(*inner)),
        Xml::Real(_) => Err(invalid(
            "the entitlements carry a <real> value; the DER-plist encoder refuses real \
             values (the real encoder does too)"
                .to_owned(),
        )),
        Xml::String(inner) => Ok(hbr_sign::DerPlistValue::String(inner.clone())),
    }
}
