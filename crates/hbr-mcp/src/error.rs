//! The `hbr-mcp` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2401`..`HBR-2410` from HM-108; the codes are appended to the
//! registry's hbr-mcp block, never reused).

use hbr_diag::{Code, Diagnostic};

/// The crate's result alias.
pub type McpResult<T> = Result<T, McpError>;

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-2401`: the MCP/JSON-RPC envelope is malformed.
    pub const PROTOCOL_INVALID: u16 = 2401;
    /// `HBR-2402`: a write-capable tool was not enabled in `[mcp] allow`.
    pub const TOOL_DENIED: u16 = 2402;
    /// `HBR-2403`: the named tool is not served.
    pub const TOOL_UNKNOWN: u16 = 2403;
    /// `HBR-2404`: a path argument escapes the workspace sandbox.
    pub const PATH_OUTSIDE_ROOT: u16 = 2404;
    /// `HBR-2405`: the journal resource does not read.
    pub const JOURNAL_UNREADABLE: u16 = 2405;
    /// `HBR-2406`: no device or simulator answers the device seam.
    pub const DEVICE_UNAVAILABLE: u16 = 2406;
    /// `HBR-2407`: the build failed to launch (the underlying diagnostic
    /// rides the detail).
    pub const BUILD_LAUNCH_FAILED: u16 = 2407;
    /// `HBR-2408`: `.hobereau/mcp.toml` is malformed (fail closed).
    pub const CONFIG_INVALID: u16 = 2408;
    /// `HBR-2409`: the tool input fails its declared schema.
    pub const PARAMS_INVALID: u16 = 2409;
    /// `HBR-2410`: the resource URI names nothing served.
    pub const RESOURCE_UNKNOWN: u16 = 2410;
}

/// Everything the MCP surface can refuse, mapped into the registry's
/// `HBR-24xx` block on [`McpError::diagnostic`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum McpError {
    /// The envelope is not a JSON-RPC 2.0 request/notification or the
    /// params of a served method are structurally invalid.
    #[error("the MCP envelope is malformed: {detail}")]
    ProtocolInvalid {
        /// The malformed-shape text.
        detail: String,
    },
    /// A write-capable tool was attempted while `[mcp] allow` does not
    /// name it (A2: the typed denial, never a silent no-op).
    #[error("the write-capable tool {tool} is not enabled: {detail}")]
    ToolDenied {
        /// The tool name as attempted.
        tool: String,
        /// The denial text (names the config document and key).
        detail: String,
    },
    /// `tools/call` named a tool the server does not serve.
    #[error("the named tool is not served: {detail}")]
    ToolUnknown {
        /// The unknown tool name.
        detail: String,
    },
    /// A path argument resolved outside the workspace root (the
    /// repo-only sandbox).
    #[error("the path escapes the workspace sandbox: {detail}")]
    PathOutsideRoot {
        /// The offending path as requested.
        detail: String,
    },
    /// The journal resource does not read (missing or corrupt; the
    /// tolerant-reader contract still refuses hard on a corrupt line).
    #[error("the journal is unreadable: {detail}")]
    JournalUnreadable {
        /// The read failure text.
        detail: String,
    },
    /// The device seam answered nothing runnable (no `xcrun`, no booted
    /// simulator) — the honest refusal, never a faked run.
    #[error("no device or simulator answers: {detail}")]
    DeviceUnavailable {
        /// The seam's typed refusal text.
        detail: String,
    },
    /// The build pipeline refused to launch; the underlying [`Diagnostic`]
    /// text rides the detail.
    #[error("the build failed to launch: {detail}")]
    BuildLaunchFailed {
        /// The underlying diagnostic's message.
        detail: String,
    },
    /// `.hobereau/mcp.toml` does not parse or carries an unusable shape;
    /// the server fails closed (read-only) rather than widening.
    #[error("the MCP config is malformed: {detail}")]
    ConfigInvalid {
        /// The parse failure text.
        detail: String,
    },
    /// The tool input does not validate against the tool's declared
    /// inputSchema (A1's live half).
    #[error("the tool input is invalid: {detail}")]
    ParamsInvalid {
        /// The schema-validation failure text.
        detail: String,
    },
    /// `resources/read` named a URI nothing serves.
    #[error("the named resource does not exist: {detail}")]
    ResourceUnknown {
        /// The unknown URI.
        detail: String,
    },
}

impl McpError {
    /// The registry code this refusal maps to.
    #[must_use]
    pub fn code(&self) -> u16 {
        match self {
            McpError::ProtocolInvalid { .. } => codes::PROTOCOL_INVALID,
            McpError::ToolDenied { .. } => codes::TOOL_DENIED,
            McpError::ToolUnknown { .. } => codes::TOOL_UNKNOWN,
            McpError::PathOutsideRoot { .. } => codes::PATH_OUTSIDE_ROOT,
            McpError::JournalUnreadable { .. } => codes::JOURNAL_UNREADABLE,
            McpError::DeviceUnavailable { .. } => codes::DEVICE_UNAVAILABLE,
            McpError::BuildLaunchFailed { .. } => codes::BUILD_LAUNCH_FAILED,
            McpError::ConfigInvalid { .. } => codes::CONFIG_INVALID,
            McpError::ParamsInvalid { .. } => codes::PARAMS_INVALID,
            McpError::ResourceUnknown { .. } => codes::RESOURCE_UNKNOWN,
        }
    }

    /// The diagnostic the registry contract expects (A.10: every error
    /// enum maps into `hbr_diag::Diagnostic`).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let message = match self {
            McpError::ProtocolInvalid { detail } => {
                format!("the MCP envelope is malformed: {detail}")
            }
            McpError::ToolDenied { tool, detail } => {
                format!("the write-capable tool {tool} is not enabled: {detail}")
            }
            McpError::ToolUnknown { detail } => format!("the named tool is not served: {detail}"),
            McpError::PathOutsideRoot { detail } => {
                format!("the path escapes the workspace sandbox: {detail}")
            }
            McpError::JournalUnreadable { detail } => {
                format!("the journal is unreadable: {detail}")
            }
            McpError::DeviceUnavailable { detail } => {
                format!("no device or simulator answers: {detail}")
            }
            McpError::BuildLaunchFailed { detail } => {
                format!("the build failed to launch: {detail}")
            }
            McpError::ConfigInvalid { detail } => format!("the MCP config is malformed: {detail}"),
            McpError::ParamsInvalid { detail } => format!("the tool input is invalid: {detail}"),
            McpError::ResourceUnknown { detail } => {
                format!("the named resource does not exist: {detail}")
            }
        };
        Diagnostic::new(Code::new(self.code()), message, remediation(self.code()))
    }
}

/// The remediation text for a code (mirrors `registry.toml` verbatim; the
/// registry parity test in `tests/hm108_pins.rs` pins the agreement).
fn remediation(code: u16) -> String {
    match code {
        codes::PROTOCOL_INVALID => {
            "send the documented MCP methods over the newline-delimited JSON-RPC 2.0 stdio transport; the server answers JSON-RPC 2.0 error objects with the registry code in the data field".to_owned()
        }
        codes::TOOL_DENIED => {
            "add the tool name to the [mcp] allow list in .hobereau/mcp.toml; the server is read-only until a human edits the allow list".to_owned()
        }
        codes::TOOL_UNKNOWN => {
            "list the served tools with tools/list; tool names are the stable strings the schemas golden pins".to_owned()
        }
        codes::PATH_OUTSIDE_ROOT => {
            "pass a path inside the workspace root; the server resolves arguments against the root and never reads or writes outside it".to_owned()
        }
        codes::JOURNAL_UNREADABLE => {
            "run a build first so the journal exists under <cache>/journals, or name a build id the directory carries".to_owned()
        }
        codes::DEVICE_UNAVAILABLE => {
            "boot a simulator or connect a device first; the run and screenshot tools ride the real device seam and refuse typed when it is absent".to_owned()
        }
        codes::BUILD_LAUNCH_FAILED => {
            "check the workspace root and the resolved settings; the build rides the real pipeline and the failure names the underlying diagnostic".to_owned()
        }
        codes::CONFIG_INVALID => {
            "write .hobereau/mcp.toml as [mcp] allow = [\"<tool-name>\"]; the server fails closed on unparsable config rather than widening the write surface".to_owned()
        }
        codes::PARAMS_INVALID => {
            "validate the arguments against the tool's declared inputSchema from tools/list; the server refuses schema-invalid input before it runs anything".to_owned()
        }
        codes::RESOURCE_UNKNOWN => {
            "list the served resources with resources/list; journal resources name a build id the journals directory carries".to_owned()
        }
        other => format!("the diagnostic {other} carries no remediation text"),
    }
}
