//! The registry codegen (milestones/HM-06.md: "xtask codegen writes a
//! checked-in codes.rs (constants and message templates) with a drift
//! test"). The generator is a pure function of the registry text; the
//! drift test in `tests/diag.rs` pins `src/codes.rs` to its output, so
//! adding a code requires editing only the registry (HM-06 A1).

use serde::Deserialize;
use std::fmt::Write as _;

/// The generated `codes.rs` content: one `u16` constant and one message
/// template per registered code, names prefixed by the owning crate
/// (`hbr-fs` + `invalid_token` → `FS_INVALID_TOKEN`).
///
/// # Errors
///
/// Returns the detail string when the registry text fails to parse.
pub fn generate_codes(registry_text: &str) -> Result<String, String> {
    let file: RegistryFile =
        toml::from_str(registry_text).map_err(|error| format!("registry parse failed: {error}"))?;

    let mut out = String::from(
        "//! @generated from crates/hbr-diag/registry.toml — do not edit by hand.\n\
         //! Regenerate with `cargo xtask codegen`; the drift test in\n\
         //! `crates/hbr-diag/tests/diag.rs` pins this file to the registry\n\
         //! (HM-06 A1: adding a code requires editing only the registry).\n\n",
    );
    for entry in &file.diag {
        let raw = parse_raw(&entry.code).map_err(|error| format!("{}: {error}", entry.code))?;
        let constant = constant_name(&entry.crate_, &entry.name);
        let _ = writeln!(out, "/// `{}` message template.", entry.code);
        let _ = writeln!(out, "pub const {constant}: u16 = {raw};");
        let _ = writeln!(
            out,
            "/// The message template of `{}` from the registry.",
            entry.code
        );
        // Emit rustfmt-compatible wrapping so `cargo fmt --all --check`
        // (G0) and this generator agree byte-for-byte: a constant line the
        // default max_width (100) cannot fit gets the value moved onto an
        // indented continuation line — but only when the continuation
        // itself fits; an unbreakable string longer than the width stays
        // on the single line (rustfmt never splits a string literal).
        let message = format!("{:?}", entry.message);
        let plain = format!("pub const {constant}_MESSAGE: &str = {message};");
        let continuation_len = "    ".len() + message.chars().count() + ";".len();
        if plain.len() <= 100 || continuation_len > 100 {
            let _ = writeln!(out, "{plain}");
        } else {
            let _ = writeln!(out, "pub const {constant}_MESSAGE: &str =\n    {message};");
        }
        out.push('\n');
    }
    // Exactly one trailing newline: the drift test compares this text to
    // the checked-in file and rustfmt trims trailing blank lines.
    while out.ends_with("\n\n") {
        out.pop();
    }
    Ok(out)
}

/// Parses the 4-digit part of an `HBR-XXXX` code.
fn parse_raw(code: &str) -> Result<u16, String> {
    let digits = code
        .strip_prefix("HBR-")
        .ok_or_else(|| format!("missing HBR- prefix: {code}"))?;
    digits
        .parse::<u16>()
        .map_err(|_| format!("not four digits: {code}"))
}

/// The crate prefix for generated constants (`hbr-fs` → `FS`).
fn crate_prefix(crate_name: &str) -> String {
    crate_name
        .strip_prefix("hbr-")
        .unwrap_or(crate_name)
        .to_ascii_uppercase()
        .replace('-', "_")
}

/// The full constant name: `FS_INVALID_TOKEN`.
fn constant_name(crate_name: &str, name: &str) -> String {
    format!("{}_{}", crate_prefix(crate_name), name.to_ascii_uppercase())
}

#[derive(Deserialize)]
struct RegistryFile {
    #[serde(rename = "diag")]
    diag: Vec<EntryToml>,
}

#[derive(Deserialize)]
struct EntryToml {
    code: String,
    #[serde(rename = "crate")]
    crate_: String,
    name: String,
    message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_are_crate_prefixed_and_uppercase() {
        assert_eq!(crate_prefix("hbr-fs"), "FS");
        assert_eq!(crate_prefix("hbr-pbxproj"), "PBXPROJ");
        assert_eq!(crate_prefix("xtask"), "XTASK");
        assert_eq!(constant_name("hbr-fs", "invalid_token"), "FS_INVALID_TOKEN");
    }

    #[test]
    fn generate_emits_constants_for_a_mini_registry() {
        let text = r#"
schema = 1

[[diag]]
code = "HBR-0001"
name = "registry_invalid"
crate = "hbr-diag"
message = "diagnostic registry is invalid: {detail}"
remediation = "fix registry.toml"

[[block]]
crate = "hbr-diag"
first = "HBR-0001"
last = "HBR-0002"
"#;
        let generated = generate_codes(text).expect("mini registry parses");
        assert!(generated.contains("pub const DIAG_REGISTRY_INVALID: u16 = 1;"));
        assert!(generated.contains(r#""diagnostic registry is invalid: {detail}""#));
    }
}
