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
//! on the macOS lane, typed-refusing elsewhere. The ticket-location
//! slice adds the stapled-ticket reader ([`read_stapled_ticket`]):
//! the ticket at the spike-verified `Contents/CodeResources` location
//! ([`BUNDLE_TICKET_LOCATION`]) reads back in the recorded `s8ch`
//! container shape ([`parse_ticket_container`]) or refuses typed
//! (`HBR-1532`), with the credential-free `stapler validate` verdict
//! remaining the cryptographic oracle.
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
//!
//! HM-86 slice a adds the general deterministic zip
//! ([`write_zip`]/[`read_zip`]): the container engine the IPA writer
//! rides, with the tree's real modes preserved — symlinks, the
//! executable bit, directory and file modes round-trip, and identical
//! trees yield identical bytes across runs and roots. Slice b adds the
//! flat .pkg ([`build_pkg`]): the `PackageInfo` XML, the gzip cpio
//! payload and the mkbom-shaped Bom inside a SHA-256-checksummed xar,
//! plus the Developer ID Installer signing ([`sign_pkg`]) that rides
//! the `hbr-sign` CMS seam with file-loaded identities and verifies
//! ([`verify_pkg_signature`]) without a Keychain. Slice c adds the dmg
//! digest flow ([`tree_digest`]/[`record_dmg_digest`]/[`verify_dmg_digest`]):
//! the content-tree digest the creation records and the verify compares,
//! with the `hdiutil` delegation ([`DmgDelegate`]) riding the sanctioned
//! `hbr-exec` spawn seam — real on the macOS lane, typed-refusing
//! elsewhere.
//!
//! HM-87 adds the App Store Connect and `TestFlight` upload flow: the
//! [`UploadBackend`] trait with its two scope-named variants — the ASC
//! REST API backend ([`AscUploadBackend`], the chunked resumable flow
//! over the documented reservation → parts → commit → verify protocol;
//! ADR-0027's go) and the `iTMSTransporter` delegation
//! ([`TransporterBackend`], the fallback riding the sanctioned spawn
//! seam) — with the resumable chunk journal ([`ChunkJournal`]), the
//! commit checksum over the whole file, the processing poll whose
//! errors become diagnostics with the ASC codes preserved
//! ([`processing_diagnostics`]), and the `TestFlight` planner
//! ([`TestFlightClient`]: idempotent group assignment, the what-to-test
//! text, the export-compliance answer — every write dry-run by default).
//! The recorded-fixture mock server ([`AscUploadReplayServer`]) replays
//! both transport seams at the T2 lane, with the injected chunk failure
//! the resumability pin exercises.
//!
//! HM-102 slice c adds the cross-host identity gate
//! ([`pre_signature_digest`], [`compare_identity`], [`require_identity`]):
//! the BLAKE3 hex over the Mach-O with its embedded signature stripped
//! through the real `hbr_sign::strip_signature` seam, and the comparison
//! the T4 lane runs between the Linux ship's digest and the macOS
//! host's reference (a differing digest refuses typed, `HBR-1530`).
//!
//! HM-102 slice c adds the cross-host identity gate
//! ([`pre_signature_digest`], [`compare_identity`], [`require_identity`]):
//! the BLAKE3 hex over the Mach-O with its embedded signature stripped
//! through the real `hbr_sign::strip_signature` seam, and the comparison
//! the T4 lane runs between the Linux ship's digest and the macOS
//! host's reference (a differing digest refuses typed, `HBR-1530`).

pub mod archive;
pub mod auth;
pub mod base64url;
pub mod bom;
pub mod client;
pub mod cpio;
pub mod dmg;
pub mod error;
pub mod export;
pub mod export_options;
pub mod identity;
pub mod ipa;
pub mod macho;
pub mod notary;
pub mod notary_log;
pub mod notary_replay;
pub mod pkg;
pub mod preflight;
pub mod staple;
pub mod testflight;
pub mod ticket;
pub mod transport;
pub mod upload;
pub mod upload_replay;
pub mod zip;

pub use archive::{
    ARCHIVE_VERSION, ArchiveLayout, ArchiveSpec, archive_info_plist, archive_layout, iso8601,
    write_archive,
};
pub use auth::{ASC_AUDIENCE, AscAuth, TOKEN_LIFETIME_SECONDS};
pub use base64url::{decode, encode};
pub use bom::{BomRecord, BomRecordKind};
pub use client::{
    ASC_API_ORIGIN, AscClient, AscMethod, AscRequest, BundleIdsQuery, CreateProfileSpec,
    DeleteProfileSpec, DevicesQuery, PatchProfileSpec, ProfileType, ProfilesQuery, WriteMode,
    WriteOp,
};
pub use dmg::{
    DmgDelegate, DmgDigest, DmgOutcome, DmgVerification, record_dmg_digest, tree_digest,
    verify_dmg_digest,
};
pub use error::{DistError, DistResult};
pub use export::{ExportPlan, ExportRequest, ProfileClass, plan_export, profile_class};
pub use export_options::{ExportMethod, ExportOptions, parse_export_options};
pub use identity::{
    IdentityComparison, compare_identity, pre_signature_digest, pre_signature_digest_of_file,
    require_identity,
};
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
pub use pkg::{
    PkgLayout, PkgSignature, PkgSpec, PkgVerification, build_pkg, read_pkg_bom, read_pkg_members,
    read_pkg_payload, sign_pkg, verify_pkg_signature,
};
pub use preflight::{
    PREFLIGHT_RULES_TOML, PreflightFinding, PreflightInput, PreflightReport, PreflightRule,
    PreflightSeverity, preflight,
};
pub use staple::{StapleOutcome, StapleValidation, StaplerDelegate};
pub use testflight::TestFlightClient;
pub use ticket::{
    BUNDLE_TICKET_LOCATION, StapledTicket, TICKET_CONTAINER_MAGIC, TICKET_CONTAINER_VERSION,
    TICKET_RECORD_MAGIC, TicketHeader, parse_ticket_container, read_stapled_ticket, ticket_path,
};
pub use transport::{AscResponse, AscTransport, ResourceRef, parse_resource_refs};
pub use upload::{
    AscProcessingError, AscUploadBackend, ChunkJournal, ChunkOperation, ChunkResumeReport,
    ChunkTransport, DeliveryState, TransporterBackend, UploadBackend, UploadBackendKind,
    UploadSession, UploadSpec, UploadStartPlan, parse_upload_files, processing_diagnostics,
    source_file_checksum,
};
pub use upload_replay::AscUploadReplayServer;
pub use zip::{ZipEntry, ZipLayout, ZipRecord, read_zip, write_zip, write_zip_entries};
