//! The HM-19 modifier set and its semantics, pinned to the open-source
//! Swift Build sources (`SWBMacro/MacroEvaluationProgram.swift`,
//! `SWBUtil/String.swift`; docs/adr/0016).

use crate::error::{ModelError, ModelResult};
use crate::settings::expansion::Expander;

/// A parsed operator clause of `$(NAME:op[:op=rhs]…)`: a retrieval
/// operator that transforms the value, or the `default=` replacement
/// operator that substitutes its right-hand side for an undefined or
/// empty value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Modifier {
    /// A retrieval operator (`:identifier`, `:base`, …).
    Retrieval(RetrievalOp),
    /// The `default=VALUE` replacement operator; the payload is the
    /// (itself expandable) right-hand side.
    Default(String),
}

/// The retrieval operators of the HM-19 documented set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetrievalOp {
    /// `:identifier` — legal C identifier (Swift Build `asLegalCIdentifier`).
    Identifier,
    /// `:c99extidentifier` — C99 extended identifier (`SwiftPM` mangling:
    /// digits are legal anywhere).
    C99ExtIdentifier,
    /// `:rfc1034identifier` — legal RFC 1034 label (dashes, no
    /// underscores or periods).
    Rfc1034Identifier,
    /// `:lower` — lowercase the value.
    Lower,
    /// `:upper` — uppercase the value.
    Upper,
    /// `:base` — the last path component without its suffix.
    Base,
    /// `:dir` — the directory part, with the trailing slash (`"./"` when
    /// there is none).
    Dir,
    /// `:file` — the last path component, with any suffix.
    File,
    /// `:suffix` — the extension with the leading dot (`""` when there is
    /// none).
    Suffix,
    /// `:standardizepath` — collapse duplicate separators and `.` and
    /// trailing separators (`..` is kept, matching Swift Build).
    StandardizePath,
    /// `:quote` — backslash-escape whitespace, quotes and backslashes
    /// (Swift Build `writeQuotedStringListRepresentation`), NOT
    /// quote-wrapping.
    Quote,
}

impl RetrievalOp {
    /// Parses a retrieval-operator name. Returns `None` for names outside
    /// the HM-19 set (the caller fails closed with `HBR-0413`).
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "identifier" => Some(Self::Identifier),
            "c99extidentifier" => Some(Self::C99ExtIdentifier),
            "rfc1034identifier" => Some(Self::Rfc1034Identifier),
            "lower" => Some(Self::Lower),
            "upper" => Some(Self::Upper),
            "base" => Some(Self::Base),
            "dir" => Some(Self::Dir),
            "file" => Some(Self::File),
            "suffix" => Some(Self::Suffix),
            "standardizepath" => Some(Self::StandardizePath),
            "quote" => Some(Self::Quote),
            _ => None,
        }
    }

    /// Applies the operator to a fully expanded value.
    pub(crate) fn apply(self, value: &str) -> String {
        match self {
            Self::Identifier => c_identifier(value),
            Self::C99ExtIdentifier => c99_extended_identifier(value),
            Self::Rfc1034Identifier => rfc1034_identifier(value),
            Self::Lower => value.to_lowercase(),
            Self::Upper => value.to_uppercase(),
            Self::Base => basename_without_suffix(value),
            Self::Dir => dirname_with_slash(value),
            Self::File => basename(value),
            Self::Suffix => file_suffix(value),
            Self::StandardizePath => standardize_path(value),
            Self::Quote => quote(value),
        }
    }
}

/// Parses the operator segments of one reference (`"identifier"`,
/// `"default=5.9"`), failing closed on anything outside the HM-19 set.
///
/// # Errors
///
/// [`crate::ModelError::SettingsModifierUnknown`] (`HBR-0413`) for an unknown
/// retrieval or replacement operator, per HM-19 A2; a replacement
/// operator other than `default=` is likewise rejected.
pub(crate) fn parse_modifier(segment: &str, reference: &str) -> ModelResult<Modifier> {
    if let Some((name, rhs)) = segment.split_once('=') {
        if name == "default" {
            return Ok(Modifier::Default(rhs.to_owned()));
        }
        return Err(ModelError::SettingsModifierUnknown {
            detail: format!(
                "{reference}: the replacement operator {name:?} is not part of the documented \
                 modifier set (only default=)"
            ),
        });
    }
    match RetrievalOp::from_name(segment) {
        Some(op) => Ok(Modifier::Retrieval(op)),
        None => Err(ModelError::SettingsModifierUnknown {
            detail: format!(
                "{reference}: {segment:?} is not one of the documented modifiers (identifier, \
                 c99extidentifier, rfc1034identifier, lower, upper, base, dir, file, suffix, \
                 standardizepath, quote, default=)"
            ),
        }),
    }
}

/// Expands and applies the parsed modifiers left-to-right. The expander
/// reference is needed because a `default=` right-hand side is itself an
/// expandable template.
pub(crate) fn apply_modifiers(
    expander: &Expander<'_>,
    mut value: String,
    modifiers: &[Modifier],
    chain: &mut Vec<String>,
    current: Option<(&str, usize)>,
    depth: usize,
) -> ModelResult<String> {
    for modifier in modifiers {
        match modifier {
            Modifier::Retrieval(op) => value = op.apply(&value),
            Modifier::Default(rhs) => {
                if value.is_empty() {
                    value = expander.expand_template(rhs, chain, current, depth)?;
                }
            }
        }
    }
    Ok(value)
}

/// Swift Build `asLegalCIdentifier`: keep `[A-Za-z_]`, keep digits except
/// a leading one, replace everything else with `_`.
fn c_identifier(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        out.push(match ch {
            'a'..='z' | 'A'..='Z' | '_' => ch,
            '0'..='9' if index > 0 => ch,
            _ => '_',
        });
    }
    out
}

/// Swift Build `mangledToC99ExtendedIdentifier` (the `SwiftPM` mangling):
/// keep `[A-Za-z0-9_]` (digits anywhere, unlike `identifier`), replace
/// everything else with `_`; non-empty input stays non-empty.
fn c99_extended_identifier(value: &str) -> String {
    value
        .chars()
        .map(|ch| match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => ch,
            _ => '_',
        })
        .collect()
}

/// The Swift module name derived from a SwiftPM/Xcode target or product
/// name (`SwiftPM` `spm_mangledToC99ExtendedIdentifier` plus the Swift
/// identifier rules): every character outside `[A-Za-z0-9_]` becomes `_`,
/// a leading digit is prefixed with `_`, and an empty name becomes `_`.
/// A name that is already a valid identifier passes through unchanged.
#[must_use]
pub fn swift_module_name(value: &str) -> String {
    let mut out = c99_extended_identifier(value);
    if out.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        out.insert(0, '_');
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// Swift Build `asLegalRfc1034Identifier`: keep `[A-Za-z-]`, keep digits
/// except a leading one, replace everything else — including underscores
/// and periods — with `-`.
fn rfc1034_identifier(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        out.push(match ch {
            'a'..='z' | 'A'..='Z' | '-' => ch,
            '0'..='9' if index > 0 => ch,
            _ => '-',
        });
    }
    out
}

/// Swift Build `Path.basename`: the last `/`-separated component.
fn basename(value: &str) -> String {
    value.rsplit('/').next().unwrap_or_default().to_owned()
}

/// Swift Build `Path.fileSuffix`: the extension with the leading dot.
fn file_suffix(value: &str) -> String {
    let name = basename(value);
    match name.rfind('.') {
        // A dotfile ("~/.hidden") has no suffix: the dot is at the start.
        Some(index) if index > 0 => name[index..].to_owned(),
        _ => String::new(),
    }
}

/// Swift Build `Path.basenameWithoutSuffix`.
fn basename_without_suffix(value: &str) -> String {
    let name = basename(value);
    match name.rfind('.') {
        Some(index) if index > 0 => name[..index].to_owned(),
        _ => name,
    }
}

/// Swift Build `Path.dirname` plus the trailing slash the retrieval
/// operator appends (`"./"` when the dirname is empty).
fn dirname_with_slash(value: &str) -> String {
    match value.rfind('/') {
        None => "./".to_owned(),
        Some(0) => "/".to_owned(),
        Some(index) => value[..=index].to_owned(),
    }
}

/// Swift Build `Path.normalize(removeDotDotFromRelativePath: false)`:
/// collapse duplicate separators, drop `.` components and trailing
/// separators; `..` components are kept.
fn standardize_path(value: &str) -> String {
    let absolute = value.starts_with('/');
    let kept: Vec<&str> = value
        .split('/')
        .filter(|component| !component.is_empty() && *component != ".")
        .collect();
    if kept.is_empty() {
        return if absolute {
            "/".to_owned()
        } else {
            ".".to_owned()
        };
    }
    let joined = kept.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Swift Build `writeQuotedStringListRepresentation`: backslash-escape
/// whitespace, quotes and backslashes; an empty value becomes `""`.
fn quote(value: &str) -> String {
    if value.is_empty() {
        return "\"\"".to_owned();
    }
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\\' | '"' | '\'') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_modifiers_follow_swift_build() {
        assert_eq!(RetrievalOp::Dir.apply("Products/Hello.app"), "Products/");
        assert_eq!(RetrievalOp::Dir.apply("Hello.app"), "./");
        assert_eq!(RetrievalOp::Dir.apply("/x"), "/");
        assert_eq!(RetrievalOp::File.apply("Products/Hello.app"), "Hello.app");
        assert_eq!(RetrievalOp::Base.apply("Products/Hello.app"), "Hello");
        assert_eq!(RetrievalOp::Suffix.apply("a.tar.gz"), ".gz");
        assert_eq!(RetrievalOp::Suffix.apply("Hello"), "");
        assert_eq!(RetrievalOp::Base.apply(".hidden"), ".hidden");
    }

    #[test]
    fn identifier_rules_pin_the_leading_digit() {
        // A leading digit is not a legal C identifier start: identifier
        // replaces it, c99extidentifier (SwiftPM mangling) keeps it.
        assert_eq!(c_identifier("9th Street"), "_th_Street");
        assert_eq!(c99_extended_identifier("9th Street"), "9th_Street");
        assert_eq!(rfc1034_identifier("Hello_App.x"), "Hello-App-x");
    }

    #[test]
    fn quote_escapes_instead_of_wrapping() {
        assert_eq!(quote("Hello App"), "Hello\\ App");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a\"b"), "a\\\"b");
    }
}
