//! The `hobereau explain` command (HM-31; ROADMAP A.10): the long-form
//! text for a registered diagnostic code — the code, its stable name,
//! its owning crate and the message/remediation templates from the
//! append-only registry (`crates/hbr-diag/registry.toml`). An unknown
//! but well-formed code is `HBR-0909`; malformed code text is a usage
//! error (exit 2, the `HBR-0905` surface rule).

use hbr_diag::{Code, registry};

use crate::error::{CliError, CliResult};

/// Parses `HBR-xxxx` (exactly four digits) into its numeric code.
///
/// # Errors
///
/// [`CliError::Usage`] when the text is not an `HBR-xxxx` code.
fn parse_code(text: &str) -> CliResult<u16> {
    let invalid = || CliError::Usage {
        detail: format!("{text} is not an HBR-xxxx diagnostic code"),
    };
    let digits = text.strip_prefix("HBR-").ok_or_else(invalid)?;
    if digits.len() != 4 || !digits.chars().all(|digit| digit.is_ascii_digit()) {
        return Err(invalid());
    }
    digits.parse::<u16>().map_err(|_| invalid())
}

/// `hobereau explain <CODE>` (HM-31 scope): the long-form documentation
/// of one registered diagnostic — `{command, code, name, crate, message,
/// remediation}` read straight from the append-only registry, so the
/// output and the compiler-rendered diagnostics can never drift apart.
///
/// # Errors
///
/// [`CliError::Usage`] for malformed code text (exit 2);
/// [`CliError::ExplainUnknownCode`] (`HBR-0909`) for a well-formed code
/// the registry does not carry (exit 1).
pub fn explain(code_text: &str) -> CliResult<serde_json::Value> {
    let numeric = parse_code(code_text)?;
    let code = Code::new(numeric);
    let Some(entry) = registry().entry(code) else {
        return Err(CliError::ExplainUnknownCode {
            code: format!("HBR-{numeric:04}"),
        });
    };
    Ok(serde_json::json!({
        "command": "explain",
        "code": format!("HBR-{numeric:04}"),
        "name": entry.name(),
        "crate": entry.crate_name(),
        "message": entry.message(),
        "remediation": entry.remediation(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `HBR-0903` parses; malformed texts (missing prefix, wrong digit
    /// count, non-digits) are usage errors.
    #[test]
    fn code_text_parsing_is_strict() {
        assert_eq!(parse_code("HBR-0903").expect("canonical form"), 903);
        assert!(parse_code("0903").is_err(), "the prefix is required");
        assert!(parse_code("HBR-903").is_err(), "four digits required");
        assert!(parse_code("HBR-09x3").is_err(), "digits only");
        assert!(parse_code("HBR-09030").is_err(), "exactly four digits");
    }

    /// A registered code explains with its registry fields; an
    /// unregistered but well-formed code is `HBR-0909` (exit 1).
    #[test]
    fn explain_maps_the_registry_entry() {
        let value = explain("HBR-0903").expect("registered code");
        assert_eq!(value["command"], "explain");
        assert_eq!(value["code"], "HBR-0903");
        assert_eq!(value["name"], "verify_mirror");
        assert_eq!(value["crate"], "hbr-cli");
        assert!(
            value["remediation"]
                .as_str()
                .expect("remediation")
                .starts_with("the scratch mirror"),
            "the registry's remediation rides through"
        );
        let error = explain("HBR-9999").expect_err("unregistered");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0909");
        assert_eq!(error.exit_code(), 1);
        assert_eq!(
            explain("nope").expect_err("malformed").exit_code(),
            2,
            "malformed code text is a usage error"
        );
    }
}
