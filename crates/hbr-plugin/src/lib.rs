//! hbr-plugin — out-of-process plugin host (HM-112).
//!
//! Third-party rules without unsafe code or dylib loading: plugins are
//! executables speaking a versioned JSON-RPC protocol over stdio
//! ([`protocol`]), declared in `hobereau.toml` with a pinned digest
//! ([`manifest`]), sandboxed by the trust model (HM-52), with outputs
//! declared and cached.
//!
//! The host ([`host`]) verifies the pinned digest before every spawn
//! (A1), negotiates the protocol version (A3), checks capability grants
//! and drives the [`hbr_exec::ToolDriver`] seam. Plugin-defined actions
//! join the real build graph as [`GraphPluginAction`] nodes (A2): keys
//! from declared inputs and the plugin digest, outputs cached under
//! `hbr_cas::Domain::Plugin`. The SDK harness for plugin authors lives
//! in `hbr-plugin-sdk` (A4).

pub mod action;
pub mod error;
pub mod host;
pub mod manifest;
pub mod protocol;

pub use action::{GraphPluginAction, action_host};
pub use error::{PluginError, PluginResult};
pub use host::{PerformOutcome, PluginHost};
pub use manifest::{Capability, PluginActionSpec, PluginDeclaration, plugin_name_valid};
pub use protocol::{Handshake, PROTOCOL_VERSION};
