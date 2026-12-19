//! The append-only diagnostic registry (docs/ARCHITECTURE.md §8;
//! milestones/HM-06.md: blocks are data, no crate name is hard-coded).

use std::str::FromStr;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::code::Code;
use crate::diagnostic::Diagnostic;
use crate::error::DiagError;

/// The registry file schema version. Bump only when the registry layout
/// itself changes in a breaking way; codes are append-only across versions.
const SUPPORTED_SCHEMA: u32 = 1;

/// One declared ownership block: `crate` may register codes from `first`
/// to `last` (inclusive). The crate-to-block table lives entirely in the
/// registry file — HM-06 A3.
#[derive(Debug, Clone)]
pub struct Block {
    /// The owning crate.
    pub crate_name: String,
    /// First code the crate may register (inclusive).
    pub first: u16,
    /// Last code the crate may register (inclusive).
    pub last: u16,
}

/// The validated diagnostic registry. Entries are strictly ascending by code
/// (append-only order), unique, and each code sits inside one of its owner
/// crate's declared blocks.
#[derive(Debug)]
pub struct Registry {
    entries: Vec<RegistryEntry>,
    blocks: Vec<Block>,
}

/// One registry row: a code, its owning crate, a codegen constant name, and
/// the message/remediation templates documented for it.
#[derive(Debug)]
pub struct RegistryEntry {
    code: Code,
    crate_name: String,
    name: String,
    message: String,
    remediation: String,
}

/// The maximum registry document size the loader accepts (HM-118 A2): a
/// larger document refuses with the typed [`DiagError::Registry`] before
/// the TOML pass.
const MAX_REGISTRY_BYTES: usize = 16 * 1024 * 1024;

impl Registry {
    /// Loads and validates a registry from its TOML text.
    ///
    /// Validation enforces the §8 contract: canonical `HBR-XXXX` codes,
    /// strictly ascending unique order (append-only), the declared schema
    /// version, non-empty templates and names, and codes inside one of the
    /// owner crate's declared `[[block]]` ranges.
    ///
    /// # Errors
    ///
    /// Returns [`DiagError::Registry`] (`HBR-0001`) with a detail context
    /// describing the first violated rule.
    pub fn load(text: &str) -> Result<Registry, DiagError> {
        // HM-118 A2: the registry document is parsed from a repo file that
        // may be anything a checkout carries; a document over the parse
        // limit refuses typed before the TOML pass.
        if text.len() > MAX_REGISTRY_BYTES {
            return Err(DiagError::Registry(format!(
                "the registry is {} bytes over the {MAX_REGISTRY_BYTES}-byte parse limit",
                text.len() - MAX_REGISTRY_BYTES
            )));
        }
        let file: RegistryFile = toml::from_str(text)
            .map_err(|e| DiagError::Registry(format!("TOML parse failed: {e}")))?;
        if file.schema != SUPPORTED_SCHEMA {
            return Err(DiagError::Registry(format!(
                "unsupported schema {} (expected {SUPPORTED_SCHEMA})",
                file.schema
            )));
        }

        let mut entries = Vec::with_capacity(file.diag.len());
        for (index, raw) in file.diag.into_iter().enumerate() {
            entries.push(RegistryEntry::from_toml(raw, index)?);
        }
        let mut blocks = Vec::with_capacity(file.block.len());
        for (index, raw) in file.block.into_iter().enumerate() {
            blocks.push(Block::from_toml(raw, index)?);
        }

        let registry = Registry { entries, blocks };
        registry.validate()?;
        Ok(registry)
    }

    /// The validated entries, strictly ascending by code.
    #[must_use]
    pub fn entries(&self) -> &[RegistryEntry] {
        &self.entries
    }

    /// The declared ownership blocks, in registry order.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The declared block ranges of `crate_name`, read from the registry
    /// data itself (HM-06 A3: no crate name is hard-coded in hbr-diag).
    #[must_use]
    pub fn blocks_for(&self, crate_name: &str) -> Vec<(u16, u16)> {
        self.blocks
            .iter()
            .filter(|block| block.crate_name == crate_name)
            .map(|block| (block.first, block.last))
            .collect()
    }

    /// The registry entry for `code`, if registered.
    #[must_use]
    pub fn entry(&self, code: Code) -> Option<&RegistryEntry> {
        self.entries.iter().find(|entry| entry.code() == &code)
    }

    fn validate(&self) -> Result<(), DiagError> {
        let mut prev: Option<Code> = None;
        for entry in &self.entries {
            let code = entry.code();
            if let Some(prev) = prev {
                if code == &prev {
                    return Err(DiagError::Registry(format!("duplicate code {code}")));
                }
                if code < &prev {
                    return Err(DiagError::Registry(format!(
                        "code {code} breaks the ascending append-only order (previous {prev})"
                    )));
                }
            }
            let owned = self.blocks.iter().any(|block| {
                block.crate_name == entry.crate_name
                    && code.raw() >= block.first
                    && code.raw() <= block.last
            });
            if !owned {
                return Err(DiagError::Registry(format!(
                    "code {code} is outside the declared blocks of {}",
                    entry.crate_name
                )));
            }
            prev = Some(*code);
        }
        Ok(())
    }
}

impl RegistryEntry {
    fn from_toml(raw: EntryToml, index: usize) -> Result<RegistryEntry, DiagError> {
        let code = Code::from_str(&raw.code).map_err(|e| {
            DiagError::Registry(format!("entry {index}: {}", e.diagnostic().message()))
        })?;
        for (label, value) in [("message", &raw.message), ("remediation", &raw.remediation)] {
            if value.trim().is_empty() {
                return Err(DiagError::Registry(format!(
                    "entry {index} ({code}): empty {label} template"
                )));
            }
        }
        if raw.name.trim().is_empty()
            || !raw
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(DiagError::Registry(format!(
                "entry {index} ({code}): name must be lowercase `snake_case` for codegen \
                 constants"
            )));
        }
        Ok(RegistryEntry {
            code,
            crate_name: raw.crate_,
            name: raw.name,
            message: raw.message,
            remediation: raw.remediation,
        })
    }

    /// The stable code of this entry.
    #[must_use]
    pub const fn code(&self) -> &Code {
        &self.code
    }

    /// The crate that owns the code and emits the diagnostic.
    #[must_use]
    pub fn crate_name(&self) -> &str {
        &self.crate_name
    }

    /// The codegen constant name (lowercase `snake_case`, crate-prefixed
    /// by the generator).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The documented message template for the code.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The documented remediation template for the code.
    #[must_use]
    pub fn remediation(&self) -> &str {
        &self.remediation
    }
}

impl Block {
    fn from_toml(raw: BlockToml, index: usize) -> Result<Block, DiagError> {
        let first = Code::from_str(&raw.first).map_err(|e| {
            DiagError::Registry(format!("block {index}: {}", e.diagnostic().message()))
        })?;
        let last = Code::from_str(&raw.last).map_err(|e| {
            DiagError::Registry(format!("block {index}: {}", e.diagnostic().message()))
        })?;
        if first.raw() > last.raw() {
            return Err(DiagError::Registry(format!(
                "block {index} ({}): first {} exceeds last {}",
                raw.crate_,
                first.raw(),
                last.raw()
            )));
        }
        Ok(Block {
            crate_name: raw.crate_,
            first: first.raw(),
            last: last.raw(),
        })
    }
}

#[derive(Deserialize)]
struct RegistryFile {
    schema: u32,
    #[serde(rename = "diag")]
    diag: Vec<EntryToml>,
    #[serde(rename = "block", default)]
    block: Vec<BlockToml>,
}

#[derive(Deserialize)]
struct EntryToml {
    code: String,
    name: String,
    #[serde(rename = "crate")]
    crate_: String,
    message: String,
    remediation: String,
}

#[derive(Deserialize)]
struct BlockToml {
    #[serde(rename = "crate")]
    crate_: String,
    first: String,
    last: String,
}

/// The embedded append-only registry, parsed and validated once.
///
/// # Panics
///
/// Panics if the compile-time-embedded `registry.toml` fails validation.
/// That is a build-time defect of this crate, never a runtime condition.
#[must_use]
pub fn registry() -> &'static Registry {
    static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
        Registry::load(include_str!("../registry.toml"))
            .expect("embedded registry.toml must validate")
    });
    &REGISTRY
}

/// Substitutes brace placeholders in `template` from `args`. Every
/// placeholder must be covered; unknown placeholders are an error, never a
/// silent brace leak.
fn render_template(template: &str, args: &[(&str, &str)]) -> Result<String, DiagError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return Err(DiagError::Registry(format!(
                "template has an unclosed placeholder: {template}"
            )));
        };
        let key = &after[..close];
        let value = args.iter().find(|(name, _)| *name == key).map(|(_, v)| *v);
        match value {
            Some(value) => out.push_str(value),
            None => {
                return Err(DiagError::Registry(format!(
                    "template placeholder has no argument (template: {template}, key: {key})"
                )));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

impl Diagnostic {
    /// Renders a diagnostic from the registry's own templates
    /// (milestones/HM-06.md: `Diagnostic::from_registry(code,args)`): the
    /// message and remediation come from `registry.toml`, the `args` fill
    /// the placeholder braces and land in the context.
    ///
    /// # Errors
    ///
    /// [`DiagError::Registry`] when the code is unregistered or a
    /// placeholder has no argument.
    pub fn from_registry(code: Code, args: &[(&str, &str)]) -> Result<Diagnostic, DiagError> {
        let Some(entry) = registry().entry(code) else {
            return Err(DiagError::Registry(format!("unregistered code {code}")));
        };
        let message = render_template(entry.message(), args)?;
        let mut diagnostic = Diagnostic::new(code, message, entry.remediation())
            .with_context("origin", entry.crate_name().to_owned());
        for (name, value) in args {
            diagnostic = diagnostic.with_context((*name).to_owned(), (*value).to_owned());
        }
        Ok(diagnostic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_registry_loads() {
        let registry = registry();
        assert!(registry.entries().len() >= 2, "diag codes exist");
        assert_eq!(registry.entries()[0].code().to_string(), "HBR-0001");
        assert_eq!(registry.entries()[0].crate_name(), "hbr-diag");
        assert_eq!(registry.entries()[0].name(), "registry_invalid");
    }

    #[test]
    fn blocks_are_read_from_the_registry_data() {
        let registry = registry();
        let fs_blocks = registry.blocks_for("hbr-fs");
        assert_eq!(fs_blocks, vec![(3, 99)], "hbr-fs owns HBR-0003..HBR-0099");
        assert_eq!(registry.blocks_for("hbr-nope"), [] as [(u16, u16); 0]);
        assert!(
            registry.blocks().len() >= 15,
            "every active crate has a block"
        );
    }

    #[test]
    fn templates_render_and_missing_args_are_errors() {
        let rendered = render_template(
            "path token is not repo-relative: {token}",
            &[("token", "x")],
        )
        .expect("arg covers the placeholder");
        assert_eq!(rendered, "path token is not repo-relative: x");
        let error =
            render_template("path token is not repo-relative: {token}", &[]).expect_err("no arg");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");
        let error = render_template("broken {", &[]).expect_err("unclosed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");
    }

    #[test]
    fn unknown_schema_is_rejected() {
        let text = embedded().replace("schema = 1", "schema = 99");
        let error = Registry::load(&text).expect_err("schema mismatch must fail");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");
    }

    fn embedded() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/registry.toml"))
            .expect("registry.toml is embedded next to the manifest")
    }
}
