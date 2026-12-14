//! Distribution for hobereau (HM-81 slice d, the App Store Connect client
//! foundation): the ES256 JWT auth ([`AscAuth`]), the sans-IO request
//! builder ([`AscClient`] over the certificates, profiles, bundleIds and
//! devices resources) and the dry-run write gate. The transport seam
//! ([`AscTransport`]) is where the real HTTPS edge lands — the T2 lane
//! replays recorded fixtures through it, the socket rides the T3 lane.
//!
//! Plan pins, quoted verbatim from `milestones/HM-81.md`:
//!
//! > **A3** "ASC requests are built and signed deterministically given a
//! > fixed clock; write operations require --allow-writes and are dry-run
//! > by default."
//!
//! The write posture is [`WriteMode`]: the default [`WriteMode::DryRun`]
//! refuses every write with the `HBR-1503` diagnostic and previews the
//! exact request via [`AscClient::plan_write`]; [`WriteMode::AllowWrites`]
//! — what the `--allow-writes` CLI flag maps to — emits it. The key
//! material rides the HM-79 `Secret` type (zeroize on drop, no
//! formatting, no serialization); the token signature is RFC 6979
//! deterministic ECDSA over P-256, so identical inputs yield identical
//! token bytes.

pub mod archive;
pub mod auth;
pub mod base64url;
pub mod client;
pub mod error;
pub mod export_options;
pub mod transport;

pub use archive::{
    ARCHIVE_VERSION, ArchiveLayout, ArchiveSpec, archive_info_plist, archive_layout, iso8601,
    write_archive,
};
pub use auth::{ASC_AUDIENCE, AscAuth, TOKEN_LIFETIME_SECONDS};
pub use base64url::{decode, encode};
pub use client::{
    ASC_API_ORIGIN, AscClient, AscMethod, AscRequest, BundleIdsQuery, CreateProfileSpec,
    DeleteProfileSpec, DevicesQuery, PatchProfileSpec, ProfileType, ProfilesQuery, WriteMode,
    WriteOp,
};
pub use error::{DistError, DistResult};
pub use export_options::{ExportMethod, ExportOptions, parse_export_options};
pub use transport::{AscResponse, AscTransport, ResourceRef, parse_resource_refs};
