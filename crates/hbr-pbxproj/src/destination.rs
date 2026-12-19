//! The xcodebuild `-destination` specifier parser (HM-38 A3: "xcodebuild-
//! style -destination strings parse to `DestinationSpec`; unknown keys
//! produce a diagnostic").
//!
//! The grammar is the `key=value` comma-separated list xcodebuild accepts
//! ("option 'Destination' requires at least one parameter of the form
//! 'key=value'" is xcodebuild's own error for the empty case), with the
//! shell-friendly single-quoted form accepted and stripped. The mapped
//! keys are the documented specifier keys — `platform`, `variant`, `arch`,
//! `device`, `name`, `id`, `OS` (case-sensitive; the `OS:latest` rendering
//! is what xcodebuild prints) — plus the `generic/platform=<platform>`
//! class form, which must ride alone (mixing a generic class with device
//! selectors is contradictory data). Keys outside the set fail closed
//! with `HBR-0435` naming the key; a pair without `=`, an empty value, a
//! duplicate key or a malformed generic form fails closed with
//! `HBR-0436`. Values ride verbatim: platform values grow with every
//! Xcode release and the platform model (HM-66) owns the typed set — a
//! destination parser that refused unknown platform strings could not
//! stay compatible.

use hbr_model::DestinationSpec;

use crate::error::{PbxprojError, PbxprojResult};

/// Parses one destination specifier (the value of an xcodebuild
/// `-destination` argument, with or without the shell's single quotes).
///
/// # Errors
///
/// [`PbxprojError::DestinationKeyUnknown`] (`HBR-0435`) for a key outside
/// the mapped set; [`PbxprojError::DestinationValueInvalid`] (`HBR-0436`)
/// for an empty specifier, a pair without `=`, an empty value, a
/// duplicate key or `generic/platform` mixed with other pairs.
pub fn parse_destination(text: &str) -> PbxprojResult<DestinationSpec> {
    let trimmed = strip_quotes(text.trim());
    if trimmed.is_empty() {
        return Err(PbxprojError::DestinationValueInvalid {
            detail: "a destination specifier requires at least one key=value pair".to_owned(),
        });
    }
    let mut spec = DestinationSpec::default();
    let mut seen: Vec<String> = Vec::new();
    let mut pairs = trimmed.split(',').peekable();
    while let Some(raw_pair) = pairs.next() {
        let pair = raw_pair.trim();
        let Some((key, value)) = pair.split_once('=') else {
            return Err(PbxprojError::DestinationValueInvalid {
                detail: format!("the pair {pair:?} carries no `=` (the form is key=value)"),
            });
        };
        let key = key.trim();
        let value = value.trim();
        if value.is_empty() {
            return Err(PbxprojError::DestinationValueInvalid {
                detail: format!("the pair {key:?} carries an empty value"),
            });
        }
        if key == "generic/platform" {
            if seen.iter().any(|seen_key| seen_key == "generic/platform") {
                return Err(PbxprojError::DestinationValueInvalid {
                    detail: "the generic/platform pair repeats".to_owned(),
                });
            }
            if pairs.peek().is_some() || !seen.is_empty() {
                return Err(PbxprojError::DestinationValueInvalid {
                    detail: "the generic/platform form must ride alone".to_owned(),
                });
            }
            spec.generic = true;
            spec.platform = Some(value.to_owned());
            return Ok(spec);
        }
        let field = match key {
            "platform" => DestinationField::Platform,
            "variant" => DestinationField::Variant,
            "arch" => DestinationField::Arch,
            "device" => DestinationField::Device,
            "name" => DestinationField::Name,
            "id" => DestinationField::Id,
            "OS" => DestinationField::Os,
            other => {
                return Err(PbxprojError::DestinationKeyUnknown {
                    detail: format!(
                        "the destination key {other:?} is outside the mapped set (platform, \
                         variant, arch, device, name, id, OS, generic/platform)"
                    ),
                });
            }
        };
        if seen.iter().any(|seen_key| seen_key == key) {
            return Err(PbxprojError::DestinationValueInvalid {
                detail: format!("the key {key:?} repeats"),
            });
        }
        seen.push(key.to_owned());
        set_field(&mut spec, field, value.to_owned());
    }
    Ok(spec)
}

/// The mapped destination fields (the match-free writer the key loop
/// uses).
#[derive(Clone, Copy)]
enum DestinationField {
    /// `platform`.
    Platform,
    /// `variant`.
    Variant,
    /// `arch`.
    Arch,
    /// `device`.
    Device,
    /// `name`.
    Name,
    /// `id`.
    Id,
    /// `OS`.
    Os,
}

/// Writes one parsed value into the spec.
fn set_field(spec: &mut DestinationSpec, field: DestinationField, value: String) {
    match field {
        DestinationField::Platform => spec.platform = Some(value),
        DestinationField::Variant => spec.variant = Some(value),
        DestinationField::Arch => spec.arch = Some(value),
        DestinationField::Device => spec.device = Some(value),
        DestinationField::Name => spec.name = Some(value),
        DestinationField::Id => spec.id = Some(value),
        DestinationField::Os => spec.os = Some(value),
    }
}

/// Strips one layer of matching single quotes (the shell form:
/// `-destination 'platform=iOS,name=...'`).
fn strip_quotes(text: &str) -> &str {
    if text.len() >= 2 && text.starts_with('\'') && text.ends_with('\'') {
        &text[1..text.len() - 1]
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(error: &PbxprojError) -> String {
        error.diagnostic().code().to_string()
    }

    #[test]
    fn every_mapped_key_parses() {
        let spec = parse_destination("platform=iOS Simulator,name=iPhone 15,OS=latest")
            .expect("the canonical form parses");
        assert_eq!(spec.platform.as_deref(), Some("iOS Simulator"));
        assert_eq!(spec.name.as_deref(), Some("iPhone 15"));
        assert_eq!(spec.os.as_deref(), Some("latest"));
        let spec = parse_destination("id=ABC-123,device=MyDevice,arch=arm64")
            .expect("the identity form parses");
        assert_eq!(spec.id.as_deref(), Some("ABC-123"));
        assert_eq!(spec.device.as_deref(), Some("MyDevice"));
        assert_eq!(spec.arch.as_deref(), Some("arm64"));
        let spec = parse_destination("platform=macOS,variant=Mac Catalyst").expect("parses");
        assert_eq!(spec.variant.as_deref(), Some("Mac Catalyst"));
    }

    #[test]
    fn generic_form_rides_alone_and_renders_back() {
        let spec = parse_destination("generic/platform=iOS").expect("parses");
        assert!(spec.generic);
        assert_eq!(spec.render(), "generic/platform=iOS");
        let error = parse_destination("generic/platform=iOS,name=iPhone 15")
            .expect_err("mixing the generic form refuses");
        assert_eq!(code(&error), "HBR-0436");
    }

    #[test]
    fn unknown_keys_and_malformed_pairs_fail_closed() {
        let error = parse_destination("platform=iOS,bogus=1").expect_err("unknown key refuses");
        assert_eq!(code(&error), "HBR-0435");
        assert!(error.to_string().contains("bogus"), "{error} names the key");
        assert_eq!(
            code(&parse_destination("platform").expect_err("no = refuses")),
            "HBR-0436"
        );
        assert_eq!(
            code(&parse_destination("").expect_err("empty refuses")),
            "HBR-0436"
        );
        assert_eq!(
            code(&parse_destination("name=").expect_err("empty value refuses")),
            "HBR-0436"
        );
        assert_eq!(
            code(&parse_destination("OS=17.0,OS=latest").expect_err("duplicate key refuses")),
            "HBR-0436"
        );
    }

    #[test]
    fn quoted_forms_strip_one_layer() {
        let spec = parse_destination("'platform=iOS Simulator,name=iPhone 15'").expect("parses");
        assert_eq!(spec.name.as_deref(), Some("iPhone 15"));
        let spec = parse_destination("  platform=iOS Simulator  ").expect("whitespace trims");
        assert_eq!(spec.platform.as_deref(), Some("iOS Simulator"));
    }
}
