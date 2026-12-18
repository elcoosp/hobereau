//! The `hbr-plugin` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2201`…`HBR-2210`, the append-only registry's `hbr-plugin` block,
//! HM-112).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-2201`: a `[plugins.*]` declaration is invalid.
    pub const PLUGIN_MANIFEST_INVALID: u16 = 2201;
    /// `HBR-2202`: the binary's digest differs from the pinned digest (A1).
    pub const PLUGIN_DIGEST_MISMATCH: u16 = 2202;
    /// `HBR-2203`: the plugin speaks a different protocol version (A3).
    pub const PLUGIN_PROTOCOL_VERSION: u16 = 2203;
    /// `HBR-2204`: an action needs a capability the declaration does not grant.
    pub const PLUGIN_CAPABILITY_UNGRANTED: u16 = 2204;
    /// `HBR-2205`: a remote plugin url — hobereau never auto-downloads.
    pub const PLUGIN_URL_REFUSED: u16 = 2205;
    /// `HBR-2206`: a plugin response does not match the protocol schema.
    pub const PLUGIN_OUTPUT_INVALID: u16 = 2206;
    /// `HBR-2207`: a plugin run failed through the driver seam.
    pub const PLUGIN_RUN_FAILED: u16 = 2207;
    /// `HBR-2208`: a declaration carries no pinned digest.
    pub const PLUGIN_DIGEST_REQUIRED: u16 = 2208;
    /// `HBR-2209`: a plugin failed a conformance check (the SDK harness).
    pub const PLUGIN_CONFORMANCE_FAILED: u16 = 2209;
    /// `HBR-2210`: a declared action input is unreadable at key time.
    pub const PLUGIN_INPUT_UNREADABLE: u16 = 2210;
}

/// Errors raised by `hbr-plugin` while parsing declarations, verifying
/// digests, negotiating the protocol, performing actions and running the
/// conformance harness. Every variant maps to a registered HBR code via
/// [`PluginError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PluginError {
    /// A `[plugins.*]` declaration (or a plugin response field) violates
    /// the documented shape: an unknown capability word, a duplicate
    /// plugin name, a non-object table, a malformed action entry.
    #[error("plugin declaration is invalid: {detail}")]
    ManifestInvalid {
        /// The refusal reason.
        detail: String,
    },
    /// The plugin binary's actual digest differs from the pinned digest
    /// (HM-112 A1): the host refuses before any spawn.
    #[error("plugin {plugin} binary digest {actual} differs from the pinned digest {expected}")]
    DigestMismatch {
        /// The plugin's name, as declared.
        plugin: String,
        /// The digest the declaration pins.
        expected: String,
        /// The digest the binary actually carries.
        actual: String,
    },
    /// The plugin answered the `initialize` handshake with a protocol
    /// version this build does not speak (HM-112 A3): fail closed with
    /// the fix in the remediation.
    #[error(
        "plugin {plugin} speaks protocol version {plugin_version}; this build speaks version {host_version}"
    )]
    ProtocolVersion {
        /// The plugin's name, as declared.
        plugin: String,
        /// The version the plugin answered with.
        plugin_version: String,
        /// The version this host speaks ([`crate::protocol::PROTOCOL_VERSION`]).
        host_version: String,
    },
    /// An action needs a capability the declaration does not grant: the
    /// grant list in `hobereau.toml` is the user-side trust decision.
    #[error(
        "plugin {plugin} was invoked for capability {capability} but the declaration grants {declared}"
    )]
    CapabilityUngranted {
        /// The plugin's name, as declared.
        plugin: String,
        /// The requested capability word.
        capability: String,
        /// The granted capability words, joined.
        declared: String,
    },
    /// The declaration's url is remote: hobereau never auto-downloads
    /// plugins — the user vendors the binary and pins its digest.
    #[error("plugin {plugin} url {url} is remote; hobereau never auto-downloads plugins")]
    UrlRefused {
        /// The plugin's name, as declared.
        plugin: String,
        /// The refused url.
        url: String,
    },
    /// A plugin response does not match the protocol schema: malformed
    /// JSON, a missing `result`, an undeclared output path, an output
    /// without content, a non-object envelope.
    #[error("plugin {plugin} output does not match the plugin protocol schema: {detail}")]
    OutputInvalid {
        /// The plugin's name, as declared.
        plugin: String,
        /// The refusal reason.
        detail: String,
    },
    /// A plugin run failed through the [`hbr_exec::ToolDriver`] seam: a
    /// non-zero exit, a JSON-RPC error result, or a spawn-level refusal.
    #[error("plugin {plugin} failed with exit {exit}: {detail}")]
    RunFailed {
        /// The plugin's name, as declared.
        plugin: String,
        /// The observed exit status (`-1` when none was observed).
        exit: i32,
        /// The captured stderr tail, the JSON-RPC error message, or the
        /// driver's refusal text.
        detail: String,
    },
    /// A `[plugins.*]` declaration carries no pinned digest: fail closed —
    /// a plugin without a digest is never trusted to run.
    #[error("plugin {plugin} declares no digest")]
    DigestRequired {
        /// The plugin's name, as declared.
        plugin: String,
    },
    /// A plugin failed a conformance check (`hbr-plugin-sdk` harness).
    #[error("plugin failed conformance check {check}: {detail}")]
    ConformanceFailed {
        /// The failed check's name (`hello-ok`, `protocol-version-match`,
        /// …).
        check: String,
        /// What the check observed.
        detail: String,
    },
    /// A declared action input does not exist (or is unreadable) when the
    /// action's key is built: the key must carry real input digests.
    #[error("declared input {path} of plugin {plugin} is unreadable: {detail}")]
    InputUnreadable {
        /// The unread input, as declared.
        path: String,
        /// The plugin's name, as declared.
        plugin: String,
        /// The underlying error text.
        detail: String,
    },
}

impl PluginError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-2201` declaration invalid, `HBR-2202` digest mismatch,
    /// `HBR-2203` protocol version, `HBR-2204` capability ungranted,
    /// `HBR-2205` remote url refused, `HBR-2206` output schema,
    /// `HBR-2207` run failed, `HBR-2208` digest required,
    /// `HBR-2209` conformance failed, `HBR-2210` input unreadable.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            PluginError::ManifestInvalid { detail } => (
                codes::PLUGIN_MANIFEST_INVALID,
                format!("plugin declaration is invalid: {detail}"),
                "fix the [plugins.*] table against the documented shape: one table per \
                 plugin with url, digest and capabilities, and one actions.<name> \
                 sub-table per action with capability, inputs and outputs",
            ),
            PluginError::DigestMismatch {
                plugin,
                expected,
                actual,
            } => (
                codes::PLUGIN_DIGEST_MISMATCH,
                format!(
                    "plugin {plugin} binary digest {actual} differs from the pinned digest {expected}"
                ),
                "re-pin the digest to the binary you audited with the plugin add command, \
                 or restore the audited binary; a changed digest means the bytes changed",
            ),
            PluginError::ProtocolVersion {
                plugin,
                plugin_version,
                host_version,
            } => (
                codes::PLUGIN_PROTOCOL_VERSION,
                format!(
                    "plugin {plugin} speaks protocol version {plugin_version}; this build speaks version {host_version}"
                ),
                "rebuild the plugin against the protocol version this host speaks, or pin \
                 the plugin to a release that speaks it; the version rides the initialize \
                 handshake on every run",
            ),
            PluginError::CapabilityUngranted {
                plugin,
                capability,
                declared,
            } => (
                codes::PLUGIN_CAPABILITY_UNGRANTED,
                format!(
                    "plugin {plugin} was invoked for capability {capability} but the declaration grants {declared}"
                ),
                "add the capability to the plugin's capabilities list in hobereau.toml, or \
                 remove the action that needs it; grants are the user-side trust decision",
            ),
            PluginError::UrlRefused { plugin, url } => (
                codes::PLUGIN_URL_REFUSED,
                format!(
                    "plugin {plugin} url {url} is remote; hobereau never auto-downloads plugins"
                ),
                "download and audit the plugin yourself, place the binary in the worktree \
                 or point url at a file:// path, then pin its digest",
            ),
            PluginError::OutputInvalid { plugin, detail } => (
                codes::PLUGIN_OUTPUT_INVALID,
                format!(
                    "plugin {plugin} output does not match the plugin protocol schema: {detail}"
                ),
                "check the plugin emits one JSON-RPC response object per invocation with \
                 result.outputs entries carrying only declared paths and a content or \
                 content_base64 field",
            ),
            PluginError::RunFailed {
                plugin,
                exit,
                detail,
            } => (
                codes::PLUGIN_RUN_FAILED,
                format!("plugin {plugin} failed with exit {exit}: {detail}"),
                "read the captured stdout and stderr of the run; run the plugin outside \
                 the build to see its full output",
            ),
            PluginError::DigestRequired { plugin } => (
                codes::PLUGIN_DIGEST_REQUIRED,
                format!("plugin {plugin} declares no digest"),
                "pin the plugin's digest with the plugin add command; a plugin without a \
                 pinned digest never runs",
            ),
            PluginError::ConformanceFailed { check, detail } => (
                codes::PLUGIN_CONFORMANCE_FAILED,
                format!("plugin failed conformance check {check}: {detail}"),
                "run the harness again after fixing the plugin; every check names the \
                 protocol exchange that failed",
            ),
            PluginError::InputUnreadable {
                path,
                plugin,
                detail,
            } => (
                codes::PLUGIN_INPUT_UNREADABLE,
                format!("declared input {path} of plugin {plugin} is unreadable: {detail}"),
                "the declared input must exist when the action keys; check the action's \
                 inputs against the worktree",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The result alias for `hbr-plugin` operations.
pub type PluginResult<T> = Result<T, PluginError>;
