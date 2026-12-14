//! Distribution for hobereau (HM-81 slice d, the App Store Connect client
//! foundation): the ES256 JWT auth ([`AscAuth`]), the sans-IO request
//! builder ([`AscClient`] over the certificates, profiles, bundleIds and
//! devices resources) and the dry-run write gate. The transport seam
//! ([`AscTransport`]) is where the real HTTPS edge lands — the T2 lane
//! replays recorded fixtures through it, the socket rides the T3 lane.
//!
//! HM-83 adds the archive and export pipeline: the xcarchive producer
//! ([`write_archive`]), the exportOptions reader
//! ([`parse_export_options`]), the export flow ([`plan_export`]) that
//! selects the method's profile through the real HM-81 matcher, and the
//! deterministic IPA zip ([`write_ipa`]).
//!
//! HM-84 adds the preflight validator ([`preflight()`]): the data-driven
//! rejection rules over a real bundle — an `.app`, an `.xcarchive` or
//! the IPA the exporter writes — with the `--as-of` evaluation of the
//! date-dependent rules.
//!
//! HM-85 slice a adds the Notary API client ([`NotaryClient`]): the
//! submission with its S3 upload credentials ([`NotarySubmissionSpec`],
//! [`parse_submission_response`]), the status polling with its typed
//! outcomes ([`NotarySubmissionStatus`], [`parse_status_response`]), the
//! log retrieval ([`parse_log_url_response`]) and the recorded-fixture
//! mock server ([`NotaryReplayServer`]) the T2 lane rides. Slice b adds
//! the notarization log reader ([`parse_notary_log`],
//! [`issue_diagnostics`]): every issue an invalid notarization reports
//! becomes its own HBR diagnostic carrying the issue's path, message,
//! severity and doc URL. Slice c adds the stapler delegation
//! ([`StaplerDelegate`]): the staple and validate flow rides Apple's
//! `xcrun stapler` through the sanctioned `hbr-exec` spawn seam — real
//! on the macOS lane, typed-refusing elsewhere.
//!
//! Plan pins, quoted verbatim:
//!
//! > HM-85 **A4** "A stapled bundle contains the ticket at the
//! > documented location and stapler validate accepts it (T3/T4)."
//!
//! > HM-81 **A3** "ASC requests are built and signed deterministically
//! > given a fixed clock; write operations require --allow-writes and
//! > are dry-run by default."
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
pub mod export;
pub mod export_options;
pub mod ipa;
pub mod macho;
pub mod notary;
pub mod notary_log;
pub mod notary_replay;
pub mod preflight;
pub mod staple;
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
pub use export::{ExportPlan, ExportRequest, ProfileClass, plan_export, profile_class};
pub use export_options::{ExportMethod, ExportOptions, parse_export_options};
pub use ipa::{IpaLayout, ipa_crc32, read_ipa, write_ipa};
pub use macho::{MachOSlice, is_simulator_platform, slices};
pub use notary::{
    NOTARY_API_ORIGIN, NotaryClient, NotaryRequest, NotaryServiceError, NotaryStatusReport,
    NotarySubmission, NotarySubmissionSpec, NotarySubmissionStatus, NotaryTransport,
    NotaryUploadCredentials, parse_error_response, parse_log_url_response, parse_status_response,
    parse_submission_response,
};
pub use notary_log::{
    NotaryIssue, NotaryIssueSeverity, NotaryLog, NotaryTicketEntry, issue_diagnostics,
    parse_notary_log,
};
pub use notary_replay::NotaryReplayServer;
pub use preflight::{
    PREFLIGHT_RULES_TOML, PreflightFinding, PreflightInput, PreflightReport, PreflightRule,
    PreflightSeverity, preflight,
};
pub use staple::{StapleOutcome, StapleValidation, StaplerDelegate};
pub use transport::{AscResponse, AscTransport, ResourceRef, parse_resource_refs};
