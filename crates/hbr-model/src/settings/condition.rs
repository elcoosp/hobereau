//! Conditional settings keys (`KEY[sdk=pattern][arch=pattern]`, HM-19):
//! parsing, `fnmatch()`-style matching and the specificity rule.

use std::fmt::Write;

use crate::error::{ModelError, ModelResult};

/// The condition parameters a setting key may constrain (HM-19 scope:
/// `KEY[sdk=iphoneos*][arch=arm64]`; the platform model widens with
/// HM-66, which may add parameters).
pub(crate) const CONDITION_PARAMS: [&str; 3] = ["sdk", "arch", "platform"];

/// One parsed condition of a conditional key: the parameter it constrains
/// and the `fnmatch()`-style pattern (`*` and `?`) the value must match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Condition {
    /// The constrained parameter (`"sdk"`, `"arch"`).
    pub param: String,
    /// The fnmatch-style pattern (`"macosx"`, `"iphoneos*"`, `"arm6?"`).
    pub pattern: String,
}

/// Splits a settings key into its plain name and its conditions.
/// `KEY` → `(KEY, [])`; `KEY[sdk=macosx][arch=arm64]` → `(KEY, [..])`.
///
/// # Errors
///
/// [`crate::ModelError::SettingsConditionInvalid`] (`HBR-0415`) for a malformed
/// key: an unclosed bracket, an empty condition, a missing `=`, an empty
/// pattern, or a condition parameter outside [`CONDITION_PARAMS`].
pub(crate) fn parse_key(key: &str) -> ModelResult<(String, Vec<Condition>)> {
    let Some(open) = key.find('[') else {
        return Ok((key.to_owned(), Vec::new()));
    };
    let name = key[..open].to_owned();
    let mut conditions = Vec::new();
    let mut rest = &key[open..];
    while let Some(relative_open) = rest.find('[') {
        let Some(relative_close) = rest[relative_open..].find(']') else {
            return Err(ModelError::SettingsConditionInvalid {
                detail: format!("unclosed condition bracket in key {key:?}"),
            });
        };
        let body = &rest[relative_open + 1..relative_open + relative_close];
        rest = &rest[relative_open + relative_close + 1..];
        conditions.push(parse_condition(key, body)?);
    }
    if !rest.is_empty() {
        return Err(ModelError::SettingsConditionInvalid {
            detail: format!("trailing text {rest:?} after the conditions of key {key:?}"),
        });
    }
    Ok((name, conditions))
}

/// Parses one bracket body (`"sdk=macosx"`) into a [`Condition`].
fn parse_condition(key: &str, body: &str) -> ModelResult<Condition> {
    let Some((param, pattern)) = body.split_once('=') else {
        return Err(ModelError::SettingsConditionInvalid {
            detail: format!("condition {body:?} of key {key:?} is missing '='"),
        });
    };
    if !CONDITION_PARAMS.contains(&param) {
        return Err(ModelError::SettingsConditionInvalid {
            detail: format!(
                "condition parameter {param:?} of key {key:?} is not one of {}",
                CONDITION_PARAMS.join(", ")
            ),
        });
    }
    if pattern.is_empty() {
        return Err(ModelError::SettingsConditionInvalid {
            detail: format!("condition {param:?} of key {key:?} has an empty pattern"),
        });
    }
    Ok(Condition {
        param: param.to_owned(),
        pattern: pattern.to_owned(),
    })
}

/// The `sdk`/`arch`/`platform` values conditions match against (`None`
/// = the parameter is absent for this evaluation; a missing value
/// matches only the `*` pattern, mirroring Swift Build's
/// `MacroCondition`).
pub(crate) type ConditionValues<'a> = [(&'a str, Option<&'a str>); 3];

/// `fnmatch()`-style matching with the `*` (any sequence) and `?` (any
/// single character) wildcards; everything else is literal.
pub(crate) fn glob_match(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let value: Vec<char> = value.chars().collect();
    glob_iter(&pattern, &value)
}

/// The backtracking matcher behind [`glob_match`].
fn glob_iter(pattern: &[char], value: &[char]) -> bool {
    match (pattern.first(), value.first()) {
        (None, _) => value.is_empty(),
        (Some('*'), _) => {
            // `*` matches the empty sequence or consumes one character.
            glob_iter(&pattern[1..], value)
                || (!value.is_empty() && glob_iter(pattern, &value[1..]))
        }
        (Some('?'), Some(_)) => glob_iter(&pattern[1..], &value[1..]),
        (Some(p), Some(v)) if p == v => glob_iter(&pattern[1..], &value[1..]),
        _ => false,
    }
}

impl Condition {
    /// True when this condition matches `values`: the parameter must be
    /// present and match the pattern, or absent and the pattern must be
    /// `*` (Swift Build `MacroCondition.evaluate`).
    pub(crate) fn matches(&self, values: &ConditionValues<'_>) -> bool {
        let Some((_, value)) = values.iter().find(|(param, _)| *param == self.param) else {
            return false;
        };
        match value {
            Some(value) => glob_match(&self.pattern, value),
            // A missing value matches only the "match anything" pattern.
            None => self.pattern == "*",
        }
    }

    /// True when every condition matches.
    pub(crate) fn all_match(conditions: &[Condition], values: &ConditionValues<'_>) -> bool {
        conditions.iter().all(|condition| condition.matches(values))
    }

    /// The canonical rendering used for the deterministic tie-break:
    /// conditions sorted by `(param, pattern)` and joined in bracket form.
    pub(crate) fn canonical(conditions: &[Condition]) -> String {
        let mut sorted: Vec<&Condition> = conditions.iter().collect();
        sorted.sort_by(|a, b| (&a.param, &a.pattern).cmp(&(&b.param, &b.pattern)));
        sorted.iter().fold(String::new(), |mut out, condition| {
            let _ = write!(out, "[{}={}]", condition.param, condition.pattern);
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(param: &str, pattern: &str) -> Condition {
        Condition {
            param: param.to_owned(),
            pattern: pattern.to_owned(),
        }
    }

    #[test]
    fn plain_keys_parse_without_conditions() {
        let (name, conditions) = parse_key("FLAGS").expect("parses");
        assert_eq!(name, "FLAGS");
        assert_eq!(conditions, Vec::new());
    }

    #[test]
    fn conditional_keys_parse_their_conditions() {
        let (name, conditions) = parse_key("KEY[sdk=iphoneos*][arch=arm64]").expect("parses");
        assert_eq!(name, "KEY");
        assert_eq!(
            conditions,
            vec![cond("sdk", "iphoneos*"), cond("arch", "arm64")]
        );
    }

    #[test]
    fn malformed_keys_fail_closed() {
        for key in [
            "KEY[sdk=macosx",
            "KEY[bogus=x]",
            "KEY[sdk=]",
            "KEY[sdk]",
            "KEY[sdk=x]tail",
        ] {
            assert!(
                parse_key(key).is_err(),
                "{key} must fail closed with HBR-0415"
            );
        }
    }

    #[test]
    fn glob_wildcards_match_like_fnmatch() {
        assert!(glob_match("*", "macosx"));
        assert!(glob_match("iphoneos*", "iphoneos15"));
        assert!(glob_match("arm6?", "arm64"));
        assert!(!glob_match("arm6?", "arm6"));
        assert!(!glob_match("macosx", "iphoneos"));
        assert!(glob_match("", ""));
    }

    #[test]
    fn canonical_orders_conditions_deterministically() {
        let conditions = [cond("sdk", "m*"), cond("arch", "arm64")];
        assert_eq!(Condition::canonical(&conditions), "[arch=arm64][sdk=m*]");
    }
}
