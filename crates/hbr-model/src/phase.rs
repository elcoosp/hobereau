//! The typed build-phase records (HM-37): per-file settings, copy-files
//! destinations, shell-script phases and build rules that the importers
//! lower INTO and the graph/compile/bundle crates consume.
//!
//! The records are payload data: they describe WHAT a phase would do so
//! the plan and dumps can carry it, never HOW it executes. Execution is
//! gated: [`ScriptPhase::ensure_execution_allowed`] and
//! [`ScriptRule::ensure_execution_allowed`] fail closed with `HBR-0419`
//! unless the record is trusted, and nothing in this crate trusts a
//! record yet — the sandbox and trust model arrives with HM-52
//! (`hbr-trust`).

use std::collections::BTreeMap;

use crate::error::{ModelError, ModelResult};

/// The payload of one ordered [`crate::BuildPhase`] beyond its kind and
/// inputs (HM-37). `Plain` covers the phases that carry only inputs; the
/// other variants carry the phase's typed detail. The set is additive:
/// resource compilers and richer destinations extend it (HM-72+).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhasePayload {
    /// Only the ordered inputs (resources; unadorned phases).
    Plain,
    /// Per-file settings keyed by the input's resolved path (sources
    /// `COMPILER_FLAGS`/`ATTRIBUTES`, header attributes, framework
    /// linkage).
    Files(BTreeMap<String, FileSettings>),
    /// A copy-files destination plus the ordered inputs.
    Copy(CopyDestination),
    /// A shell script phase (typed; execution gated to HM-52).
    Script(ScriptPhase),
}

/// The per-file settings of one build file (`PBXBuildFile.settings`),
/// keyed in the payload by the input's resolved path (HM-37 scope:
/// sources `COMPILER_FLAGS`/`ATTRIBUTES`, headers public/private/project,
/// frameworks weak/required).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSettings {
    /// The verbatim `COMPILER_FLAGS` value (sources build files).
    pub compiler_flags: Option<String>,
    /// The `ATTRIBUTES` values in document order (`Public`, `Private`,
    /// `Project`, `Weak`); unknown attributes are recorded verbatim, the
    /// typed accessors below decide what they mean.
    pub attributes: Vec<String>,
}

/// The visibility one header build file lowers to (HM-37 scope:
/// "Headers (public/private/project)"; Xcode's default is project).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderVisibility {
    /// `ATTRIBUTES` carries `Public`: shipped in the header map
    /// consumers can import.
    Public,
    /// `ATTRIBUTES` carries `Private`: shipped in a private header map.
    Private,
    /// No `Public`/`Private` attribute (or an explicit `Project`): the
    /// header stays inside the module.
    Project,
}

/// The linkage one framework build file lowers to (HM-37 scope:
/// "Frameworks (weak/required)"; Xcode's default is required).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    /// No `Weak` attribute: the framework must be present at load.
    Required,
    /// `ATTRIBUTES` carries `Weak`: the framework may be absent at load.
    Weak,
}

impl FileSettings {
    /// The header visibility the attributes lower to: `Public` wins, then
    /// `Private`, everything else is project (Xcode's default).
    #[must_use]
    pub fn header_visibility(&self) -> HeaderVisibility {
        if self
            .attributes
            .iter()
            .any(|attribute| attribute == "Public")
        {
            HeaderVisibility::Public
        } else if self
            .attributes
            .iter()
            .any(|attribute| attribute == "Private")
        {
            HeaderVisibility::Private
        } else {
            HeaderVisibility::Project
        }
    }

    /// The framework linkage the attributes lower to: `Weak` attributes
    /// weaken the link, everything else stays required.
    #[must_use]
    pub fn linkage(&self) -> Linkage {
        if self.attributes.iter().any(|attribute| attribute == "Weak") {
            Linkage::Weak
        } else {
            Linkage::Required
        }
    }
}

/// The bundle-relative destination of one copy-files phase (HM-37 A4:
/// "Copy-files destinations map to bundle-relative tokens"). The token is
/// the canonical name the bundle crate consumes; `subpath` is the
/// phase's `dstPath` verbatim (possibly empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyDestination {
    /// The canonical bundle-relative destination token.
    pub token: CopyToken,
    /// The `dstPath` verbatim (`""` for the destination root).
    pub subpath: String,
}

/// The bundle-relative copy destinations (HM-37 A4). The names follow the
/// `.app` bundle layout the bundle crate assembles; the dstSubfolderSpec
/// integer mapping lives with the importers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyToken {
    /// The bundle wrapper root (`dstSubfolderSpec = 1`).
    Wrapper,
    /// Inside the wrapper's executables directory (`6`).
    Executables,
    /// The bundle resources (`7`, Xcode's default).
    Resources,
    /// The embedded frameworks (`10`).
    Frameworks,
    /// Shared frameworks (`11`).
    SharedFrameworks,
    /// Shared support (`12`).
    SharedSupport,
    /// Plug-ins (`13`).
    PlugIns,
    /// Java resources (`15`).
    JavaResources,
    /// The build products directory (`16`), outside the bundle itself.
    ProductsDirectory,
    /// An absolute path (`0`); never bundle-relative, refused by the
    /// hermetic importers that need one.
    Absolute,
}

impl CopyToken {
    /// The canonical lowercase-kebab name (`"frameworks"`,
    /// `"shared-frameworks"`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            CopyToken::Wrapper => "wrapper",
            CopyToken::Executables => "executables",
            CopyToken::Resources => "resources",
            CopyToken::Frameworks => "frameworks",
            CopyToken::SharedFrameworks => "shared-frameworks",
            CopyToken::SharedSupport => "shared-support",
            CopyToken::PlugIns => "plugins",
            CopyToken::JavaResources => "java-resources",
            CopyToken::ProductsDirectory => "products-directory",
            CopyToken::Absolute => "absolute",
        }
    }
}

impl std::fmt::Display for CopyToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One shell script build phase (`PBXShellScriptBuildPhase`), lowered
/// into a typed record (HM-37 A2). The record never executes here: the
/// trust model (HM-52) decides, and
/// [`ScriptPhase::ensure_execution_allowed`] fails closed until it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptPhase {
    /// The phase's `name` (Xcode's editor label).
    pub name: Option<String>,
    /// The `shellScript` body, verbatim.
    pub shell_script: String,
    /// The `inputPaths` in document order.
    pub input_paths: Vec<String>,
    /// The `outputPaths` in document order.
    pub output_paths: Vec<String>,
    /// The `inputFileLists` path, when the phase uses `.xcfilelist` inputs.
    pub input_file_lists: Option<String>,
    /// The `outputFileLists` path, when the phase uses `.xcfilelist`
    /// outputs.
    pub output_file_lists: Option<String>,
    /// `runOnlyForDeploymentPostprocessing`: the phase runs only for
    /// install/archive builds.
    pub run_only_for_deployment_postprocessing: bool,
    /// `alwaysOutOfDate`: Xcode's "run without consulting its outputs'
    /// freshness" attribute. The trust model honors it by never consulting
    /// or filling the action cache for such a phase (HM-52 scope:
    /// "alwaysOutOfDate never cached").
    pub always_out_of_date: bool,
    /// Whether a trust decision (HM-52) cleared this script. Importers
    /// lower it `false`; the executor sets it after a
    /// [`crate::ScriptPhase::ensure_execution_allowed`] pass.
    pub trusted: bool,
}

impl ScriptPhase {
    /// The execution gate (HM-37 A2: "rejected with an HBR code unless
    /// trusted (HM-52)"): an untrusted script phase refuses with
    /// `HBR-0419`. Executors call this before running the script; the
    /// trust model (HM-52) is what can ever make it pass.
    ///
    /// # Errors
    ///
    /// [`ModelError::ScriptUntrusted`] (`HBR-0419`) while `trusted` is
    /// `false` — the state every importer lowers today.
    pub fn ensure_execution_allowed(&self) -> ModelResult<()> {
        if self.trusted {
            return Ok(());
        }
        Err(ModelError::ScriptUntrusted {
            detail: match &self.name {
                Some(name) => format!("the shell script phase {name:?} is not trusted"),
                None => "a shell script phase is not trusted".to_owned(),
            },
        })
    }
}

/// One build rule (`PBXBuildRule`), lowered into a typed record (HM-37
/// scope: "build rules into typed `ScriptRule`"). Like [`ScriptPhase`]
/// the record describes, never executes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRule {
    /// The rule's `name` (Xcode's editor label).
    pub name: Option<String>,
    /// The `compilerSpec` identifier (the shell-script rule is
    /// `com.apple.xcode.tools.shell.compiler`).
    pub compiler_spec: String,
    /// The `fileType` the rule applies to (a UTI or a `pattern.` form).
    pub file_type: Option<String>,
    /// The `filePatterns` glob the rule matches.
    pub file_patterns: Option<String>,
    /// The `script` body of a shell-script rule.
    pub script: Option<String>,
    /// The `inputFiles` in document order.
    pub input_files: Vec<String>,
    /// The `outputFiles` in document order.
    pub output_files: Vec<String>,
    /// Whether a trust decision (HM-52) cleared this rule. Nothing sets
    /// it today; importers lower it `false`.
    pub trusted: bool,
}

impl ScriptRule {
    /// The execution gate for build rules: the same fail-closed refusal
    /// as [`ScriptPhase::ensure_execution_allowed`], with `HBR-0419`.
    ///
    /// # Errors
    ///
    /// [`ModelError::ScriptUntrusted`] (`HBR-0419`) while `trusted` is
    /// `false` — the state every importer lowers today.
    pub fn ensure_execution_allowed(&self) -> ModelResult<()> {
        if self.trusted {
            return Ok(());
        }
        Err(ModelError::ScriptUntrusted {
            detail: match &self.name {
                Some(name) => format!("the build rule {name:?} is not trusted"),
                None => "a build rule is not trusted".to_owned(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_tokens_render_the_canonical_names() {
        assert_eq!(CopyToken::Wrapper.as_str(), "wrapper");
        assert_eq!(CopyToken::Frameworks.as_str(), "frameworks");
        assert_eq!(CopyToken::SharedFrameworks.as_str(), "shared-frameworks");
        assert_eq!(CopyToken::PlugIns.as_str(), "plugins");
        assert_eq!(CopyToken::ProductsDirectory.as_str(), "products-directory");
    }

    #[test]
    fn file_settings_type_the_xcode_attribute_defaults() {
        let public = FileSettings {
            compiler_flags: None,
            attributes: vec!["Public".to_owned()],
        };
        assert_eq!(public.header_visibility(), HeaderVisibility::Public);
        assert_eq!(public.linkage(), Linkage::Required);
        let private = FileSettings {
            compiler_flags: None,
            attributes: vec!["Private".to_owned()],
        };
        assert_eq!(private.header_visibility(), HeaderVisibility::Private);
        let weak = FileSettings {
            compiler_flags: Some("-fobjc-arc".to_owned()),
            attributes: vec!["Weak".to_owned()],
        };
        assert_eq!(weak.linkage(), Linkage::Weak);
        assert_eq!(weak.header_visibility(), HeaderVisibility::Project);
        let unadorned = FileSettings::default();
        assert_eq!(unadorned.header_visibility(), HeaderVisibility::Project);
        assert_eq!(unadorned.linkage(), Linkage::Required);
    }

    #[test]
    fn untrusted_records_refuse_with_the_registered_code() {
        let script = ScriptPhase {
            name: Some("Gen".to_owned()),
            shell_script: "echo hi\n".to_owned(),
            input_paths: Vec::new(),
            output_paths: Vec::new(),
            input_file_lists: None,
            output_file_lists: None,
            run_only_for_deployment_postprocessing: false,
            always_out_of_date: false,
            trusted: false,
        };
        let error = script
            .ensure_execution_allowed()
            .expect_err("untrusted refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0419");

        let rule = ScriptRule {
            name: None,
            compiler_spec: "com.apple.xcode.tools.shell.compiler".to_owned(),
            file_type: None,
            file_patterns: None,
            script: None,
            input_files: Vec::new(),
            output_files: Vec::new(),
            trusted: false,
        };
        let error = rule
            .ensure_execution_allowed()
            .expect_err("untrusted refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0419");

        let trusted = ScriptPhase {
            trusted: true,
            ..script
        };
        assert!(trusted.ensure_execution_allowed().is_ok());
    }
}
