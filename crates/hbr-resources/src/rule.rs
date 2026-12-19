//! The `ResourceRule` registry (HM-72 scope: "`ResourceRule` {match,
//! tool or native engine, outputs} registry"): the data-driven mapping from
//! input file shapes to engines and outputs. A rule matches a filename
//! suffix (the longest declared suffix wins); its engine is either a
//! native in-process compiler ([`NativeEngine`]) or a delegated tool
//! ([`ToolEngine`], data only — the delegation wrappers land with
//! HM-73+, and a tool rule asked to compile refuses typed per the FENCE
//! "No `actool`/`ibtool`").

use crate::error::{ResourceError, ResourceResult};

/// The native in-process compilers this milestone ships (A4: they spawn
/// no tool and run on Linux).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeEngine {
    /// The `.xcstrings` string-catalog compiler (per-locale
    /// `.strings`/`.stringsdict` outputs).
    Catalog,
    /// The deterministic XML→binary plist compiler.
    Plist,
    /// The old-style `.strings` compiler (binary `.strings` output);
    /// `InfoPlist.strings` rides the same engine.
    Strings,
    /// The `.stringsdict` compiler (validated plural entries, binary
    /// output).
    Stringsdict,
    /// The `.xcprivacy` privacy-manifest validator.
    Privacy,
}

impl NativeEngine {
    /// The engine's registry name (one word, the action-key setting).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::Plist => "plist",
            Self::Strings => "strings",
            Self::Stringsdict => "stringsdict",
            Self::Privacy => "privacy",
        }
    }

    /// The engine version that rides the action state key.
    #[must_use]
    pub const fn version(&self) -> &'static str {
        match self {
            Self::Catalog => crate::catalog::CATALOG_ENGINE_VERSION,
            Self::Plist => crate::plist::PLIST_ENGINE_VERSION,
            Self::Strings => crate::strings::STRINGS_ENGINE_VERSION,
            Self::Stringsdict => crate::strings::STRINGSDICT_ENGINE_VERSION,
            Self::Privacy => crate::privacy::PRIVACY_ENGINE_VERSION,
        }
    }
}

/// The delegated-tool engine, as data: the tool the delegation runs and
/// the argument shape. Since HM-73 a rule naming `actool` compiles
/// through the [`crate::assets::compile_asset_catalog`] wrapper when the
/// consult carries a driver ([`crate::compile_resources_with_driver`]);
/// every other tool refuses typed ([`ResourceError::EngineUnsupported`],
/// `HBR-1315`) until its delegation milestone wires the wrapper — a
/// silent fake run is a defect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolEngine {
    /// The tool name (`ibtool`), never a path.
    pub tool: String,
    /// The delegation's argument shape, as data.
    pub argv: Vec<String>,
}

/// The engine a rule dispatches to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// A native in-process compiler (A4).
    Native(NativeEngine),
    /// A delegated tool (actool compiles through the HM-73 wrapper; the
    /// other tools refuse until their delegation milestone).
    Tool(ToolEngine),
}

impl Engine {
    /// The engine's registry name (the tool's name for delegated rules).
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Self::Native(engine) => engine.name().to_owned(),
            Self::Tool(tool) => tool.tool.clone(),
        }
    }
}

/// One declared output of a rule: the output suffix (appended to the
/// input token for the single-output engines) and whether the bytes are
/// binary. Catalog rules emit their per-locale layout instead of a
/// suffix — the `output` name still rides the action key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceOutputPlan {
    /// The output name (a suffix such as `compiled`).
    pub output: String,
    /// Whether the output bytes are binary (a plist) or text (a report).
    pub binary: bool,
}

/// A resource rule: which inputs match (a filename suffix), which engine
/// compiles them and what outputs the compile declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRule {
    /// The matched filename suffix (`.strings`), longest match wins.
    pub matches: String,
    /// The engine the rule dispatches to.
    pub engine: Engine,
    /// The declared outputs.
    pub outputs: Vec<ResourceOutputPlan>,
}

impl ResourceRule {
    /// Declares and validates one rule (HBR-1301): the match suffix
    /// starts with a dot and is longer than it, at least one output is
    /// declared, a tool engine names its tool and carries the argv shape.
    ///
    /// # Errors
    ///
    /// [`ResourceError::RuleInvalid`] on any structural refusal.
    pub fn new(
        matches: impl Into<String>,
        engine: Engine,
        outputs: Vec<ResourceOutputPlan>,
    ) -> ResourceResult<Self> {
        let matches = matches.into();
        let rule_name = || matches.clone();
        // A suffix is a filename tail: it contains a dot (the extension
        // or a compound tail such as `InfoPlist.strings`) and never a
        // path separator.
        if matches.is_empty() || !matches.contains('.') || matches.contains('/') {
            return Err(ResourceError::RuleInvalid {
                rule: rule_name(),
                detail: "the match suffix must contain a dot (a filename tail such as \
                         `.strings` or `InfoPlist.strings`) and never a path separator"
                    .to_owned(),
            });
        }
        if outputs.is_empty() {
            return Err(ResourceError::RuleInvalid {
                rule: rule_name(),
                detail: "the rule declares no outputs".to_owned(),
            });
        }
        for plan in &outputs {
            if plan.output.is_empty() {
                return Err(ResourceError::RuleInvalid {
                    rule: rule_name(),
                    detail: "an output plan carries an empty output name".to_owned(),
                });
            }
        }
        if let Engine::Tool(tool) = &engine
            && (tool.tool.is_empty() || tool.tool.contains('/'))
        {
            return Err(ResourceError::RuleInvalid {
                rule: rule_name(),
                detail: "a tool engine names the tool, never a path".to_owned(),
            });
        }
        Ok(Self {
            matches,
            engine,
            outputs,
        })
    }
}

/// The rule registry: validated rules with longest-suffix-first lookup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceRuleSet {
    rules: Vec<ResourceRule>,
}

impl ResourceRuleSet {
    /// Builds and validates the registry (HBR-1301): duplicate suffixes
    /// refuse — ambiguity is a defect, not a pick-one.
    ///
    /// # Errors
    ///
    /// [`ResourceError::RuleInvalid`] when any rule is invalid or two
    /// rules match the same suffix.
    pub fn new(rules: Vec<ResourceRule>) -> ResourceResult<Self> {
        let mut seen = std::collections::BTreeSet::new();
        for rule in &rules {
            if !seen.insert(rule.matches.clone()) {
                return Err(ResourceError::RuleInvalid {
                    rule: rule.matches.clone(),
                    detail: "two rules match the same suffix".to_owned(),
                });
            }
        }
        // Longest suffix first: `InfoPlist.strings` wins over `.strings`.
        let mut rules = rules;
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.matches.len()));
        Ok(Self { rules })
    }

    /// The rule that matches `input` (by filename suffix), if any.
    #[must_use]
    pub fn rule_for(&self, input: &str) -> Option<&ResourceRule> {
        let name = input.rsplit('/').next().unwrap_or(input);
        self.rules
            .iter()
            .find(|rule| name.len() >= rule.matches.len() && name.ends_with(&rule.matches))
    }

    /// The declared rules (longest-suffix-first order).
    #[must_use]
    pub fn rules(&self) -> &[ResourceRule] {
        &self.rules
    }
}
