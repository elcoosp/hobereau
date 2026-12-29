//! The designated-requirement compiler (HM-80 scope: "Designated
//! requirement compiler for the standard Developer ID and Apple
//! Distribution templates", pin A3): the codesign requirements language
//! compiled to its binary blob form — the `CSMAGIC_REQUIREMENTS` /
//! `CSMAGIC_REQUIREMENT` structures of Apple's `cs_blobs.h` (`kSecCodeMagicRequirement`
//! `0xfade0c00`, `kSecCodeMagicRequirementSet` `0xfade0c01`, Apple
//! `Security` framework `CSCommonPriv.h`).
//!
//! The expression opcode set mirrors the codesign requirements grammar
//! (opcodes `0..=23`, u32 big-endian with the high byte reserved for
//! flags; length-prefixed payloads aligned to 4 bytes with zero padding;
//! match expressions `exists`/`=`/`~`/`=*`/`=*x`/`<`/`>`/`<=`/`>=`/
//! `timestamp …`/`absent`, opcodes `0..=14`). The standard templates:
//!
//! - Developer ID Application: `identifier "<id>" and anchor apple
//!   generic and certificate 1[field.1.2.840.113635.100.6.1.13] and
//!   certificate leaf[field.1.2.840.113635.100.6.1.13]` — the
//!   Developer-ID marker extension (`1.2.840.113635.100.6.1.13`,
//!   "Developer ID Application").
//! - Apple Distribution: the same shape over the Apple-distribution
//!   marker `1.2.840.113635.100.6.1.4.1` (the distribution child of
//!   Apple's certificate-submission OID `…1.4`).
//!
//! The byte-parity golden against recorded `codesign` output (real
//! `csreq` blobs) is the T3 lane (macOS CI per C.7); T2 pins the
//! compiled bytes as this repo's golden and the parse-back round trip.

use crate::error::{SignError, SignResult};

/// `kSecCodeMagicRequirement`: one requirement blob.
const REQUIREMENT_MAGIC: u32 = 0xFADE_0C00;
/// `kSecCodeMagicRequirementSet`: a requirements vector.
const REQUIREMENTS_MAGIC: u32 = 0xFADE_0C01;
/// The requirement-set kind "designated" (Apple's `RequirementType`).
const DESIGNATED_KIND: u32 = 3;
/// The requirement blob version field (real blobs carry 1).
const REQUIREMENT_VERSION: u32 = 1;
/// The expression nesting ceiling: a compiled requirement past it refuses
/// typed instead of risking the stack (HM-118 A2).
const MAX_EXPRESSION_DEPTH: u32 = 64;

/// The Developer ID Application marker extension OID
/// (`1.2.840.113635.100.6.1.13`, DER content bytes).
const DEVELOPER_ID_MARKER: &[u8] = &[42, 134, 72, 134, 247, 99, 100, 6, 1, 13];
/// The Apple Distribution marker extension OID
/// (`1.2.840.113635.100.6.1.4.1`, DER content bytes; the distribution
/// child of Apple's certificate-submission OID).
const APPLE_DISTRIBUTION_MARKER: &[u8] = &[42, 134, 72, 134, 247, 99, 100, 6, 1, 4, 1];

/// One codesign requirement expression (the requirements-language AST
/// and, through [`compiled_designated_requirement`], its binary form).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequirementExpression {
    /// `false` (opcode 0).
    False,
    /// `true` (opcode 1).
    True,
    /// `identifier "<value>"` (opcode 2).
    Identifier(String),
    /// `anchor apple` (opcode 3).
    AnchorApple,
    /// `cdhash H"<digest>"` (opcode 4): slot `i32` + digest bytes.
    AnchorCertificateHash { slot: i32, digest: Vec<u8> },
    /// Legacy `info [key] = value` (opcode 5): two length-prefixed strings.
    InfoKeyValueLegacy { key: String, value: String },
    /// `expr and expr` (opcode 6).
    And(Box<RequirementExpression>, Box<RequirementExpression>),
    /// `expr or expr` (opcode 7).
    Or(Box<RequirementExpression>, Box<RequirementExpression>),
    /// A raw cdhash value (opcode 8): length-prefixed digest bytes.
    CodeDirectoryHash(Vec<u8>),
    /// `! expr` (opcode 9).
    Not(Box<RequirementExpression>),
    /// `info [key] <match>` (opcode 10).
    InfoPlistField {
        /// The `Info.plist` key.
        key: String,
        /// The match the key's value must satisfy.
        match_expr: MatchExpression,
    },
    /// `certificate <slot> [field.<name>] <match>` (opcode 11): a named
    /// certificate field (subject.CN and friends).
    CertificateField {
        /// The certificate slot (0 = leaf, 1.. = issuers).
        slot: i32,
        /// The field name (`subject.CN`, `subject.OU`, …).
        field: String,
        /// The match the field's value must satisfy.
        match_expr: MatchExpression,
    },
    /// `certificate <slot> trusted` (opcode 12).
    CertificateTrusted(i32),
    /// `anchor trusted` (opcode 13).
    AnchorTrusted,
    /// `certificate <slot> [field.<oid>] <match>` (opcode 14): a
    /// certificate extension matched by its DER OID content bytes.
    CertificateGeneric {
        /// The certificate slot.
        slot: i32,
        /// The extension OID content bytes (the `field.` prefix names it
        /// in the language).
        oid: Vec<u8>,
        /// The match the extension's value must satisfy.
        match_expr: MatchExpression,
    },
    /// `anchor apple generic` (opcode 15).
    AnchorAppleGeneric,
    /// `entitlement [key] <match>` (opcode 16).
    EntitlementsField {
        /// The entitlements key.
        key: String,
        /// The match the entitlement's value must satisfy.
        match_expr: MatchExpression,
    },
    /// `certificate <slot> [policy.<oid>] <match>` (opcode 17).
    CertificatePolicy {
        /// The certificate slot.
        slot: i32,
        /// The policy OID content bytes.
        oid: Vec<u8>,
        /// The match the policy value must satisfy.
        match_expr: MatchExpression,
    },
    /// `anchor apple <name>` (opcode 18).
    NamedAnchor(String),
    /// `(<name>)` (opcode 19): a named internal requirement.
    NamedCode(String),
    /// `platform = <value>` (opcode 20).
    Platform(u32),
    /// `notarized` (opcode 21).
    Notarized,
    /// `certificate <slot> [field.<oid>] <match>` over a date field
    /// (opcode 22).
    CertificateFieldDate {
        /// The certificate slot.
        slot: i32,
        /// The date-field OID content bytes.
        oid: Vec<u8>,
        /// The timestamp match.
        match_expr: MatchExpression,
    },
    /// The legacy Developer ID catch-all (opcode 23).
    LegacyDeveloperId,
}

/// One requirement match expression (the `<match>` of a field clause).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchExpression {
    /// `exists` (match opcode 0).
    Exists,
    /// `= <value>` (match opcode 1).
    Equal(Vec<u8>),
    /// `~ <value>` (match opcode 2).
    Contains(Vec<u8>),
    /// `= <value>*` (match opcode 3).
    BeginsWith(Vec<u8>),
    /// `= *<value>` (match opcode 4).
    EndsWith(Vec<u8>),
    /// `< <value>` (match opcode 5).
    LessThan(Vec<u8>),
    /// `> <value>` (match opcode 6).
    GreaterThan(Vec<u8>),
    /// `<= <value>` (match opcode 7).
    LessThanEqual(Vec<u8>),
    /// `>= <value>` (match opcode 8).
    GreaterThanEqual(Vec<u8>),
    /// `= timestamp "<seconds>"` (match opcode 9; epoch seconds).
    On(u32),
    /// `< timestamp "<seconds>"` (match opcode 10).
    Before(u32),
    /// `> timestamp "<seconds>"` (match opcode 11).
    After(u32),
    /// `<= timestamp "<seconds>"` (match opcode 12).
    OnOrBefore(u32),
    /// `>= timestamp "<seconds>"` (match opcode 13).
    OnOrAfter(u32),
    /// `absent` (match opcode 14).
    Absent,
}

/// The standard designated-requirement templates the plan names (HM-80
/// scope: "the standard Developer ID and Apple Distribution templates").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesignatedRequirementTemplate {
    /// The Developer ID Application template: identifier + `anchor apple
    /// generic` + the Developer-ID marker on certificate 1 and the leaf.
    DeveloperIdApplication,
    /// The Apple Distribution template: identifier + `anchor apple
    /// generic` + the distribution marker on certificate 1 and the leaf.
    AppleDistribution,
}

/// Compiles the designated requirement for `identifier` under
/// `template` into its expression AST ([`RequirementExpression::blob`]
/// turns it into the binary requirements blob the seal embeds).
///
/// # Errors
///
/// [`SignError::DesignatedRequirementInvalid`] when the identifier is
/// empty (the `CodeDirectory` identity cannot be invented).
pub fn compiled_designated_requirement(
    identifier: &str,
    template: DesignatedRequirementTemplate,
) -> SignResult<RequirementExpression> {
    if identifier.is_empty() {
        return Err(SignError::DesignatedRequirementInvalid {
            detail: "the identifier is empty; the designated requirement names the \
                     CodeDirectory identity"
                .to_owned(),
        });
    }
    let marker = match template {
        DesignatedRequirementTemplate::DeveloperIdApplication => DEVELOPER_ID_MARKER,
        DesignatedRequirementTemplate::AppleDistribution => APPLE_DISTRIBUTION_MARKER,
    };
    Ok(RequirementExpression::And(
        Box::new(RequirementExpression::And(
            Box::new(RequirementExpression::And(
                Box::new(RequirementExpression::Identifier(identifier.to_owned())),
                Box::new(RequirementExpression::AnchorAppleGeneric),
            )),
            Box::new(RequirementExpression::CertificateGeneric {
                slot: 1,
                oid: marker.to_vec(),
                match_expr: MatchExpression::Exists,
            }),
        )),
        Box::new(RequirementExpression::CertificateGeneric {
            slot: 0,
            oid: marker.to_vec(),
            match_expr: MatchExpression::Exists,
        }),
    ))
}

impl RequirementExpression {
    /// Compiles this expression into the binary requirements blob real
    /// `csreq -b` emits and the requirements special slot (−2) carries:
    /// the `CSMAGIC_REQUIREMENTS` vector with one designated requirement
    /// whose blob wraps the compiled expression.
    ///
    /// # Errors
    ///
    /// [`SignError::DesignatedRequirementInvalid`] when a payload exceeds
    /// the 32-bit lengths the format carries.
    pub fn blob(&self) -> SignResult<Vec<u8>> {
        // The requirement blob: magic, length, version (1) — then the
        // expression starts immediately at offset 12 (real `csreq -b`
        // framing: no kind/offset fields inside the requirement blob;
        // the requirement type lives in the enclosing set's index entry).
        let mut expression = Vec::new();
        self.write_to(&mut expression)?;
        let requirement_len = 12 + expression.len();
        let mut requirement = Vec::with_capacity(requirement_len);
        requirement.extend_from_slice(&REQUIREMENT_MAGIC.to_be_bytes());
        requirement.extend_from_slice(
            &u32::try_from(requirement_len)
                .map_err(|_| {
                    requirement_overflow("the requirement blob exceeds the 32-bit length")
                })?
                .to_be_bytes(),
        );
        requirement.extend_from_slice(&REQUIREMENT_VERSION.to_be_bytes());
        requirement.extend_from_slice(&expression);
        // The requirements vector: magic, length, count, the index entry
        // (designated → the requirement blob), then the requirement blob.
        let total = 16 + requirement.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&REQUIREMENTS_MAGIC.to_be_bytes());
        out.extend_from_slice(
            &u32::try_from(total)
                .map_err(|_| {
                    requirement_overflow("the requirements blob exceeds the 32-bit length")
                })?
                .to_be_bytes(),
        );
        out.extend_from_slice(&1_u32.to_be_bytes());
        out.extend_from_slice(&DESIGNATED_KIND.to_be_bytes());
        // The index entry points at the requirement blob: the vector
        // header is magic + length + count + the 8-byte entry itself.
        out.extend_from_slice(&20_u32.to_be_bytes());
        out.extend_from_slice(&requirement);
        Ok(out)
    }

    /// Compiles the expression into its opcode form (no blob framing).
    fn write_to(&self, out: &mut Vec<u8>) -> SignResult<()> {
        let opcode: u32 = match self {
            Self::False => 0,
            Self::True => 1,
            Self::Identifier(_) => 2,
            Self::AnchorApple => 3,
            Self::AnchorCertificateHash { .. } => 4,
            Self::InfoKeyValueLegacy { .. } => 5,
            Self::And(..) => 6,
            Self::Or(..) => 7,
            Self::CodeDirectoryHash(_) => 8,
            Self::Not(_) => 9,
            Self::InfoPlistField { .. } => 10,
            Self::CertificateField { .. } => 11,
            Self::CertificateTrusted(_) => 12,
            Self::AnchorTrusted => 13,
            Self::CertificateGeneric { .. } => 14,
            Self::AnchorAppleGeneric => 15,
            Self::EntitlementsField { .. } => 16,
            Self::CertificatePolicy { .. } => 17,
            Self::NamedAnchor(_) => 18,
            Self::NamedCode(_) => 19,
            Self::Platform(_) => 20,
            Self::Notarized => 21,
            Self::CertificateFieldDate { .. } => 22,
            Self::LegacyDeveloperId => 23,
        };
        out.extend_from_slice(&opcode.to_be_bytes());
        match self {
            Self::False
            | Self::True
            | Self::AnchorApple
            | Self::AnchorAppleGeneric
            | Self::AnchorTrusted
            | Self::Notarized
            | Self::LegacyDeveloperId => {}
            Self::Identifier(value) => write_data(value.as_bytes(), out)?,
            Self::AnchorCertificateHash { slot, digest } => {
                out.extend_from_slice(&slot.to_be_bytes());
                write_data(digest, out)?;
            }
            Self::InfoKeyValueLegacy { key, value } => {
                write_data(key.as_bytes(), out)?;
                write_data(value.as_bytes(), out)?;
            }
            Self::And(first, second) | Self::Or(first, second) => {
                first.write_to(out)?;
                second.write_to(out)?;
            }
            Self::CodeDirectoryHash(digest) => write_data(digest, out)?,
            Self::Not(inner) => inner.write_to(out)?,
            Self::InfoPlistField { key, match_expr }
            | Self::EntitlementsField { key, match_expr } => {
                write_data(key.as_bytes(), out)?;
                match_expr.write_to(out)?;
            }
            Self::CertificateField {
                slot,
                field,
                match_expr,
            } => {
                out.extend_from_slice(&slot.to_be_bytes());
                write_data(field.as_bytes(), out)?;
                match_expr.write_to(out)?;
            }
            Self::CertificateTrusted(slot) => out.extend_from_slice(&slot.to_be_bytes()),
            Self::CertificateGeneric {
                slot,
                oid,
                match_expr,
            }
            | Self::CertificatePolicy {
                slot,
                oid,
                match_expr,
            }
            | Self::CertificateFieldDate {
                slot,
                oid,
                match_expr,
            } => {
                out.extend_from_slice(&slot.to_be_bytes());
                write_data(oid, out)?;
                match_expr.write_to(out)?;
            }
            Self::NamedAnchor(value) | Self::NamedCode(value) => {
                write_data(value.as_bytes(), out)?;
            }
            Self::Platform(value) => out.extend_from_slice(&value.to_be_bytes()),
        }
        Ok(())
    }

    /// Parses a compiled requirements blob back into its expression
    /// (the reader half of the seam: [`Self::blob`] and [`Self::parse_blob`]
    /// round-trip; the parse-back is the A3 golden's verification side).
    ///
    /// # Errors
    ///
    /// [`SignError::DesignatedRequirementInvalid`] when the blob framing
    /// or any opcode does not match the codesign requirement set.
    pub fn parse_blob(blob: &[u8]) -> SignResult<Self> {
        let invalid = |detail: String| SignError::DesignatedRequirementInvalid { detail };
        let Some(magic) = read_u32(blob) else {
            return Err(invalid("the requirements blob is truncated".to_owned()));
        };
        if magic != REQUIREMENTS_MAGIC {
            return Err(invalid(format!(
                "the blob magic {magic:#010x} is not a requirements vector"
            )));
        }
        let Some(count) = read_u32(&blob[8..]) else {
            return Err(invalid("the requirements blob carries no count".to_owned()));
        };
        if count != 1 {
            return Err(invalid(format!(
                "the requirements vector carries {count} entries; the designated \
                 requirement compiles to exactly one"
            )));
        }
        let Some(kind) = read_u32(&blob[12..]) else {
            return Err(invalid(
                "the requirements index entry is truncated".to_owned(),
            ));
        };
        if kind != DESIGNATED_KIND {
            return Err(invalid(format!(
                "the index entry kind {kind} is not the designated requirement"
            )));
        }
        let Some(offset) = read_u32(&blob[16..]) else {
            return Err(invalid(
                "the requirements index offset is truncated".to_owned(),
            ));
        };
        let requirement = blob
            .get(offset as usize..)
            .ok_or_else(|| invalid(format!("the index offset {offset} runs past the blob")))?;
        let Some(requirement_magic) = read_u32(requirement) else {
            return Err(invalid("the requirement blob is truncated".to_owned()));
        };
        if requirement_magic != REQUIREMENT_MAGIC {
            return Err(invalid(format!(
                "the requirement magic {requirement_magic:#010x} is not a requirement blob"
            )));
        }
        let Some(version) = read_u32(&requirement[8..]) else {
            return Err(invalid(
                "the requirement blob carries no version".to_owned(),
            ));
        };
        if version != REQUIREMENT_VERSION {
            return Err(invalid(format!(
                "the requirement version {version} is not the compiled version \
                 {REQUIREMENT_VERSION}"
            )));
        }
        let (parsed, rest) = Self::parse(&requirement[12..])?;
        if !rest.is_empty() {
            return Err(invalid(
                "the requirement blob carries trailing bytes after its expression".to_owned(),
            ));
        }
        Ok(parsed)
    }

    /// Parses one expression back out of compiled opcode bytes (the
    /// parse-back half of the A3 golden; the compiler's own inverse).
    fn parse(bytes: &[u8]) -> SignResult<(Self, &[u8])> {
        Self::parse_at(bytes, 0)
    }

    /// The depth-tracked expression reader: nested `and`/`or`/`not`
    /// clauses refuse once they cross [`MAX_EXPRESSION_DEPTH`].
    fn parse_at(bytes: &[u8], depth: u32) -> SignResult<(Self, &[u8])> {
        let invalid = |detail: String| SignError::DesignatedRequirementInvalid { detail };
        if depth > MAX_EXPRESSION_DEPTH {
            return Err(invalid(format!(
                "the requirement expression nests deeper than the {MAX_EXPRESSION_DEPTH}-level                  depth limit"
            )));
        }
        let Some(raw) = read_u32(bytes) else {
            return Err(invalid(
                "the expression is truncated before its opcode".to_owned(),
            ));
        };
        let opcode = raw & 0x00FF_FFFF;
        let rest = &bytes[4..];
        Self::parse_opcode(opcode, rest, &invalid, depth)
    }

    /// Parses the expression body carried after one decoded opcode (the
    /// dispatch half split out of `parse` to stay under the pedantic line
    /// budget; every arm keeps the exact refusal text of the merged form).
    fn parse_opcode<'a>(
        opcode: u32,
        bytes: &'a [u8],
        invalid: &dyn Fn(String) -> SignError,
        depth: u32,
    ) -> SignResult<(Self, &'a [u8])> {
        if opcode <= 11 {
            return Self::parse_opcode_low(opcode, bytes, invalid, depth);
        }
        Self::parse_opcode_high(opcode, bytes, invalid, depth)
    }

    /// Parses opcodes 0..=11 of the requirement grammar (the first half of
    /// the `parse_opcode` dispatch, from the false/true constants through
    /// the certificate-field clause).
    fn parse_opcode_low<'a>(
        opcode: u32,
        bytes: &'a [u8],
        invalid: &dyn Fn(String) -> SignError,
        depth: u32,
    ) -> SignResult<(Self, &'a [u8])> {
        let rest = bytes;
        let (expression, rest) = match opcode {
            0 => (Self::False, rest),
            1 => (Self::True, rest),
            2 => {
                let (value, rest) = read_data(rest)?;
                let value = String::from_utf8(value.to_vec())
                    .map_err(|error| invalid(format!("the identifier is not UTF-8: {error}")))?;
                (Self::Identifier(value), rest)
            }
            3 => (Self::AnchorApple, rest),
            4 => {
                let Some(slot_bytes) = rest.get(0..4) else {
                    return Err(invalid("the cdhash anchor is truncated".to_owned()));
                };
                let slot = i32::from_be_bytes(slot_bytes.try_into().expect("4 bytes"));
                let (digest, rest) = read_data(&rest[4..])?;
                (
                    Self::AnchorCertificateHash {
                        slot,
                        digest: digest.to_vec(),
                    },
                    rest,
                )
            }
            5 => {
                let (key, rest) = read_data(rest)?;
                let (value, rest) = read_data(rest)?;
                let key = utf8(key, "the legacy info key", &invalid)?;
                let value = utf8(value, "the legacy info value", &invalid)?;
                (Self::InfoKeyValueLegacy { key, value }, rest)
            }
            6 => {
                let (first, rest) = Self::parse_at(rest, depth + 1)?;
                let (second, rest) = Self::parse_at(rest, depth + 1)?;
                (Self::And(Box::new(first), Box::new(second)), rest)
            }
            7 => {
                let (first, rest) = Self::parse_at(rest, depth + 1)?;
                let (second, rest) = Self::parse_at(rest, depth + 1)?;
                (Self::Or(Box::new(first), Box::new(second)), rest)
            }
            8 => {
                let (digest, rest) = read_data(rest)?;
                (Self::CodeDirectoryHash(digest.to_vec()), rest)
            }
            9 => {
                let (inner, rest) = Self::parse_at(rest, depth + 1)?;
                (Self::Not(Box::new(inner)), rest)
            }
            10 => {
                let (key, rest) = read_data(rest)?;
                let (match_expr, rest) = MatchExpression::parse(rest)?;
                (
                    Self::InfoPlistField {
                        key: utf8(key, "the info key", &invalid)?,
                        match_expr,
                    },
                    rest,
                )
            }
            11 => {
                let (slot, field, match_expr, rest) = parse_slot_field_match(rest, &invalid)?;
                (
                    Self::CertificateField {
                        slot,
                        field,
                        match_expr,
                    },
                    rest,
                )
            }
            _ => unreachable!("parse_opcode routes 0..=11 to this half"),
        };
        Ok((expression, rest))
    }

    /// Parses opcodes 12..=23 of the requirement grammar (the second half
    /// of the `parse_opcode` dispatch, from the trusted-certificate clause
    /// through the legacy Developer ID marker, plus the unknown-opcode
    /// refusal).
    fn parse_opcode_high<'a>(
        opcode: u32,
        bytes: &'a [u8],
        invalid: &dyn Fn(String) -> SignError,
        _depth: u32,
    ) -> SignResult<(Self, &'a [u8])> {
        let rest = bytes;
        let (expression, rest) = match opcode {
            12 => {
                let Some(slot_bytes) = rest.get(0..4) else {
                    return Err(invalid(
                        "the trusted-certificate clause is truncated".to_owned(),
                    ));
                };
                (
                    Self::CertificateTrusted(i32::from_be_bytes(
                        slot_bytes.try_into().expect("4 bytes"),
                    )),
                    &rest[4..],
                )
            }
            13 => (Self::AnchorTrusted, rest),
            14 => {
                let (slot, oid, match_expr, rest) = parse_slot_oid_match(rest, &invalid)?;
                (
                    Self::CertificateGeneric {
                        slot,
                        oid,
                        match_expr,
                    },
                    rest,
                )
            }
            15 => (Self::AnchorAppleGeneric, rest),
            16 => {
                let (key, rest) = read_data(rest)?;
                let (match_expr, rest) = MatchExpression::parse(rest)?;
                (
                    Self::EntitlementsField {
                        key: utf8(key, "the entitlement key", &invalid)?,
                        match_expr,
                    },
                    rest,
                )
            }
            17 => {
                let (slot, oid, match_expr, rest) = parse_slot_oid_match(rest, &invalid)?;
                (
                    Self::CertificatePolicy {
                        slot,
                        oid,
                        match_expr,
                    },
                    rest,
                )
            }
            18 => {
                let (name, rest) = read_data(rest)?;
                (
                    Self::NamedAnchor(utf8(name, "the named anchor", &invalid)?),
                    rest,
                )
            }
            19 => {
                let (name, rest) = read_data(rest)?;
                (
                    Self::NamedCode(utf8(name, "the named code", &invalid)?),
                    rest,
                )
            }
            20 => {
                let Some(value) = read_u32(rest) else {
                    return Err(invalid("the platform clause is truncated".to_owned()));
                };
                (Self::Platform(value), &rest[4..])
            }
            21 => (Self::Notarized, rest),
            22 => {
                let (slot, oid, match_expr, rest) = parse_slot_oid_match(rest, &invalid)?;
                (
                    Self::CertificateFieldDate {
                        slot,
                        oid,
                        match_expr,
                    },
                    rest,
                )
            }
            23 => (Self::LegacyDeveloperId, rest),
            other => {
                return Err(invalid(format!(
                    "the opcode {other} is not in the codesign requirement set"
                )));
            }
        };
        Ok((expression, rest))
    }
}

impl MatchExpression {
    /// Writes the match opcode and its value payload.
    fn write_to(&self, out: &mut Vec<u8>) -> SignResult<()> {
        let opcode: u32 = match self {
            Self::Exists => 0,
            Self::Equal(_) => 1,
            Self::Contains(_) => 2,
            Self::BeginsWith(_) => 3,
            Self::EndsWith(_) => 4,
            Self::LessThan(_) => 5,
            Self::GreaterThan(_) => 6,
            Self::LessThanEqual(_) => 7,
            Self::GreaterThanEqual(_) => 8,
            Self::On(_) => 9,
            Self::Before(_) => 10,
            Self::After(_) => 11,
            Self::OnOrBefore(_) => 12,
            Self::OnOrAfter(_) => 13,
            Self::Absent => 14,
        };
        out.extend_from_slice(&opcode.to_be_bytes());
        match self {
            Self::Exists | Self::Absent => {}
            Self::Equal(value)
            | Self::Contains(value)
            | Self::BeginsWith(value)
            | Self::EndsWith(value)
            | Self::LessThan(value)
            | Self::GreaterThan(value)
            | Self::LessThanEqual(value)
            | Self::GreaterThanEqual(value) => write_data(value, out)?,
            Self::On(seconds)
            | Self::Before(seconds)
            | Self::After(seconds)
            | Self::OnOrBefore(seconds)
            | Self::OnOrAfter(seconds) => out.extend_from_slice(&seconds.to_be_bytes()),
        }
        Ok(())
    }

    /// Parses one match expression back from compiled bytes.
    fn parse(bytes: &[u8]) -> SignResult<(Self, &[u8])> {
        let invalid = |detail: String| SignError::DesignatedRequirementInvalid { detail };
        let Some(raw) = read_u32(bytes) else {
            return Err(invalid("the match expression is truncated".to_owned()));
        };
        let rest = &bytes[4..];
        Ok(match raw {
            0 => (Self::Exists, rest),
            1 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::Equal(value), rest)
            }
            2 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::Contains(value), rest)
            }
            3 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::BeginsWith(value), rest)
            }
            4 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::EndsWith(value), rest)
            }
            5 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::LessThan(value), rest)
            }
            6 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::GreaterThan(value), rest)
            }
            7 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::LessThanEqual(value), rest)
            }
            8 => {
                let (value, rest) = read_data_value(rest)?;
                (Self::GreaterThanEqual(value), rest)
            }
            9 => {
                let (seconds, rest) = read_timestamp(rest)?;
                (Self::On(seconds), rest)
            }
            10 => {
                let (seconds, rest) = read_timestamp(rest)?;
                (Self::Before(seconds), rest)
            }
            11 => {
                let (seconds, rest) = read_timestamp(rest)?;
                (Self::After(seconds), rest)
            }
            12 => {
                let (seconds, rest) = read_timestamp(rest)?;
                (Self::OnOrBefore(seconds), rest)
            }
            13 => {
                let (seconds, rest) = read_timestamp(rest)?;
                (Self::OnOrAfter(seconds), rest)
            }
            14 => (Self::Absent, rest),
            other => {
                return Err(invalid(format!(
                    "the match opcode {other} is not in the codesign match set"
                )));
            }
        })
    }
}

/// Reads one length-prefixed value payload as owned bytes.
fn read_data_value(bytes: &[u8]) -> SignResult<(Vec<u8>, &[u8])> {
    let (value, rest) = read_data(bytes)?;
    Ok((value.to_vec(), rest))
}

/// Reads one 4-byte timestamp payload (epoch seconds).
fn read_timestamp(bytes: &[u8]) -> SignResult<(u32, &[u8])> {
    let invalid = |detail: String| SignError::DesignatedRequirementInvalid { detail };
    let Some(seconds) = read_u32(bytes) else {
        return Err(invalid("the timestamp match is truncated".to_owned()));
    };
    Ok((seconds, &bytes[4..]))
}

/// Reads one big-endian `u32` at the front of `bytes`.
fn read_u32(bytes: &[u8]) -> Option<u32> {
    bytes
        .get(0..4)
        .map(|slice| u32::from_be_bytes(slice.try_into().expect("4 bytes")))
}

/// Reads one length-prefixed payload (4-byte length, bytes, zero padding
/// to the next 4-byte boundary — the codesign requirement framing).
fn read_data(bytes: &[u8]) -> SignResult<(&[u8], &[u8])> {
    let invalid = |detail: String| SignError::DesignatedRequirementInvalid { detail };
    let Some(length) = read_u32(bytes) else {
        return Err(invalid(
            "the payload is truncated before its length".to_owned(),
        ));
    };
    let start = 4_usize;
    let end = start + length as usize;
    let Some(content) = bytes.get(start..end) else {
        return Err(invalid(format!(
            "the payload declares {length} bytes beyond the blob"
        )));
    };
    let padded = end.div_ceil(4) * 4;
    let Some(rest) = bytes.get(padded..) else {
        return Err(invalid("the payload padding runs past the blob".to_owned()));
    };
    Ok((content, rest))
}

/// Writes one length-prefixed payload with zero padding to 4 bytes.
fn write_data(data: &[u8], out: &mut Vec<u8>) -> SignResult<()> {
    let length =
        u32::try_from(data.len()).map_err(|_| SignError::DesignatedRequirementInvalid {
            detail: "the payload exceeds the 32-bit requirement length".to_owned(),
        })?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(data);
    // Zero padding to the next 4-byte boundary (the codesign requirement
    // framing: every payload ends aligned).
    let pad = (4 - data.len() % 4) % 4;
    for _ in 0..pad {
        out.push(0);
    }
    Ok(())
}

/// The `u32` overflow refusal shared by the blob framing.
fn requirement_overflow(detail: &str) -> SignError {
    SignError::DesignatedRequirementInvalid {
        detail: detail.to_owned(),
    }
}

/// Decodes a UTF-8 payload or refuses.
fn utf8(bytes: &[u8], what: &str, invalid: &dyn Fn(String) -> SignError) -> SignResult<String> {
    String::from_utf8(bytes.to_vec())
        .map_err(|error| invalid(format!("{what} is not UTF-8: {error}")))
}

/// Parses `slot + field string + match` (the `CertificateField` shape).
fn parse_slot_field_match<'a>(
    rest: &'a [u8],
    invalid: &dyn Fn(String) -> SignError,
) -> SignResult<(i32, String, MatchExpression, &'a [u8])> {
    let Some(slot_bytes) = rest.get(0..4) else {
        return Err(invalid("the certificate clause is truncated".to_owned()));
    };
    let (field, rest) = read_data(&rest[4..])?;
    let (match_expr, rest) = MatchExpression::parse(rest)?;
    Ok((
        i32::from_be_bytes(slot_bytes.try_into().expect("4 bytes")),
        utf8(field, "the certificate field", invalid)?,
        match_expr,
        rest,
    ))
}

/// Parses `slot + OID + match` (the CertificateGeneric/Policy/Date shape).
fn parse_slot_oid_match<'a>(
    rest: &'a [u8],
    invalid: &dyn Fn(String) -> SignError,
) -> SignResult<(i32, Vec<u8>, MatchExpression, &'a [u8])> {
    let Some(slot_bytes) = rest.get(0..4) else {
        return Err(invalid("the certificate clause is truncated".to_owned()));
    };
    let (oid, rest) = read_data(&rest[4..])?;
    let (match_expr, rest) = MatchExpression::parse(rest)?;
    Ok((
        i32::from_be_bytes(slot_bytes.try_into().expect("4 bytes")),
        oid.to_vec(),
        match_expr,
        rest,
    ))
}

#[cfg(test)]
mod t1 {
    use super::*;

    /// T1: the compiled designated requirement parses back to the same
    /// expression tree (the compiler is its own inverse).
    #[test]
    fn t1_the_compiled_requirement_parses_back_to_the_same_tree() {
        for template in [
            DesignatedRequirementTemplate::DeveloperIdApplication,
            DesignatedRequirementTemplate::AppleDistribution,
        ] {
            let compiled =
                compiled_designated_requirement("dev.elcoosp.hello", template).expect("compiles");
            let blob = compiled.blob().expect("the blob compiles");
            // The framing: requirements magic, the designated kind.
            assert_eq!(&blob[0..4], &0xFADE_0C01_u32.to_be_bytes());
            assert_eq!(u32::from_be_bytes(blob[8..12].try_into().expect("4")), 1);
            assert_eq!(u32::from_be_bytes(blob[12..16].try_into().expect("4")), 3);
            // Parse back through the framing into the expression tree.
            let parsed = RequirementExpression::parse_blob(&blob).expect("parses back");
            assert_eq!(parsed, compiled, "the parse-back is the same tree");
        }
    }

    /// T1: an empty identifier refuses typed (`HBR-1412`).
    #[test]
    fn t1_an_empty_identifier_refuses_typed() {
        let error = compiled_designated_requirement(
            "",
            DesignatedRequirementTemplate::DeveloperIdApplication,
        )
        .expect_err("refused");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-1412",
            "the compile refusal is typed"
        );
    }
}
