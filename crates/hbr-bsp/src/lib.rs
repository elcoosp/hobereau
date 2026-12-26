//! The Build Server Protocol seam (HM-106).
//!
//! hobereau speaks the protocol SourceKit-LSP speaks: a JSON-RPC 2.0
//! server over the LSP base protocol (`Content-Length` framing) that
//! answers `initialize`, `workspace/buildTargets`, `buildTarget/sources`,
//! `buildTarget/prepare`, `buildTarget/compile` and
//! `textDocument/sourceKitOptions` from the REAL planning stack — the
//! workspace lowers through the importers, settings expand through the
//! canonical stack and the compiler arguments are the real
//! `hbr-compile` factories' argv with the hermeticity tokens
//! (`@repo`, repo-relative paths) resolved to concrete paths.
//!
//! The transport-agnostic core is [`session::BspSession::handle`]: one
//! JSON-RPC message in, the ordered response/notification messages out.
//! [`serve::serve_stdio`] is the real stdio edge (the `hobereau bsp`
//! binary); [`replay`] feeds recorded sessions through the same core, so
//! a recorded sourcekit-lsp session replays and produces the recorded
//! responses (HM-106 A1).
//!
//! # Layout
//!
//! - [`rpc`]: JSON-RPC 2.0 envelopes and the base-protocol framing.
//! - [`proto`]: the typed BSP DTOs (the spec surface plus the
//!   SourceKit-LSP extensions this milestone documents).
//! - [`session`]: the protocol core over the real planning seams.
//! - [`options`]: argv token resolution (`@repo` → checkout root,
//!   repo-relative paths → absolute) and the settings-change diff that
//!   drives `build/sourceKitOptionsChanged`.
//! - [`discovery`]: `buildServer.json` and `.bsp/hobereau.json`.
//! - [`compdb`]: the `compile_commands.json` export for clangd.
//! - [`progress`]: journal events → `build/taskStart` / `taskProgress` /
//!   `taskFinish`.
//! - [`compile`]: the `buildTarget/compile` edge over the daemon client.
//! - [`serve`]: the real stdio loop.
//! - [`replay`]: recorded-session replay and root normalization.
//! - [`error`]: the typed refusals (HBR-21xx).

pub mod compdb;
pub mod compile;
pub mod discovery;
pub mod error;
pub mod options;
pub mod progress;
pub mod proto;
pub mod replay;
pub mod rpc;
pub mod serve;
pub mod session;

pub use compdb::{CompdbEntry, export_compdb, validate_compdb, write_compdb};
pub use discovery::{build_server_json, write_discovery};
pub use error::{BspError, BspResult};
pub use options::{resolve_tokens, tokens_resolved};
pub use proto::{
    BuildTarget, BuildTargetCapabilities, BuildTargetIdentifier, CapabilityFlag, CompileItem,
    CompileParams, CompileReport, InitializeParams, InitializeResult, LogMessageParams,
    PrepareParams, PrepareResult, RegisterAction, RegisterForChangesParams, SOURCE_ITEM_KIND_FILE,
    SourceItem, SourceKitOptionsChangedParams, SourceKitOptionsParams, SourceKitOptionsResult,
    SourcesItem, SourcesParams, SourcesResult, TaskFinishParams, TaskId, TaskProgressParams,
    TaskStartParams, TaskStatus, TextDocument, WorkspaceBuildTargetsResult,
};
pub use replay::{normalize_roots, replay_session};
pub use rpc::{Message, RequestId, ResponseError};
pub use serve::{serve_session, serve_stdio};
pub use session::{BspSession, BspSessionConfig};
