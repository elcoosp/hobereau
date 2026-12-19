//! The link seam for `hobereau` (docs/ARCHITECTURE.md §5.5, §12 HM-10,
//! HM-26, HM-27, HM-28): the [`Linker`] trait with the [`Ld64Linker`] and
//! the [`PeregrineLinker`] (peregrine's `pgr` CLI subprocess — §2
//! firewall: no `pgr-*` crate deps, no daemon protocol), the backend
//! policy with journaled fallbacks (A2) and the double-link verify (A3),
//! the typed request surface ([`LinkRequest`], [`LinkFlags`],
//! [`LinkLibrary`], [`SearchPath`]), the A.6 `link`-domain key
//! ([`link_key`], HM-26 A2), the peregrine consumption surface (HM-27):
//! the pgr argv tail (`-cache`, `-verify`, `--time-json`, `--trace`), the
//! machine output parsers ([`parse_time_json`], [`parse_trace_json`],
//! [`decode_dependency_info`]), the `peregrine.lock` pin
//! ([`PeregrinePin`]) and the upstream-gap register ([`upstream_gaps`]),
//! and the archive/fat surface (HM-28): the deterministic BSD archive
//! writer ([`write_archive`], the ranlib `__.SYMDEF` table built via the
//! approved `object` crate), the strict reader ([`read_archive`]), the
//! fat container writer/reader with the lipo semantics
//! ([`lipo_create`], [`lipo_thin`], [`lipo_info`]) and the libtool
//! `-static` fallback ([`LibtoolArchiver`]) behind the
//! [`StaticArchiver`] seam.
//!
//! Plan pins carried by this crate:
//! - HM-10 A1: explicit `backend = "peregrine"` never falls back to ld64;
//!   probe failure fails closed with remediation.
//! - HM-10 A2: `backend = "auto"` journals the chosen backend and, on
//!   fallback, an explicit reason event.
//! - HM-10 A3: verify mode double-links and compares digests; mismatch is
//!   an HBR error, equality sets `byte_identity = true`.
//! - HM-26 A1: "Unknown linker flags are refused with a fix string,
//!   never silently dropped."
//! - HM-26 A2: "Link keys include object digests in order, SDK and
//!   toolchain fingerprints and typed flags; reordering archive inputs
//!   changes the key."
//! - HM-26 A3: "ld64 argv is golden-stable and root-independent."
//! - HM-27 A1: "Explicit backend=peregrine never falls back to ld64;
//!   probe failure fails closed with remediation."
//! - HM-27 A2: "backend=auto journals the chosen backend and, on
//!   fallback, an explicit reason event."
//! - HM-27 A3: "Verify mode double-links and compares digests; mismatch
//!   is an HBR error, equality sets `byte_identity` = true."
//! - HM-27 A4: "pgr --time-json output parses into link phase events
//!   (golden from recorded real output)."
//! - HM-27 A5: "The `-dependency_info` output decodes and its input list
//!   equals the declared link inputs."
//! - HM-28 A1: "Two archive builds of the same members are
//!   byte-identical and carry zero timestamps and ids."
//! - HM-28 A2: "Our archives are accepted by ld and pgr and list members
//!   identically to llvm-nm/ar t (T3)."
//! - HM-28 A3: "A fat container round-trips through lipo -info output
//!   (golden) and pgr can read it."
//! - HM-28 A4: "Slice alignment follows the cputype."
//! - HM-49 A1: "Link inputs are ordered deterministically; permuting
//!   declaration order of independent deps does not change the key or
//!   argv."
//! - HM-49 A2: "Frameworks declared by static libraries propagate to
//!   dependents' link line (golden)."
//! - HM-49 A3: "`-ObjC`, `-force_load` and `-all_load` appear only when
//!   the model requests them."
//! - HM-49 A4: "Autolink entries the selected linker cannot honor yield
//!   a typed diagnostic."
//!
//! Unknown-flag and unsupported-library-kind refusals, the Mach-O probe
//! parse and the strict `pgr-verify` face are the verifier-first culture
//! peregrine demands; the Mach-O inspection uses the approved `object`
//! crate, not pgr-format (§2). The DAG (§3) allows only `hbr-diag`,
//! `hbr-fs`, `hbr-cas`, `hbr-graph` and `hbr-toolchain` dependencies; the
//! `ToolDriver`/`FixtureSet` seams reach this crate through the
//! `hbr-toolchain` re-export (fixtures is the test-support crate the
//! harness allows). HM-49 adds the link-input canonical order
//! ([`canonical_input_order`], the stable (token, digest) tie-break and
//! the cycle refusal), the static-library framework propagation
//! ([`propagate_static_lib_declarations`], golden-stable) and the
//! `LC_LINKER_OPTION` autolink surface ([`scan_autolink_entries`],
//! [`autolink_decision`], the `pgr-linker-option` gap and the
//! mergeable-libraries refusal), gated per backend in the session.
//!
//! Debug info phase 1: DWARF stays in .o + linker debug map; dSYM
//! generation and peregrine's stabs gap are FENCE (§5.5). Ad-hoc
//! signatures: both linkers already emit them; hobereau does not re-sign
//! in phase 1.

#![deny(missing_docs)]

mod archive;
mod autolink;
mod debug_dylib;
mod dep_info;
mod dsym;
mod error;
mod fat;
mod gaps;
mod key;
mod ld64;
mod libtool;
mod linker;
mod order;
mod peregrine;
mod pgrd;
mod pin;
mod platform;
mod propagate;
mod request;
mod session;
mod strip;
mod time_json;

pub use archive::{
    ArchiveMember, ArchiveOutput, ArchiveRead, ArchiverId, DeterministicArchiver, StaticArchiver,
    read_archive, write_archive,
};
pub use autolink::{
    AutolinkEntry, autolink_decision, honors_autolink, linker_option_strings, mergeable_decision,
    scan_autolink_entries,
};
pub use debug_dylib::{
    DEBUG_DYLIB_SUFFIX, DebugDylibLayout, debug_dylib_layout, dylib_link_argv, stub_link_argv,
};
pub use dep_info::{DependencyInfo, decode_dependency_info};
pub use dsym::{
    CachedDsym, DsymKeyConfig, DsymOutput, DsymRequest, DsymutilTool, build_dsymutil_argv,
    debug_map_backend, dsym_cached, dsym_key, macho_uuids, run_dsym,
};
pub use error::{LinkError, LinkResult};
pub use fat::{
    CpuType, FatEntry, FatSlice, lipo_create, lipo_info, lipo_thin, read_fat, render_lipo_info_line,
};
pub use gaps::{UpstreamGap, upstream_gaps};
pub use key::{LinkKeyConfig, link_key};
pub use ld64::Ld64Linker;
pub use libtool::{LibtoolArchiver, libtool_argv};
pub use linker::{LinkOutput, Linker, LinkerCaps, LinkerId};
pub use order::{LinkOrderEdge, canonical_input_order};
pub use peregrine::{
    MIN_CONTRACT_VERSION, PeregrineLinker, PgrLinkOptions, PgrdMode, peregrine_pin_drift_check,
};
#[cfg(feature = "real-pgrd")]
pub use pgrd::SocketTransport;
pub use pgrd::{
    BlobSource, PGRD_PROTO_VERSION, PgrdAlias, PgrdArchiveEntry, PgrdAuditOutcome,
    PgrdBundleLoader, PgrdChainWordFormat, PgrdClient, PgrdCommonsPolicy, PgrdCpuFamily, PgrdDylib,
    PgrdFiletype, PgrdFrame, PgrdHandshake, PgrdIcf, PgrdImage, PgrdImageBody, PgrdInputEntry,
    PgrdLayoutSlack, PgrdLinkConfig, PgrdLinkRequest, PgrdModulePolicy, PgrdMultiplyDefinedPolicy,
    PgrdOrderEntry, PgrdPatchOutcome, PgrdPhaseEvent, PgrdProvenance, PgrdReadOnlyRelocs,
    PgrdReference, PgrdRelinkOutcome, PgrdSectAlign, PgrdSectionRename, PgrdSegProt,
    PgrdSlackAnchor, PgrdStatistics, PgrdSymbolPattern, PgrdTag, PgrdTile, PgrdTimeReport,
    PgrdTransport, PgrdUmbrellaKind, PgrdUmbrellaMember, PgrdUndefinedPolicy, PgrdUuidSource,
    PgrdWeakReferenceMismatches, ResidentOutcome, ScriptedTransport, VecBlobSource, content_hash,
    hex, reassemble_warm,
};
pub use pin::PeregrinePin;
pub use platform::{
    KNOWN_PLATFORMS, RPATH_FRAMEWORKS_CONTENTS, RPATH_FRAMEWORKS_FLAT, app_frameworks_rpath,
    platform_flags,
};
pub use propagate::{StaticLibDeclarations, propagate_static_lib_declarations};
pub use request::{
    LinkFlags, LinkInput, LinkLibrary, LinkRequest, OutputKind, SearchPath, SearchPathKind,
    build_ld64_argv, build_pgr_argv, key_argv,
};
pub use session::{BackendConfig, LinkSession, verify_identity};
pub use strip::{
    StripDecision, StripPlan, StripRequest, StripStyle, StripTool, build_strip_argv,
    default_strip_installed_product, run_strip, strip_decision,
};
pub use time_json::{LinkPhase, TimeReport, TraceSpan, parse_time_json, parse_trace_json};
