//! The `hbr-link` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0701`…`HBR-0722`, docs/ARCHITECTURE.md §8, HM-10 + HM-26 +
//! HM-27 + HM-28).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0701`: the link request is structurally invalid.
    pub const REQUEST_INVALID: u16 = 701;
    /// `HBR-0702`: unknown linker flag (A1: refused with a fix string).
    pub const UNKNOWN_FLAG: u16 = 702;
    /// `HBR-0703`: the linker probe failed (A1: fail closed).
    pub const PROBE_FAILED: u16 = 703;
    /// `HBR-0704`: the linker binary could not be located.
    pub const LINKER_MISSING: u16 = 704;
    /// `HBR-0705`: the link tool invocation reported failure.
    pub const TOOL_FAILED: u16 = 705;
    /// `HBR-0706`: the link output is missing or not a parseable Mach-O.
    pub const OUTPUT_INVALID: u16 = 706;
    /// `HBR-0707`: the double-link verification found differing outputs.
    pub const VERIFY_MISMATCH: u16 = 707;
    /// `HBR-0708`: a library kind the backend cannot synthesize (refused
    /// with a fix, HM-26).
    pub const LIBRARY_KIND_UNSUPPORTED: u16 = 708;
    /// `HBR-0709`: the link key preimage is invalid (HM-26).
    pub const KEY_INVALID: u16 = 709;
    /// `HBR-0710`: the pgr `--time-json` output does not decode (HM-27).
    pub const PGR_TIME_JSON_INVALID: u16 = 710;
    /// `HBR-0711`: the pgr `-dependency_info` record does not decode
    /// (HM-27).
    pub const DEPENDENCY_INFO_INVALID: u16 = 711;
    /// `HBR-0712`: the `peregrine.lock` pin drifts from the probed pgr
    /// (HM-27).
    pub const PEREGRINE_PIN_DRIFT: u16 = 712;
    /// `HBR-0713`: the pgr `--trace` output does not decode (HM-27).
    pub const PGR_TRACE_INVALID: u16 = 713;
    /// `HBR-0714`: a recorded peregrine upstream gap was hit (HM-27).
    pub const PEREGRINE_UPSTREAM_GAP: u16 = 714;
    /// `HBR-0715`: the static archive could not be written (HM-28).
    pub const ARCHIVE_WRITE_FAILED: u16 = 715;
    /// `HBR-0716`: the static archive bytes are malformed (HM-28).
    pub const ARCHIVE_INVALID: u16 = 716;
    /// `HBR-0717`: the fat container bytes or slice set are malformed
    /// (HM-28).
    pub const FAT_CONTAINER_INVALID: u16 = 717;
    /// `HBR-0718`: a Mach-O cputype outside the supported table (HM-28).
    pub const CPUTYPE_UNSUPPORTED: u16 = 718;
    /// `HBR-0719`: the dSYM dwarf UUID does not match the binary's (HM-48).
    pub const DSYM_UUID_MISMATCH: u16 = 719;
    /// `HBR-0720`: the checkout root appears inside the dSYM (HM-48).
    pub const DSYM_PREFIX_LEAK: u16 = 720;
    /// `HBR-0721`: the linker backend emits no debug map (HM-48).
    pub const DSYM_DEBUG_MAP_MISSING: u16 = 721;
    /// `HBR-0722`: the strip request is invalid (HM-48).
    pub const STRIP_REQUEST_INVALID: u16 = 722;
    /// `HBR-0723`: the declared link-input dependencies form a cycle
    /// (HM-49).
    pub const LINK_ORDER_CYCLE: u16 = 723;
    /// `HBR-0724`: a link-order edge names an index outside the
    /// declaration list (HM-49).
    pub const LINK_ORDER_INVALID: u16 = 724;
    /// `HBR-0725`: a value-taking flag (e.g. `-force_load`) lacks the
    /// value element that follows it (HM-49).
    pub const FLAG_VALUE_MISSING: u16 = 725;
    /// `HBR-0726`: a static-library declaration names an archive the
    /// request does not link (HM-49).
    pub const PROPAGATION_TARGET_MISSING: u16 = 726;
    /// `HBR-0727`: the selected backend cannot honor the objects'
    /// `LC_LINKER_OPTION` autolink entries (HM-49).
    pub const AUTOLINK_UNSUPPORTED: u16 = 727;
    /// `HBR-0728`: mergeable libraries were requested of a backend that
    /// does not support them (HM-49).
    pub const MERGEABLE_UNSUPPORTED: u16 = 728;
    /// `HBR-0729`: the resident daemon's `PROTO_VERSION` does not match the
    /// pinned peregrine contract (HM-59 A1: refuse to speak, fall back).
    pub const PGRD_PROTO_MISMATCH: u16 = 729;
    /// `HBR-0730`: a pgrd wire frame is malformed (HM-59).
    pub const PGRD_FRAME_MALFORMED: u16 = 730;
    /// `HBR-0731`: a pgrd wire frame carries an unknown tag (HM-59).
    pub const PGRD_TAG_UNKNOWN: u16 = 731;
    /// `HBR-0732`: the warm-relink image hash does not verify against the
    /// reassembled image (HM-59 A2/A3: refuse to write an unverifiable
    /// image, never a partial output).
    pub const PGRD_IMAGE_HASH_MISMATCH: u16 = 732;
    /// `HBR-0733`: the resident daemon closed the connection mid-relink
    /// (HM-59 A3: the previous output is intact, fall back).
    pub const PGRD_DAEMON_CRASH: u16 = 733;
    /// `HBR-0734`: the per-platform link policy refused the request — a
    /// platform outside the policy table (Mac Catalyst included) or an
    /// unparsable deployment target (HM-67).
    pub const PLATFORM_FLAGS_REFUSED: u16 = 734;
    /// `HBR-0735`: the daemon path could not resolve a dylib reference
    /// over the search paths (or the resolved tbd did not parse) —
    /// HM-59 slice d: refuse, never a silently-dropped reference.
    pub const PGRD_DYLIB_UNRESOLVED: u16 = 735;
    /// `HBR-0736`: the debug-dylib layout is invalid (an empty product
    /// name plans nothing) — HM-96 slice a.
    pub const DEBUG_DYLIB_INVALID: u16 = 736;
}

/// Errors raised by `hbr-link` while locating, probing and driving
/// linkers. Every variant maps to a registered HBR code via
/// [`LinkError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    /// The link request is structurally invalid (no inputs, empty output).
    #[error("link request is invalid: {detail}")]
    RequestInvalid {
        /// What is wrong with the request.
        detail: String,
    },
    /// An unknown linker flag was refused (A4: with a fix string).
    #[error("unknown linker flag: {flag}")]
    UnknownFlag {
        /// The offending flag.
        flag: String,
        /// The fix: the known-flag table the flag must come from.
        fix: String,
    },
    /// The linker probe failed (A1: fail closed with remediation).
    #[error("linker probe failed: {detail}")]
    ProbeFailed {
        /// The tool and the underlying problem.
        detail: String,
    },
    /// The linker binary could not be located.
    #[error("linker binary is unavailable: {detail}")]
    LinkerMissing {
        /// What was searched and not found.
        detail: String,
    },
    /// The link tool invocation reported failure.
    #[error("link tool invocation failed: {detail}")]
    ToolFailed {
        /// The tool, exit code and captured stderr.
        detail: String,
    },
    /// The link output is missing or not a parseable Mach-O.
    #[error("link output is invalid: {detail}")]
    OutputInvalid {
        /// The path and the underlying problem.
        detail: String,
    },
    /// The double-link verification found differing outputs (A3).
    #[error("link verification failed: outputs differ: {detail}")]
    VerifyMismatch {
        /// The two output paths and digests.
        detail: String,
    },
    /// A library kind the backend cannot synthesize into argv — refused
    /// with a fix string, never silently dropped (HM-26; the plan's own
    /// risk mitigation: "refuse the rest loudly").
    #[error("the linker cannot synthesize the library kind: {kind}")]
    LibraryKindUnsupported {
        /// The unsupported kind's model name (`framework_hidden`).
        kind: String,
        /// The fix: the real ld64 spelling or the backend that owns it.
        fix: String,
    },
    /// The link key preimage is invalid: an out-of-worktree absolute path
    /// cannot enter the A.6 preimage (HM-26 A2).
    #[error("the link key preimage is invalid: {detail}")]
    KeyInvalid {
        /// The offending element and the underlying rejection.
        detail: String,
    },
    /// The pgr `--time-json` output does not decode (HM-27 A4's failure
    /// half): a machine-readable output that cannot be parsed is a typed
    /// refusal, never silently skipped (§5.5 P2).
    #[error("pgr --time-json output is invalid: {detail}")]
    TimeJsonInvalid {
        /// What could not be parsed and why.
        detail: String,
    },
    /// The pgr `-dependency_info` record does not decode (HM-27 A5's
    /// failure half): the strict reader names the byte position.
    #[error("the -dependency_info record is invalid: {detail}")]
    DependencyInfoInvalid {
        /// The broken shape and its byte position.
        detail: String,
    },
    /// The `peregrine.lock` pin drifts from the probed pgr (HM-27): the
    /// forced backend fails closed, `auto` falls back with the drift as
    /// its reason.
    #[error("the peregrine.lock pin does not match the probed pgr: {detail}")]
    PeregrinePinDrift {
        /// The pinned and probed versions, or the unparseable pin.
        detail: String,
    },
    /// The pgr `--trace` output does not decode (HM-27).
    #[error("pgr --trace output is invalid: {detail}")]
    TraceInvalid {
        /// What could not be parsed and why.
        detail: String,
    },
    /// A recorded peregrine upstream gap was hit (HM-27): behavior the
    /// register records, refused as a typed diagnostic — never a silent
    /// attempt and never a peregrine patch.
    #[error("a recorded peregrine upstream gap was hit: {gap}: {detail}")]
    UpstreamGap {
        /// The stable gap id from [`crate::upstream_gaps`].
        gap: String,
        /// What was probed and refused.
        detail: String,
    },
    /// The static archive could not be written (HM-28): a refused member
    /// (empty, duplicate or path-carrying name — duplicates would break
    /// the zero-timestamps pin) or a failed write of the deterministic
    /// BSD archive bytes.
    #[error("the static archive could not be written: {detail}")]
    ArchiveWriteFailed {
        /// The refused member or the underlying write problem.
        detail: String,
    },
    /// The static archive bytes are malformed (HM-28): the strict BSD
    /// reader names the byte position of every broken shape — a missing
    /// `!<arch>` magic, a truncated member header, an out-of-bounds size.
    #[error("the static archive is invalid: {detail}")]
    ArchiveInvalid {
        /// The broken shape and its byte position.
        detail: String,
    },
    /// The dSYM dwarf's `LC_UUID` does not match the linked binary's
    /// (HM-48 A1, `object`-crate check): the bundle was produced from a
    /// different (or stale) link output.
    #[error("the dSYM dwarf UUID does not match the binary's: {detail}")]
    DsymUuidMismatch {
        /// The two UUID sets that failed parity.
        detail: String,
    },
    /// A checkout-root path appears inside the produced dSYM (HM-48 A2,
    /// the leak scan): the dsymutil action ran without (or with an
    /// incomplete) object prefix map.
    #[error("the checkout root appears inside the dSYM: {detail}")]
    DsymPrefixLeak {
        /// The leaked root and where it was found.
        detail: String,
    },
    /// The requested linker backend emits no debug map (HM-48 scope, the
    /// peregrine D3 history): the dSYM build downgrades to ld64 with this
    /// typed diagnostic — never a silent fallback.
    #[error("the linker backend emits no debug map: {detail}")]
    DsymDebugMapMissing {
        /// Which backend was requested and the recorded gap.
        detail: String,
    },
    /// The strip request is invalid (HM-48 A4): a non-token binary path
    /// or a `STRIP_STYLE` outside the real strip flags.
    #[error("the strip request is invalid: {detail}")]
    StripRequestInvalid {
        /// What the strip lowering produced.
        detail: String,
    },
    /// The fat container bytes or slice set are malformed (HM-28): a bad
    /// `FAT_MAGIC`/`FAT_MAGIC_64` header, a truncated slice table, an
    /// out-of-bounds slice, an empty slice set, a duplicate
    /// (cputype, cpusubtype) pair or a slice whose Mach-O header
    /// contradicts its declared cputype.
    #[error("the fat container is invalid: {detail}")]
    FatContainerInvalid {
        /// The broken shape and its byte position.
        detail: String,
    },
    /// A Mach-O cputype outside the supported table (HM-28): refused with
    /// the raw value named — never silently skipped (P2).
    #[error("the Mach-O cputype is unsupported: {detail}")]
    CpuTypeUnsupported {
        /// The unsupported raw cputype and where it was read.
        detail: String,
    },
    /// The declared link-input dependencies form a cycle (HM-49 A1): a
    /// single-pass link cannot resolve mutually-dependent archives, so
    /// the canonical order is refused instead of picking an arbitrary
    /// order silently.
    #[error("the link input dependencies form a cycle: {detail}")]
    LinkOrderCycle {
        /// The inputs the cycle traps.
        detail: String,
    },
    /// A link-order edge names an index outside the declaration list
    /// (HM-49 A1): the graph lowering that produced the edges disagreed
    /// with the inputs it declared.
    #[error("the link order edges are invalid: {detail}")]
    LinkOrderInvalid {
        /// The offending edge.
        detail: String,
    },
    /// A value-taking flag arrives without the value element that follows
    /// it (HM-49 A3): `-force_load` needs the archive path as the next
    /// flag-list element — refused, never defaulted.
    #[error("the flag {flag} needs the value element that follows it: {detail}")]
    FlagValueMissing {
        /// The value-taking flag (`-force_load`).
        flag: String,
        /// What the missing value must be.
        detail: String,
    },
    /// A static-library declaration names an archive the request does
    /// not link (HM-49 A2): propagation would inject frameworks for a
    /// library that is not on the link line — refused, never silently
    /// applied or silently dropped.
    #[error("the static library declaration names an unlinked archive: {detail}")]
    PropagationTargetMissing {
        /// The archive that is not on the link line.
        detail: String,
    },
    /// The objects carry `LC_LINKER_OPTION` autolink entries the selected
    /// backend cannot honor (HM-49 A4): the entries are clang's
    /// `@import`-style link hints; a backend that would silently drop
    /// them must be refused, not driven — the link would miss frameworks
    /// the code requires.
    #[error("the backend cannot honor the objects' autolink entries: {detail}")]
    AutolinkUnsupported {
        /// The entries and the backend that refused them.
        detail: String,
    },
    /// Mergeable libraries were requested of a backend that does not
    /// support them (HM-49 scope): the merged-binary workflow needs a
    /// capability the pinned backends do not carry — refused with the
    /// typed reason, never silently linked unmerged.
    #[error("the backend does not support mergeable libraries: {detail}")]
    MergeableUnsupported {
        /// The backend and the capability it lacks.
        detail: String,
    },
    /// The resident daemon's `PROTO_VERSION` does not match the pinned
    /// peregrine contract (HM-59 A1): the client refuses to speak and falls
    /// back to the one-shot `PeregrineLinker` then `Ld64Linker` with this
    /// as the journaled reason — the safety net the wire churn demands.
    #[error("the pgrd proto mismatched the pinned contract: pinned {pinned}, daemon {daemon}")]
    PgrdProtoMismatch {
        /// The pinned contract proto.
        pinned: u32,
        /// The daemon's announced proto.
        daemon: u32,
        /// The daemon's version string.
        version: String,
    },
    /// A pgrd wire frame is malformed (HM-59): a truncated body, a bad
    /// length prefix, trailing bytes, or an unreadable transport frame.
    #[error("the pgrd frame is malformed: {detail}")]
    PgrdFrameMalformed {
        /// The broken shape and where it was read.
        detail: String,
    },
    /// A pgrd wire frame carries an unknown tag (HM-59): the independent
    /// codec refuses the tag rather than guessing a foreign message.
    #[error("the pgrd frame carries an unknown tag: {tag}")]
    PgrdTagUnknown {
        /// The unknown raw tag.
        tag: u32,
    },
    /// The warm-relink image hash does not verify against the reassembled
    /// image (HM-59 A2/A3): the client refuses to write an unverifiable
    /// image — never a partial output at the final path.
    #[error("the warm-relink image hash does not verify: {detail}")]
    PgrdImageHashMismatch {
        /// The expected and actual hashes.
        detail: String,
    },
    /// The resident daemon closed the connection mid-relink (HM-59 A3): the
    /// transport returned end-of-file or an I/O error after `LINK`; the
    /// previous output is intact and the client falls back.
    #[error("the resident daemon closed the connection mid-relink: {detail}")]
    PgrdDaemonCrash {
        /// Where the relink was when the daemon closed.
        detail: String,
    },
    /// The daemon path could not lower a library reference: the `-l` name
    /// resolved to no tbd stub over the search paths, or the resolved
    /// stub did not parse — the daemon path refuses instead of linking a
    /// silently-dropped reference (HM-59 slice d).
    #[error("the pgrd path could not resolve the dylib reference: {detail}")]
    PgrdDylibUnresolved {
        /// What failed to resolve or parse.
        detail: String,
    },
    /// The per-platform link policy refused the request: the platform is
    /// outside the policy table (Mac Catalyst included — HM-71 owns it) or
    /// the deployment target is unparsable (HM-67, fail-closed).
    #[error("the per-platform link policy refused the request: {detail}")]
    PlatformFlagsRefused {
        /// What the policy rejected.
        detail: String,
    },
    /// The debug-dylib layout is invalid: an empty product name plans
    /// nothing (HM-96 slice a — refuse, never a silently-empty layout).
    #[error("the debug-dylib layout is invalid: {detail}")]
    DebugDylibInvalid {
        /// What is wrong with the layout request.
        detail: String,
    },
}

impl LinkError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0701` invalid request, `HBR-0702` unknown flag, `HBR-0703`
    /// probe failure, `HBR-0704` missing linker, `HBR-0705` tool failure,
    /// `HBR-0706` invalid output, `HBR-0707` verification mismatch,
    /// `HBR-0708` unsupported library kind, `HBR-0709` invalid key
    /// preimage, `HBR-0710` invalid `--time-json`, `HBR-0711` invalid
    /// `-dependency_info`, `HBR-0712` `peregrine.lock` pin drift,
    /// `HBR-0713` invalid `--trace`, `HBR-0714` recorded upstream gap,
    /// `HBR-0715` archive write failure, `HBR-0716` invalid archive,
    /// `HBR-0717` invalid fat container, `HBR-0718` unsupported cputype,
    /// `HBR-0719` dSYM UUID mismatch, `HBR-0720` dSYM root leak,
    /// `HBR-0721` missing debug map, `HBR-0722` invalid strip request,
    /// `HBR-0723` link-order cycle, `HBR-0724` invalid link-order edges,
    /// `HBR-0725` missing flag value, `HBR-0726` unlinked propagation
    /// target, `HBR-0727` unsupported autolink entries, `HBR-0728`
    /// unsupported mergeable libraries, `HBR-0729` pgrd proto mismatch,
    /// `HBR-0730` malformed pgrd frame, `HBR-0731` unknown pgrd tag,
    /// `HBR-0732` warm-relink image hash mismatch, `HBR-0733` pgrd daemon
    /// crash, `HBR-0736` invalid debug-dylib layout.
    ///
    /// # Panics
    ///
    /// Never on a compiled match: the panic documents the exhaustiveness
    /// invariant — the default arm serves only the grouped per-milestone
    /// refusals, and `milestone_parts` covers exactly those variants. A
    /// new enum variant added to the short-arm group or a `hmNN_parts`
    /// group compiles; one added to neither panics here (the next
    /// diagnostic test catches it).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            LinkError::RequestInvalid { detail } => (
                codes::REQUEST_INVALID,
                format!("link request is invalid: {detail}"),
                "the request needs at least one object/archive input and a non-empty output \
                 path; check the graph builder that assembled it",
                detail.clone(),
            ),
            LinkError::UnknownFlag { flag, fix } => (
                codes::UNKNOWN_FLAG,
                format!("unknown linker flag: {flag}"),
                fix.as_str(),
                flag.clone(),
            ),
            LinkError::ProbeFailed { detail } => (
                codes::PROBE_FAILED,
                format!("linker probe failed: {detail}"),
                "check the pgr/ld binary, the fixture link output and that the backend config \
                 matches reality; backend=peregrine fails closed on probe failure (§5.5, HM-10 \
                 A1)",
                detail.clone(),
            ),
            LinkError::LinkerMissing { detail } => (
                codes::LINKER_MISSING,
                format!("linker binary is unavailable: {detail}"),
                "set [link].peregrine in hobereau.toml, the HBR_PGR env var, or put pgr on \
                 PATH; ld lives under <DEVELOPER_DIR>/Toolchains/XcodeDefault.xctoolchain/usr/bin",
                detail.clone(),
            ),
            LinkError::ToolFailed { detail } => (
                codes::TOOL_FAILED,
                format!("link tool invocation failed: {detail}"),
                "check the captured stderr and the ld64-shaped argv; the linker must exit 0 \
                 for the action to produce output",
                detail.clone(),
            ),
            LinkError::OutputInvalid { detail } => (
                codes::OUTPUT_INVALID,
                format!("link output is invalid: {detail}"),
                "the linker must produce a readable Mach-O at the -o path; probe parses it \
                 with the object crate (§5.5)",
                detail.clone(),
            ),
            LinkError::VerifyMismatch { detail } => (
                codes::VERIFY_MISMATCH,
                format!("link verification failed: outputs differ: {detail}"),
                "the double-linked outputs are not byte-identical; check for nondeterministic \
                 inputs or linker flags and re-run hobereau verify",
                detail.clone(),
            ),
            LinkError::LibraryKindUnsupported { kind, fix } => (
                codes::LIBRARY_KIND_UNSUPPORTED,
                format!("the linker cannot synthesize the library kind: {kind}"),
                fix.as_str(),
                kind.clone(),
            ),
            LinkError::KeyInvalid { detail } => (
                codes::KEY_INVALID,
                format!("the link key preimage is invalid: {detail}"),
                "keep object, archive and search paths repo-relative tokens under the \
                 worktree root and avoid out-of-root absolute rpaths; SDK identity rides the \
                 key's sdk fingerprint, never its argv",
                detail.clone(),
            ),
            _ => {
                // The per-milestone refusal groups (HM-27/28/48/49) carry
                // their own (long) remediation texts — the arms live in
                // the `hmNN_parts` tables behind `milestone_parts`.
                return milestone_parts(self).expect(
                    "the diagnostic() match is exhaustive over every variant: the default \
                     arm only serves the grouped refusals",
                );
            }
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-link")
            .with_context("detail", detail)
    }
}

/// The grouped per-milestone refusals (HM-27/28/48/49): the variants
/// whose (long) remediation texts live in the `hmNN_parts` tables, built
/// into a [`Diagnostic`] — `None` for the short arms the
/// [`LinkError::diagnostic`] match keeps inline.
fn milestone_parts(error: &LinkError) -> Option<Diagnostic> {
    let (code, message, remediation, detail) = match error {
        LinkError::TimeJsonInvalid { .. }
        | LinkError::DependencyInfoInvalid { .. }
        | LinkError::PeregrinePinDrift { .. }
        | LinkError::TraceInvalid { .. }
        | LinkError::UpstreamGap { .. } => hm27_parts(error),
        LinkError::ArchiveWriteFailed { .. }
        | LinkError::ArchiveInvalid { .. }
        | LinkError::FatContainerInvalid { .. }
        | LinkError::CpuTypeUnsupported { .. } => hm28_parts(error),
        LinkError::DsymUuidMismatch { .. }
        | LinkError::DsymPrefixLeak { .. }
        | LinkError::DsymDebugMapMissing { .. }
        | LinkError::StripRequestInvalid { .. } => hm48_parts(error),
        LinkError::LinkOrderCycle { .. }
        | LinkError::LinkOrderInvalid { .. }
        | LinkError::FlagValueMissing { .. }
        | LinkError::PropagationTargetMissing { .. }
        | LinkError::AutolinkUnsupported { .. }
        | LinkError::MergeableUnsupported { .. } => hm49_parts(error),
        LinkError::PgrdProtoMismatch { .. }
        | LinkError::PgrdFrameMalformed { .. }
        | LinkError::PgrdTagUnknown { .. }
        | LinkError::PgrdImageHashMismatch { .. }
        | LinkError::PgrdDaemonCrash { .. }
        | LinkError::PgrdDylibUnresolved { .. } => hm59_parts(error),
        LinkError::PlatformFlagsRefused { .. } => hm67_parts(error),
        LinkError::DebugDylibInvalid { .. } => hm96_parts(error),
        _ => return None,
    };
    Some(
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-link")
            .with_context("detail", detail),
    )
}

/// The (code, message, remediation, detail) parts of the HM-27
/// refusals (the peregrine machine-output, pin and upstream-gap
/// diagnostics; `HBR-0710`..`HBR-0714`), split out so every
/// [`LinkError::diagnostic`] stays under the function-size budget.
fn hm27_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::TimeJsonInvalid { detail } => (
            codes::PGR_TIME_JSON_INVALID,
            format!("pgr --time-json output is invalid: {detail}"),
            "the pgr --time-json face is the recorded single-line interchange (phases[] rows \
             carrying a phase token, a detail object whose kind names the detail, the wall \
             time in whole microseconds as elapsed_us, then emit_us/total_us and notes[]; \
             pinned by the recorded real golden); re-run the link to regenerate it and check \
             the pgr version against peregrine.lock",
            detail.clone(),
        ),
        LinkError::DependencyInfoInvalid { detail } => (
            codes::DEPENDENCY_INFO_INVALID,
            format!("the -dependency_info record is invalid: {detail}"),
            "the record is the recorded ld64-family opcode layout (the 0x00 linker-version \
             row leading with its NUL-terminated string, then the (opcode, path, NUL) rows \
             sorted by opcode and path; 0x10 inputs, 0x11 missing, 0x40 outputs; pinned by \
             the recorded real golden); re-run the link to regenerate it and check the pgr \
             version against peregrine.lock",
            detail.clone(),
        ),
        LinkError::PeregrinePinDrift { detail } => (
            codes::PEREGRINE_PIN_DRIFT,
            format!("the peregrine.lock pin does not match the probed pgr: {detail}"),
            "install the release pinned in peregrine.lock or update the pin to the probed \
             version after checking the peregrine changelog; backend=auto falls back to \
             ld64 with the drift as the reason, backend=peregrine fails closed",
            detail.clone(),
        ),
        LinkError::TraceInvalid { detail } => (
            codes::PGR_TRACE_INVALID,
            format!("pgr --trace output is invalid: {detail}"),
            "the pgr --trace face is a Chrome-trace timeline (traceEvents complete \
             events); re-run the link to regenerate it and check the pgr version against \
             peregrine.lock",
            detail.clone(),
        ),
        LinkError::UpstreamGap { gap, detail } => (
            codes::PEREGRINE_UPSTREAM_GAP,
            format!("a recorded peregrine upstream gap was hit: {gap}: {detail}"),
            "check the gap register in hbr-link (hbr_link::upstream_gaps) for the gap id \
             and its note, then pin a release that closes the gap in peregrine.lock; \
             hobereau records upstream gaps and never patches peregrine",
            format!("{gap}: {detail}"),
        ),
        // `hm27_parts` is only called on the HM-27 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm27_parts is called only on the HM-27 variants: {other:?}"),
    }
}

/// Convenience alias for `hbr-link` results.
pub type LinkResult<T> = Result<T, LinkError>;

/// The (code, message, remediation, detail) parts of the HM-28
/// refusals (the archive/fat writer and reader diagnostics;
/// `HBR-0715`..`HBR-0718`), split out so every
/// [`LinkError::diagnostic`] stays under the function-size budget.
fn hm28_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::ArchiveWriteFailed { detail } => (
            codes::ARCHIVE_WRITE_FAILED,
            format!("the static archive could not be written: {detail}"),
            "check the member payloads and names (non-empty, unique, no path separators) and \
             that the repo-relative output directory is writable; the deterministic writer \
             builds BSD archives with zero timestamps, ids and mode 644 (HM-28)",
            detail.clone(),
        ),
        LinkError::ArchiveInvalid { detail } => (
            codes::ARCHIVE_INVALID,
            format!("the static archive is invalid: {detail}"),
            "rebuild the archive with the deterministic writer (hbr_link::write_archive); the \
             BSD reader needs the !<arch> magic, parseable member headers and in-bounds member \
             sizes, and names the byte position of every broken shape",
            detail.clone(),
        ),
        LinkError::FatContainerInvalid { detail } => (
            codes::FAT_CONTAINER_INVALID,
            format!("the fat container is invalid: {detail}"),
            "rebuild the container with the deterministic fat writer (hbr_link::lipo_create); \
             the reader needs the FAT_MAGIC or FAT_MAGIC_64 magic (big-endian), in-bounds \
             slice offsets and a non-empty slice set, and names the byte position of every \
             broken shape",
            detail.clone(),
        ),
        LinkError::CpuTypeUnsupported { detail } => (
            codes::CPUTYPE_UNSUPPORTED,
            format!("the Mach-O cputype is unsupported: {detail}"),
            "build for one of the supported cputypes (arm64, x86_64, i386, armv7 — the table \
             in hbr_link::CpuType carries their raw values and page-size alignments); unknown \
             cputypes are refused with this diagnostic, never silently skipped",
            detail.clone(),
        ),
        // `hm28_parts` is only called on the HM-28 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm28_parts is called only on the HM-28 variants: {other:?}"),
    }
}

/// The (code, message, remediation, detail) parts of the HM-48
/// refusals (the dSYM and strip diagnostics; `HBR-0719`..`HBR-0722`),
/// split out so every [`LinkError::diagnostic`] stays under the
/// function-size budget.
fn hm48_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::DsymUuidMismatch { detail } => (
            codes::DSYM_UUID_MISMATCH,
            format!("the dSYM dwarf UUID does not match the binary's: {detail}"),
            "the dSYM bundle must be produced from the same link output it ships with (HM-48 \
             A1); re-run the dsymutil action against the current binary — a stale or foreign \
             dSYM crashes symbolication",
            detail.clone(),
        ),
        LinkError::DsymPrefixLeak { detail } => (
            codes::DSYM_PREFIX_LEAK,
            format!("the checkout root appears inside the dSYM: {detail}"),
            "run the dsymutil action with one --object-prefix-map pair per checkout-root path \
             so the dwarf carries only root-independent paths (HM-48 A2); the leak scan \
             refuses the bundle before it can ship",
            detail.clone(),
        ),
        LinkError::DsymDebugMapMissing { detail } => (
            codes::DSYM_DEBUG_MAP_MISSING,
            format!("the linker backend emits no debug map: {detail}"),
            "peregrine does not emit the debug map dsymutil consumes (upstream gap \
             pgr-debug-map, the D3 history); a dSYM build downgrades to the ld64 backend \
             with this typed diagnostic — never a silent fallback",
            detail.clone(),
        ),
        LinkError::StripRequestInvalid { detail } => (
            codes::STRIP_REQUEST_INVALID,
            format!("the strip request is invalid: {detail}"),
            "the strip binary must be a repo-relative token and the STRIP_STYLE flag one of \
             the real strip flags (all, -x non-global, -S debugging); check the lowering \
             that produced the strip plan (HM-48 A4)",
            detail.clone(),
        ),
        // `hm48_parts` is only called on the HM-48 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm48_parts is called only on the HM-48 variants: {other:?}"),
    }
}

/// The (code, message, remediation, detail) parts of the HM-49 refusals
/// (the canonical-order diagnostics; `HBR-0723`.., extended with the
/// autolink and mergeable-library capability refusals), split out so
/// every [`LinkError::diagnostic`] stays under the function-size budget.
fn hm49_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::LinkOrderCycle { detail } => (
            codes::LINK_ORDER_CYCLE,
            format!("the link input dependencies form a cycle: {detail}"),
            "break the static-library dependency cycle (mutually-dependent archives cannot \
             resolve in a single pass — one side must be split or loaded with -force_load); \
             the canonical order is refused, never silently arbitrary",
            detail.clone(),
        ),
        LinkError::LinkOrderInvalid { detail } => (
            codes::LINK_ORDER_INVALID,
            format!("the link order edges are invalid: {detail}"),
            "fix the graph lowering that produced the order edges: every edge index must name \
             one of the declared link inputs, and a dependency edge means the dependent \
             requires the dependency's symbols (HM-49 A1)",
            detail.clone(),
        ),
        LinkError::FlagValueMissing { flag, detail } => (
            codes::FLAG_VALUE_MISSING,
            format!("the flag {flag} needs the value element that follows it: {detail}"),
            "append the archive path as the next flag-list element after -force_load (the \
             real OTHER_LDFLAGS shape: the flag and its path are two entries); the flag is \
             refused without its value, never defaulted",
            detail.clone(),
        ),
        LinkError::PropagationTargetMissing { detail } => (
            codes::PROPAGATION_TARGET_MISSING,
            format!("the static library declaration names an unlinked archive: {detail}"),
            "propagate only declarations for archives the request actually links (a static \
             library reference or an input token); a stale declaration set is a graph \
             lowering bug — the refusal names the archive, never silently applied or \
             silently dropped",
            detail.clone(),
        ),
        LinkError::AutolinkUnsupported { detail } => (
            codes::AUTOLINK_UNSUPPORTED,
            format!("the backend cannot honor the objects' autolink entries: {detail}"),
            "the objects carry LC_LINKER_OPTION autolink entries (clang's @import link \
             hints) the selected backend would silently drop; drive the ld64 backend, \
             which honors the entries (verified against ld64's Options.cpp), or recompile \
             the objects with explicit -framework flags instead of autolinking (HM-49 A4; \
             peregrine gap pgr-linker-option)",
            detail.clone(),
        ),
        LinkError::MergeableUnsupported { detail } => (
            codes::MERGEABLE_UNSUPPORTED,
            format!("the backend does not support mergeable libraries: {detail}"),
            "the merged-binary workflow needs a linker capability the pinned backends do \
             not carry (ld64 needs the real-tool probe to pin the mergeable-libraries \
             spelling, peregrine v0.22 does not document one); link without the request \
             or extend the capability table after a real-tool probe (HM-49)",
            detail.clone(),
        ),
        // `hm49_parts` is only called on the HM-49 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm49_parts is called only on the HM-49 variants: {other:?}"),
    }
}

/// The (code, message, remediation, detail) parts of the HM-59 refusals
/// (the resident `pgrd` codec diagnostics; `HBR-0729`..`HBR-0733`), split
/// out so every [`LinkError::diagnostic`] stays under the function-size
/// budget. The proto mismatch is the A1 fallback signal; the image-hash
/// mismatch and the daemon-crash are the A2/A3 no-partial-output refusals.
fn hm59_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::PgrdProtoMismatch {
            pinned,
            daemon,
            version,
        } => (
            codes::PGRD_PROTO_MISMATCH,
            format!(
                "the pgrd proto mismatched the pinned contract: pinned {pinned}, daemon {daemon}"
            ),
            "the resident daemon's PROTO_VERSION does not match the peregrine.lock pin; install \
             the pinned peregrine release or update the pin after checking the changelog; \
             backend=auto falls back to the one-shot pgr then ld64 with this as the reason \
             (HM-59 A1; never guess a foreign proto)",
            format!("pinned {pinned}, daemon {daemon}, version {version}"),
        ),
        LinkError::PgrdFrameMalformed { detail } => (
            codes::PGRD_FRAME_MALFORMED,
            format!("the pgrd frame is malformed: {detail}"),
            "the pgrd wire frame is truncated, carries a bad length prefix or trailing bytes, or \
             the transport read failed; check the peregrine version against peregrine.lock and \
             re-run the link; backend=auto falls back (HM-59)",
            detail.clone(),
        ),
        LinkError::PgrdTagUnknown { tag } => (
            codes::PGRD_TAG_UNKNOWN,
            format!("the pgrd frame carries an unknown tag: {tag}"),
            "the independent codec received a message tag it does not speak; the daemon may be a \
             newer peregrine than the pinned contract — update peregrine.lock after checking the \
             changelog, or fall back to the one-shot pgr then ld64 (HM-59)",
            format!("tag {tag}"),
        ),
        LinkError::PgrdImageHashMismatch { detail } => (
            codes::PGRD_IMAGE_HASH_MISMATCH,
            format!("the warm-relink image hash does not verify: {detail}"),
            "the resident daemon's warm-relink image hash does not match the SHA-256 of the \
             reassembled image; the client refuses to write an unverifiable image — never a \
             partial output at the final path — and falls back to a cold link (HM-59 A2/A3)",
            detail.clone(),
        ),
        LinkError::PgrdDaemonCrash { detail } => (
            codes::PGRD_DAEMON_CRASH,
            format!("the resident daemon closed the connection mid-relink: {detail}"),
            "the resident daemon closed the connection (or the transport errored) after LINK; the \
             previous output is intact — the client wrote nothing to the final path — and falls \
             back to the one-shot pgr then ld64 (HM-59 A3; never a partial output)",
            detail.clone(),
        ),
        LinkError::PgrdDylibUnresolved { detail } => (
            codes::PGRD_DYLIB_UNRESOLVED,
            format!("the pgrd path could not resolve the dylib reference: {detail}"),
            "resolve the reference against a text-based stub over the request's search paths: the \
             daemon path lowers every dylib row from the tbd's install name, version pair and \
             export surface — a name with no stub (or an unparsable one) refuses instead of \
             linking a silently-dropped reference (HM-59 slice d)",
            detail.clone(),
        ),
        // `hm59_parts` is only called on the HM-59 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm59_parts is called only on the HM-59 variants: {other:?}"),
    }
}

/// The (code, message, remediation, detail) parts of the HM-67 refusal
/// (the per-platform link policy; `HBR-0734`), split out so every
/// [`LinkError::diagnostic`] stays under the function-size budget.
fn hm67_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::PlatformFlagsRefused { detail } => (
            codes::PLATFORM_FLAGS_REFUSED,
            format!("the per-platform link policy refused the request: {detail}"),
            "the platform must be a canonical linker platform name (macos, ios, tvos, watchos, \
             xros and the -simulator forms); Mac Catalyst's link policy is a later milestone \
             (HM-71) and every unknown name is refused, never guessed (HM-67)",
            detail.clone(),
        ),
        other => unreachable!("hm67_parts is called only on the HM-67 variants: {other:?}"),
    }
}

/// The (code, message, remediation, detail) parts of the HM-96
/// refusal (the debug-dylib layout; `HBR-0736`), split out so every
/// [`LinkError::diagnostic`] stays under the function-size budget.
fn hm96_parts(error: &LinkError) -> (u16, String, &'static str, String) {
    match error {
        LinkError::DebugDylibInvalid { detail } => (
            codes::DEBUG_DYLIB_INVALID,
            format!("the debug-dylib layout is invalid: {detail}"),
            "the layout plans the documented ENABLE_DEBUG_DYLIB shape (the stub executor keeps \
             the product name as the main binary, the code moves into <name>.debug.dylib with \
             the @rpath/<name>.debug.dylib install name and the stub's @executable_path rpath); \
             name the product the build target builds before planning the layout (HM-96 A1)",
            detail.clone(),
        ),
        // `hm96_parts` is only called on the HM-96 variants (see the
        // diagnostic() match guard); every other variant is unreachable.
        other => unreachable!("hm96_parts is called only on the HM-96 variants: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `HBR-0701`..`HBR-0714` cases (the session seams), split from
    /// the HM-28 archive/fat cases so both tables stay under the
    /// function-size budget.
    fn session_cases() -> Vec<(LinkError, &'static str)> {
        vec![
            (
                LinkError::RequestInvalid {
                    detail: "empty".to_owned(),
                },
                "HBR-0701",
            ),
            (
                LinkError::UnknownFlag {
                    flag: "-x".to_owned(),
                    fix: "use -dead_strip".to_owned(),
                },
                "HBR-0702",
            ),
            (
                LinkError::ProbeFailed {
                    detail: "exit 1".to_owned(),
                },
                "HBR-0703",
            ),
            (
                LinkError::LinkerMissing {
                    detail: "no pgr".to_owned(),
                },
                "HBR-0704",
            ),
            (
                LinkError::ToolFailed {
                    detail: "ld exited 1".to_owned(),
                },
                "HBR-0705",
            ),
            (
                LinkError::OutputInvalid {
                    detail: "garbage".to_owned(),
                },
                "HBR-0706",
            ),
            (
                LinkError::VerifyMismatch {
                    detail: "digests differ".to_owned(),
                },
                "HBR-0707",
            ),
            (
                LinkError::LibraryKindUnsupported {
                    kind: "framework_hidden".to_owned(),
                    fix: "use a static-library token".to_owned(),
                },
                "HBR-0708",
            ),
            (
                LinkError::KeyInvalid {
                    detail: "absolute path".to_owned(),
                },
                "HBR-0709",
            ),
            (
                LinkError::TimeJsonInvalid {
                    detail: "row 1".to_owned(),
                },
                "HBR-0710",
            ),
            (
                LinkError::DependencyInfoInvalid {
                    detail: "byte 12".to_owned(),
                },
                "HBR-0711",
            ),
            (
                LinkError::PeregrinePinDrift {
                    detail: "pin 0.22.0, probed 0.21.0".to_owned(),
                },
                "HBR-0712",
            ),
            (
                LinkError::TraceInvalid {
                    detail: "row 2".to_owned(),
                },
                "HBR-0713",
            ),
            (
                LinkError::UpstreamGap {
                    gap: "pgr-min-version".to_owned(),
                    detail: "probed 0.21.0".to_owned(),
                },
                "HBR-0714",
            ),
        ]
    }

    /// The `HBR-0715`..`HBR-0718` cases (the HM-28 archive/fat writer and
    /// reader refusals).
    fn hm28_cases() -> Vec<(LinkError, &'static str)> {
        vec![
            (
                LinkError::ArchiveWriteFailed {
                    detail: "empty name".to_owned(),
                },
                "HBR-0715",
            ),
            (
                LinkError::ArchiveInvalid {
                    detail: "byte 0".to_owned(),
                },
                "HBR-0716",
            ),
            (
                LinkError::FatContainerInvalid {
                    detail: "byte 0".to_owned(),
                },
                "HBR-0717",
            ),
            (
                LinkError::CpuTypeUnsupported {
                    detail: "0xdede07".to_owned(),
                },
                "HBR-0718",
            ),
        ]
    }

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let mut cases = session_cases();
        cases.extend(hm28_cases());
        cases.push((
            LinkError::DebugDylibInvalid {
                detail: "empty".to_owned(),
            },
            "HBR-0736",
        ));
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        // A4: the unknown-flag refusal carries the fix string verbatim.
        let refused = LinkError::UnknownFlag {
            flag: "-frobnicate".to_owned(),
            fix: "use one of the known flags".to_owned(),
        };
        assert_eq!(
            refused.diagnostic().remediation(),
            "use one of the known flags"
        );
    }
}
