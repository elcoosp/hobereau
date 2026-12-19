//! # hbr-mcp — the MCP server for hobereau (HM-108)
//!
//! Make hobereau a first-class tool for coding agents: the server speaks
//! the Model Context Protocol over the newline-delimited JSON-RPC 2.0
//! stdio transport (`hobereau-mcp`), serves the twelve tools the plan
//! names (`build`, `test`, `list_targets`, `show_settings`, `why`,
//! `diagnostics`, `clean`, `run`, `screenshot`, `explain_code`, `doctor`,
//! `profile_summary`) over the real seams (the CLI verb dispatch, the
//! real pipeline with an external cancellation token, the simctl runner,
//! the journal reader, the diagnostic registry) and the resources
//! (journals, plan, diagnostics, code docs).
//!
//! The contracts the acceptance pins own:
//!
//! - **A1** — every tool's input and output validates against generated
//!   JSON Schemas (golden-stable, [`tools::tool_specs`]) and recorded MCP
//!   transcripts replay deterministically ([`schema::validate`]).
//! - **A2** — write-capable tools are unavailable unless enabled in
//!   config ([`McpConfig`], the `[mcp] allow` list in
//!   `.hobereau/mcp.toml`); attempts return a typed denial (`HBR-2402`).
//! - **A3** — tool outputs are bounded (paged, [`tools::Paging`]) and
//!   contain no registered secrets or absolute checkout paths (the
//!   [`hbr_events::Redactor`] walk plus the `@repo` re-anchor).
//! - **A4** — cancelling an MCP build call cancels the scheduler run
//!   (the `notifications/cancelled` handler cancels the token the real
//!   pipeline's scheduler was built with).

pub mod error;
pub mod rpc;
pub mod schema;
pub mod serve;
pub mod session;
pub mod tools;

pub use error::{McpError, McpResult};
pub use rpc::{Message, RequestId};
pub use schema::validate;
pub use serve::serve_stdio;
pub use session::{HandleOutcome, McpConfig, McpSession, McpSessionConfig, SpawnedCall};
pub use tools::{Paging, ToolKind, ToolSpec, tool_specs};
