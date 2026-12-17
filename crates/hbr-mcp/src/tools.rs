//! The served tool table and the argument contracts (HM-108).
//!
//! The tool names are the scope's own list (`build`, `test`,
//! `list_targets`, `show_settings`, `why`, `diagnostics`, `clean`, `run`,
//! `screenshot`, `explain_code`, `doctor`, `profile_summary`); every tool
//! declares an `inputSchema` and an `outputSchema` (A1: inputs and
//! outputs validate against the generated schemas) and a
//! [`ToolKind`] — the write-capable tools are denied unless `[mcp] allow`
//! names them (A2). The executors live in [`crate::session`]; this module
//! owns the stable declarations and the small arg decoders.

use serde_json::Value;

use crate::error::{McpError, McpResult};
use crate::schema;

/// Whether a tool mutates anything. `Write` tools are the A2 gate's
/// subjects: absent from the effective allow list, every attempt returns
/// the typed denial `HBR-2402`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    /// Reads or plans; always available.
    ReadOnly,
    /// Mutates the workspace or launches the product; gated by
    /// `[mcp] allow` in `.hobereau/mcp.toml`.
    Write,
}

/// One served tool: the stable name, the description the agent reads and
/// the two schemas (A1).
#[derive(Clone, Debug)]
pub struct ToolSpec {
    /// The stable tool name (`tools/call` names it).
    pub name: &'static str,
    /// The human title (`tools/list` metadata).
    pub title: &'static str,
    /// What the tool does over which real seam.
    pub description: &'static str,
    /// Read-only or write-capable (A2).
    pub kind: ToolKind,
    /// The input JSON Schema (draft-07 subset; golden-stable).
    pub input_schema: Value,
    /// The output JSON Schema (draft-07 subset; golden-stable).
    pub output_schema: Value,
}

/// The paging contract every paged tool output carries (A3: outputs are
/// bounded; a client walks large result sets by page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paging {
    /// The 0-based page served (absent input = page 0).
    pub page: u32,
    /// The effective page size (input-clamped: default 20, max 100).
    pub page_size: u32,
    /// The total number of items across all pages.
    pub total: u32,
    /// The next page number, or `null` when this is the last page.
    pub next_page: Option<u32>,
}

impl Paging {
    /// The default bounds: page 0, page size 20, 100 hard max.
    pub const DEFAULT_PAGE_SIZE: u32 = 20;
    /// The hard maximum page size (larger requests clamp here).
    pub const MAX_PAGE_SIZE: u32 = 100;

    /// Decodes the paging args (`page`/`page_size`, both optional
    /// integers) from a tool call's arguments.
    ///
    /// # Errors
    ///
    /// [`McpError::ParamsInvalid`] when a paging arg is not an unsigned
    /// integer.
    pub fn from_args(args: &Value) -> McpResult<Self> {
        let page = decode_u32_arg(args, "page")?;
        let page_size = decode_u32_arg(args, "page_size")?;
        Ok(Paging {
            page: page.unwrap_or(0),
            page_size: page_size
                .unwrap_or(Self::DEFAULT_PAGE_SIZE)
                .min(Self::MAX_PAGE_SIZE),
            total: 0,
            next_page: None,
        })
    }

    /// Completes the paging against the item count and renders the JSON
    /// object every paged output carries.
    #[must_use]
    pub fn render(mut self, total: usize) -> Value {
        self.total = u32::try_from(total).unwrap_or(u32::MAX);
        let last = if total == 0 {
            0
        } else {
            (total - 1) / usize::try_from(self.page_size.max(1)).unwrap_or(1)
        };
        self.next_page = if self.page < u32::try_from(last).unwrap_or(u32::MAX) {
            Some(self.page + 1)
        } else {
            None
        };
        serde_json::json!({
            "page": self.page,
            "page_size": self.page_size,
            "total": self.total,
            "next_page": self.next_page,
        })
    }

    /// The slice of `items` this page carries.
    #[must_use]
    pub fn slice<'a, T>(&self, items: &'a [T]) -> &'a [T] {
        let start = usize::try_from(self.page).unwrap_or(usize::MAX)
            * usize::try_from(self.page_size.max(1)).unwrap_or(1);
        if start >= items.len() {
            return &[];
        }
        let end = (start + usize::try_from(self.page_size.max(1)).unwrap_or(1)).min(items.len());
        &items[start..end]
    }
}

/// Decodes one optional unsigned-integer argument.
///
/// # Errors
///
/// [`McpError::ParamsInvalid`] when present but not an unsigned integer.
pub fn decode_u32_arg(args: &Value, key: &str) -> McpResult<Option<u32>> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| McpError::ParamsInvalid {
            detail: format!("{key} must be a non-negative integer, got {value}"),
        })
}

/// Decodes one optional string argument.
///
/// # Errors
///
/// [`McpError::ParamsInvalid`] when present but not a string.
pub fn decode_string_arg(args: &Value, key: &str) -> McpResult<Option<String>> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(str::to_owned)
        .map(Some)
        .ok_or_else(|| McpError::ParamsInvalid {
            detail: format!("{key} must be a string, got {value}"),
        })
}

/// Decodes one optional boolean argument.
///
/// # Errors
///
/// [`McpError::ParamsInvalid`] when present but not a boolean.
pub fn decode_bool_arg(args: &Value, key: &str) -> McpResult<Option<bool>> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_bool()
        .map(Some)
        .ok_or_else(|| McpError::ParamsInvalid {
            detail: format!("{key} must be a boolean, got {value}"),
        })
}

/// The paging sub-schema shared by the paged tools' input schemas.
pub(crate) fn paging_args_schema() -> Value {
    serde_json::json!({
        "page": schema::uint_schema(0),
        "page_size": schema::uint_schema(1),
    })
}

/// Merges two JSON objects into one (the properties maps of the schema
/// builders).
pub(crate) fn merge_objects(mut base: Value, extra: &Value) -> Value {
    if let (Some(a), Some(b)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in b {
            a.insert(key.clone(), value.clone());
        }
    }
    base
}

/// The output envelope schema the verb-backed tools share: the tool
/// name, the CLI exit code, the verdict, the CLI's one-final-object
/// JSON, a bounded stderr tail and — for the paged tools — the paging
/// object.
pub(crate) fn verb_output_schema() -> Value {
    schema::object_schema(
        &serde_json::json!({
            "tool": schema::string_schema(1),
            "exit": schema::uint_schema(0),
            "ok": schema::bool_schema(),
            "output": serde_json::json!({ "type": "object" }),
            "stderr_tail": schema::string_schema(0),
            "paging": paging_output_schema(),
        }),
        &["tool", "exit", "ok", "output"],
    )
}

/// The tool table, in scope order (the golden pins this order).
#[must_use]
pub fn tool_specs() -> &'static [ToolSpec] {
    static SPECS: std::sync::OnceLock<Vec<ToolSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        vec![
            build_spec(),
            test_spec(),
            list_targets_spec(),
            show_settings_spec(),
            why_spec(),
            diagnostics_spec(),
            clean_spec(),
            run_spec(),
            screenshot_spec(),
            explain_code_spec(),
            doctor_spec(),
            profile_summary_spec(),
        ]
    })
}

/// The `build` tool: the real pipeline with the MCP-owned cancel token.
fn build_spec() -> ToolSpec {
    ToolSpec {
        name: "build",
        title: "Build the workspace",
        description: "Runs the real pipeline (scan, compile, link, bundle) over the \
            workspace root through `hbr_cli::build_selected_with_cancel` — the same \
            scheduler the `hobereau build` verb runs, with the MCP-owned cancellation \
            token wired in. Write-capable: a build mutates the cache and the outputs.",
        kind: ToolKind::Write,
        input_schema: schema::object_schema(&serde_json::json!({}), &[]),
        output_schema: schema::object_schema(
            &serde_json::json!({
                "tool": schema::string_schema(1),
                "ok": schema::bool_schema(),
                "cancelled": schema::bool_schema(),
                "report": serde_json::json!({ "type": "object" }),
                "error": serde_json::json!({ "type": "object" }),
                "stderr_tail": schema::string_schema(0),
            }),
            &["tool", "ok", "cancelled", "report"],
        ),
    }
}

/// The `test` tool: the real test verb through the CLI dispatch.
fn test_spec() -> ToolSpec {
    ToolSpec {
        name: "test",
        title: "Run or list tests",
        description: "Runs the `hobereau test` verb through the real CLI dispatch: \
            `--list` emits the collected tests over the real swift-testing lowering; \
            run mode spawns the real runner.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "list": schema::bool_schema(),
                "target": schema::opt_string_schema(),
            }),
            &[],
        ),
        output_schema: verb_output_schema(),
    }
}

/// The `list_targets` tool: the lowered target table, paged.
fn list_targets_spec() -> ToolSpec {
    ToolSpec {
        name: "list_targets",
        title: "List the workspace targets",
        description: "Runs `hobereau list --json` through the real CLI dispatch — the \
            lowered target table (name, product, sources) as the editors read it.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(&paging_args_schema(), &[]),
        output_schema: verb_output_schema(),
    }
}

/// The `show_settings` tool: the resolved settings stack.
fn show_settings_spec() -> ToolSpec {
    ToolSpec {
        name: "show_settings",
        title: "Show resolved build settings",
        description: "Runs `hobereau show-settings --json` through the real CLI \
            dispatch — the settings engine's resolved values for the selected tuple.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "target": schema::opt_string_schema(),
            }),
            &[],
        ),
        output_schema: verb_output_schema(),
    }
}

/// The `why` tool: the rebuild-reason chain.
fn why_spec() -> ToolSpec {
    ToolSpec {
        name: "why",
        title: "Explain a rebuild",
        description: "Runs `hobereau why <query> --json` through the real CLI dispatch \
            — the reason chain for a target, file or action over the state store and \
            the journals.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "query": schema::string_schema(1),
            }),
            &["query"],
        ),
        output_schema: verb_output_schema(),
    }
}

/// The `diagnostics` tool: the journal's Diagnostic events, paged.
fn diagnostics_spec() -> ToolSpec {
    ToolSpec {
        name: "diagnostics",
        title: "Journal diagnostics",
        description: "Reads the latest build journal (or the named build id) through \
            the real `JournalReader` and serves its Diagnostic events, paged.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &merge_objects(
                serde_json::json!({
                    "build_id": schema::opt_string_schema(),
                }),
                &paging_args_schema(),
            ),
            &[],
        ),
        output_schema: schema::object_schema(
            &serde_json::json!({
                "tool": schema::string_schema(1),
                "build_id": schema::string_schema(1),
                "diagnostics": serde_json::json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "ts_ms": schema::uint_schema(0),
                            "action_id": schema::string_schema(0),
                            "code": schema::string_schema(1),
                            "message": schema::string_schema(1),
                        },
                        "required": ["code", "message"],
                        "additionalProperties": false,
                    }
                }),
                "paging": paging_output_schema(),
            }),
            &["tool", "build_id", "diagnostics", "paging"],
        ),
    }
}

/// The `clean` tool: write-capable, A2-gated.
fn clean_spec() -> ToolSpec {
    ToolSpec {
        name: "clean",
        title: "Clean the build outputs",
        description: "Runs `hobereau clean` through the real CLI dispatch. \
            Write-capable: denied unless [mcp] allow names it.",
        kind: ToolKind::Write,
        input_schema: schema::object_schema(&serde_json::json!({}), &[]),
        output_schema: verb_output_schema(),
    }
}

/// The `run` tool: the real simctl launch, write-capable.
fn run_spec() -> ToolSpec {
    ToolSpec {
        name: "run",
        title: "Run the product on a device",
        description: "Launches the app on the named simulator or device through the \
            real simctl seam (`simctl launch --console-pty`) with the console output \
            captured. Write-capable: launches a process.",
        kind: ToolKind::Write,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "udid": schema::string_schema(1),
                "bundle_id": schema::string_schema(1),
            }),
            &["udid", "bundle_id"],
        ),
        output_schema: schema::object_schema(
            &serde_json::json!({
                "tool": schema::string_schema(1),
                "udid": schema::string_schema(1),
                "bundle_id": schema::string_schema(1),
                "console": schema::string_schema(0),
            }),
            &["tool", "udid", "bundle_id", "console"],
        ),
    }
}

/// The `screenshot` tool: the real simctl capture into the sandbox.
fn screenshot_spec() -> ToolSpec {
    ToolSpec {
        name: "screenshot",
        title: "Capture a device screenshot",
        description: "Captures the named simulator's screen through the real simctl \
            seam (`simctl screenshot`) into a workspace path and serves the PNG bytes.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "udid": schema::string_schema(1),
                "out": schema::string_schema(1),
            }),
            &["udid", "out"],
        ),
        output_schema: schema::object_schema(
            &serde_json::json!({
                "tool": schema::string_schema(1),
                "written": schema::string_schema(1),
                "bytes": schema::uint_schema(0),
                "png_base64": schema::string_schema(0),
            }),
            &["tool", "written", "bytes", "png_base64"],
        ),
    }
}

/// The `explain_code` tool: the registry's long form.
fn explain_code_spec() -> ToolSpec {
    ToolSpec {
        name: "explain_code",
        title: "Explain a diagnostic code",
        description: "Serves the long-form documentation of an HBR-xxxx code from the \
            append-only registry (the same seam `hobereau explain` renders).",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "code": schema::string_schema(1),
            }),
            &["code"],
        ),
        output_schema: schema::object_schema(
            &serde_json::json!({
                "tool": schema::string_schema(1),
                "code": schema::string_schema(1),
                "name": schema::string_schema(1),
                "crate": schema::string_schema(1),
                "message": schema::string_schema(1),
                "remediation": schema::string_schema(1),
            }),
            &["tool", "code", "name", "crate", "message", "remediation"],
        ),
    }
}

/// The `doctor` tool: the toolchain probe.
fn doctor_spec() -> ToolSpec {
    ToolSpec {
        name: "doctor",
        title: "Probe the toolchain",
        description: "Runs `hobereau doctor --json` through the real CLI dispatch — \
            the per-check toolchain probe with its diagnostics.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "settings_coverage": schema::bool_schema(),
            }),
            &[],
        ),
        output_schema: verb_output_schema(),
    }
}

/// The `profile_summary` tool: the journal's phase timings.
fn profile_summary_spec() -> ToolSpec {
    ToolSpec {
        name: "profile_summary",
        title: "Summarize a build journal",
        description: "Runs `hobereau profile <journal> --json` through the real CLI \
            dispatch — the per-phase timing breakdown over the real journal reader.",
        kind: ToolKind::ReadOnly,
        input_schema: schema::object_schema(
            &serde_json::json!({
                "journal": schema::string_schema(1),
            }),
            &["journal"],
        ),
        output_schema: verb_output_schema(),
    }
}

/// The paging-object schema every paged output carries.
pub(crate) fn paging_output_schema() -> Value {
    schema::object_schema(
        &serde_json::json!({
            "page": schema::uint_schema(0),
            "page_size": schema::uint_schema(1),
            "total": schema::uint_schema(0),
            "next_page": serde_json::json!({ "type": ["integer", "null"] }),
        }),
        &["page", "page_size", "total", "next_page"],
    )
}
