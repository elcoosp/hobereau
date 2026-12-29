//! hbr-plugin-sdk — the plugin SDK for hobereau (HM-112 Scope:
//! "hbr-plugin-sdk crate with test harness; Rust and Swift examples").
//!
//! A plugin is an executable that answers the versioned JSON-RPC
//! protocol over stdio ([`hbr_plugin::protocol`]): one request per
//! spawn — `initialize` (the version-and-capability handshake) and
//! `plugin/perform` (one action's work). The SDK gives authors:
//!
//! - the protocol types re-exported under one name
//!   ([`types`]),
//! - the conformance harness ([`harness::conformance`]) that proves a
//!   plugin binary speaks the contract before anyone wires it into a
//!   build (HM-112 A4: "Reference plugins pass conformance tests through
//!   the SDK harness"),
//! - the Rust reference plugin, `ref_echo` (a `cargo build` away: the
//!   binary the conformance test drives), and the Swift reference
//!   source at `examples/swift/ref_plugin.swift` (compiled with
//!   `swiftc` on a macOS host; the Linux session sandbox cannot run
//!   swiftc — the Swift lane rides the macOS CI).
//!
//! The harness is the author-facing gate a release-candidate plugin
//! must pass: every check names the protocol exchange it drives, and a
//! failure carries the observed bytes honestly.

#![deny(missing_docs)]

pub mod harness;

/// The one-stop re-export of the protocol surface plugin authors
/// implement against: the envelope DTOs, the negotiation rule and the
/// capability vocabulary.
pub mod types {
    pub use hbr_plugin::protocol::{
        HelloRequest, HelloResult, InputDigest, OutputFile, PerformRequest, PerformResult,
    };
    pub use hbr_plugin::{
        Capability, Handshake, PROTOCOL_VERSION, PluginActionSpec, PluginDeclaration, PluginError,
        PluginHost,
    };
}

pub use harness::{Check, ConformanceReport, HarnessSpec};
pub use hbr_plugin::{Capability, PluginActionSpec, PluginDeclaration, PluginError, PluginHost};
