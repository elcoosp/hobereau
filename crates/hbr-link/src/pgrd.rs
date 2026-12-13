//! The independent `pgrd` resident-daemon frame codec and client (HM-59,
//! ADR-0022, `docs/contracts/peregrine.md`): hobereau's contracted wire
//! surface for peregrine's resident linker daemon. The codec implements
//! peregrine's own outer skeleton — the `u32 LE length | u32 LE tag | body`
//! framing, the nine message tags, the `HELLO`/`HELLO_ACK` handshake, the
//! `NEED`/`BLOB` content fetch, the `IMAGE` reply, `ERROR`/`SHUTDOWN`/`BYE`,
//! and SHA-256 content hashes — hard-gated on the pinned `PROTO_VERSION`
//! (83) and the pinned release tag in `peregrine.lock`. The `LinkConfig`
//! body is the contracted v1–v18 subset hobereau's `LinkRequest` maps; the
//! v19–v83 config tail and real-pgrd warm relink are T3 (deferred,
//! feature-gated, `docs/adr/0022`).
//!
//! §2 firewall (ADR-0013): no `pgr-*` crate dependency — the codec is
//! independent, tested against recorded frames under `fixtures/pgrd/`. The
//! hard version gate is the safety net the wire churn demands: a proto
//! mismatch refuses to speak and falls back to the one-shot
//! [`crate::PeregrineLinker`] (HM-27) then [`crate::Ld64Linker`] (A1).

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::LinkError;
use crate::pin::PeregrinePin;
use crate::request::{LinkLibrary, LinkRequest, OutputKind, SearchPathKind};

/// The pinned peregrine wire `PROTO_VERSION` the codec speaks
/// (`docs/contracts/peregrine.md`; peregrine
/// `crates/pgr-daemon/src/protocol.rs`, "M10 rung 5, slice 2, v83 wire").
/// A daemon announcing any other proto refuses to speak (A1, `HBR-0729`).
pub const PGRD_PROTO_VERSION: u32 = 83;

/// The nine peregrine message tags (`docs/contracts/peregrine.md`): the
/// stable outer skeleton the independent codec speaks. The wire carries a
/// `u32 LE` tag inside every frame payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdTag {
    /// `1`, C→S: the client's `PROTO_VERSION`.
    Hello,
    /// `2`, S→C: the daemon's proto and version string.
    HelloAck,
    /// `3`, C→S: the `LinkRequest` body.
    Link,
    /// `4`, S→C: the content hashes the daemon needs.
    Need,
    /// `5`, C→S: content for one requested hash.
    Blob,
    /// `6`, S→C: the image reply (tiles or full image + image hash).
    Image,
    /// `7`, S→C: a daemon-side error message.
    Error,
    /// `8`, C→S: the shutdown signal (empty body).
    Shutdown,
    /// `9`, S→C: the daemon's goodbye (empty body).
    Bye,
}

impl PgrdTag {
    /// The wire `u32` for this tag.
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Hello => 1,
            Self::HelloAck => 2,
            Self::Link => 3,
            Self::Need => 4,
            Self::Blob => 5,
            Self::Image => 6,
            Self::Error => 7,
            Self::Shutdown => 8,
            Self::Bye => 9,
        }
    }

    /// The tag for a wire `u32`, or `None` for an unknown tag
    /// (`HBR-0731` when surfaced by [`PgrdFrame::decode`]).
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Hello),
            2 => Some(Self::HelloAck),
            3 => Some(Self::Link),
            4 => Some(Self::Need),
            5 => Some(Self::Blob),
            6 => Some(Self::Image),
            7 => Some(Self::Error),
            8 => Some(Self::Shutdown),
            9 => Some(Self::Bye),
            _ => None,
        }
    }
}

/// The Mach-O output file type (the v2 `LinkConfig.filetype` byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdFiletype {
    /// `0`: an executable.
    Execute,
    /// `1`: a dynamic library.
    Dylib,
    /// `2`: a bundle.
    Bundle,
    /// `3`: a relocatable object.
    Relocatable,
}

impl PgrdFiletype {
    /// The wire `u8` for this file type.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Execute => 0,
            Self::Dylib => 1,
            Self::Bundle => 2,
            Self::Relocatable => 3,
        }
    }

    /// The file type for a wire `u8`, or `None` for an unknown value.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Execute),
            1 => Some(Self::Dylib),
            2 => Some(Self::Bundle),
            3 => Some(Self::Relocatable),
            _ => None,
        }
    }
}

/// The undefined-symbol policy (the v6 `LinkConfig.undefined_policy` byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdUndefinedPolicy {
    /// `0`: undefined symbols are a hard error.
    Error,
    /// `1`: resolve undefined symbols at runtime (`-flat_namespace`-shaped).
    DynamicLookup,
    /// `2`: warn on undefined symbols.
    Warning,
    /// `3`: suppress undefined-symbol diagnostics.
    Suppress,
}

impl PgrdUndefinedPolicy {
    /// The wire `u8` for this policy.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::DynamicLookup => 1,
            Self::Warning => 2,
            Self::Suppress => 3,
        }
    }

    /// The policy for a wire `u8`, or `None` for an unknown value.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Error),
            1 => Some(Self::DynamicLookup),
            2 => Some(Self::Warning),
            3 => Some(Self::Suppress),
            _ => None,
        }
    }
}

/// The identical-code-folding policy (the v15 `LinkConfig.icf` byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdIcf {
    /// `0`: no folding.
    None,
    /// `1`: safe folding only.
    Safe,
    /// `2`: fold all eligible code.
    All,
}

impl PgrdIcf {
    /// The wire `u8` for this policy.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Safe => 1,
            Self::All => 2,
        }
    }

    /// The policy for a wire `u8`, or `None` for an unknown value.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::Safe),
            2 => Some(Self::All),
            _ => None,
        }
    }
}

/// A symbol pattern (`exported_only` / `unexported`, the v11/v12 entries):
/// an exact name or a glob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PgrdSymbolPattern {
    /// `0`: match the name exactly.
    Exact(String),
    /// `1`: match the glob source.
    Glob(String),
}

impl PgrdSymbolPattern {
    /// The wire `u8` kind byte for this pattern.
    #[must_use]
    pub const fn kind(&self) -> u8 {
        match self {
            Self::Exact(_) => 0,
            Self::Glob(_) => 1,
        }
    }

    /// The pattern's source string.
    #[must_use]
    pub fn source(&self) -> &str {
        match self {
            Self::Exact(source) | Self::Glob(source) => source,
        }
    }
}

/// A link input entry (the v4 `LinkRequest.inputs` row): a name and its
/// 32-byte SHA-256 content hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdInputEntry {
    /// The repo-relative input name (the path token).
    pub name: String,
    /// The SHA-256 content hash of the input bytes.
    pub hash: [u8; 32],
}

/// An archive entry (the v5 `LinkRequest.archives` row): a name, an
/// `-all_load` flag and its 32-byte SHA-256 content hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdArchiveEntry {
    /// The repo-relative archive name.
    pub name: String,
    /// Whether the archive is loaded with `-all_load` (the wire `u8`).
    pub all_load: u8,
    /// The SHA-256 content hash of the archive bytes.
    pub hash: [u8; 32],
}

/// A linked dylib (the v6–v61 `LinkConfig.dylibs` row): the install name,
/// version pair, export hashes and the v7/v32/v57/v61 capability bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdDylib {
    /// The dylib install name (`@rpath/…`).
    pub install_name: String,
    /// The current version (`LC_VERSION_MIN` current).
    pub current_version: u32,
    /// The compatibility version.
    pub compatibility_version: u32,
    /// The export symbol hashes (`put_bytes` each).
    pub exports: Vec<Vec<u8>>,
    /// `weak` (v7, the wire `u8`).
    pub weak: u8,
    /// `reexport` (v7, the wire `u8`).
    pub reexport: u8,
    /// `lazy` (v7, the wire `u8`).
    pub lazy: u8,
    /// `upward` (v32, the wire `u8`).
    pub upward: u8,
    /// `needed` (v57, the wire `u8`).
    pub needed: u8,
    /// `hidden` (v61, the wire `u8`).
    pub hidden: u8,
}

/// The chain-word family byte (v6, the config tail): the fixup pointer
/// format a resident relink plans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdChainWordFormat {
    /// Offset-based fixups (`Offset64`).
    Offset64,
    /// Arm64e authenticated fixups (`Arm64e`).
    Arm64e,
    /// Format-based fixups (`Format64`).
    Format64,
}

impl PgrdChainWordFormat {
    /// The wire byte (the v6 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Offset64 => 0,
            Self::Arm64e => 1,
            Self::Format64 => 2,
        }
    }

    /// The format from the wire byte (`None` off the alphabet — the
    /// decode refuses, never silently defaults).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Offset64),
            1 => Some(Self::Arm64e),
            2 => Some(Self::Format64),
            _ => None,
        }
    }
}

/// The cross-link layout reservation policy (the M9 slack policy, v2
/// wire): the percents and byte floors the incremental relink reserves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdLayoutSlack {
    /// The `__TEXT` slack percent.
    pub text_percent: u32,
    /// The `__DATA` slack percent.
    pub data_percent: u32,
    /// The minimum reserved bytes.
    pub min_bytes: u64,
    /// The maximum reserved bytes.
    pub max_bytes: u64,
}

/// A cross-link layout anchor (the M9 `slack_anchor` row, v2 wire): the
/// section whose padded size the relink reserves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdSlackAnchor {
    /// The anchor segment name.
    pub seg: String,
    /// The anchor section name.
    pub name: String,
    /// The padded size the relink reserves.
    pub padded: u64,
}

/// A segment-protection decision (M17, v10 wire): the max/init
/// protections a resident relink plans for the named segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdSegProt {
    /// The segment name.
    pub name: String,
    /// The maximum protection (the `maxprot` wire u32).
    pub maxprot: u32,
    /// The initial protection (the `initprot` wire u32).
    pub initprot: u32,
}

/// An umbrella-region member kind (M20, v13 wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdUmbrellaKind {
    /// A sub-umbrella member.
    SubUmbrella,
    /// A sub-library member.
    SubLibrary,
}

impl PgrdUmbrellaKind {
    /// The wire byte (the v13 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::SubUmbrella => 0,
            Self::SubLibrary => 1,
        }
    }

    /// The kind from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::SubUmbrella),
            1 => Some(Self::SubLibrary),
            _ => None,
        }
    }
}

/// An umbrella-region member (M20, v13 wire): kind + name in flag order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdUmbrellaMember {
    /// The member kind.
    pub kind: PgrdUmbrellaKind,
    /// The member name.
    pub name: String,
}

/// A symbol alias (M24, v16 wire): the new name and the definition it
/// points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdAlias {
    /// The exported alias name.
    pub alias: String,
    /// The definition the alias points at.
    pub definition: String,
}

/// A bundle loader (M25, v16 wire): the host image and its export
/// surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdBundleLoader {
    /// The host's path.
    pub name: String,
    /// The host's exported symbol names (scan order).
    pub exports: Vec<String>,
}

/// A section-alignment floor (M28, v19 wire): the `-sectalign` decision
/// for one (segment, section) pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdSectAlign {
    /// The segment name.
    pub segment: String,
    /// The section name.
    pub section: String,
    /// The alignment exponent (`align_log2`).
    pub align_log2: u8,
}

/// A section rename (M53, v39 wire): the source pair and the target
/// pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdSectionRename {
    /// The source segment.
    pub from_seg: String,
    /// The source section.
    pub from_sect: String,
    /// The target segment.
    pub to_seg: String,
    /// The target section.
    pub to_sect: String,
}

/// A symbol-order entry (M81, v47 wire): the optional object scope, the
/// symbol, and the diagnostics line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdOrderEntry {
    /// The object scope (`None` for a bare symbol).
    pub object: Option<String>,
    /// The symbol the rank entry names.
    pub symbol: String,
    /// The diagnostics line.
    pub line: u32,
}

/// The UUID source (M32/M114, v23→v65 wire): the three-value identity
/// alphabet a resident relink carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdUuidSource {
    /// Content-derived (the house default).
    Content,
    /// Random.
    Random,
    /// No UUID.
    None,
}

impl PgrdUuidSource {
    /// The wire byte (the v65 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Content => 0,
            Self::Random => 1,
            Self::None => 2,
        }
    }

    /// The source from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Content),
            1 => Some(Self::Random),
            2 => Some(Self::None),
            _ => None,
        }
    }
}

/// The dylib module contract (M119, v70 wire): the resolve shape a
/// resident relink plans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdModulePolicy {
    /// The multi-module default.
    MultiModule,
    /// The single-module resolve.
    SingleModule,
}

impl PgrdModulePolicy {
    /// The wire byte (the v70 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::MultiModule => 0,
            Self::SingleModule => 1,
        }
    }

    /// The policy from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::MultiModule),
            1 => Some(Self::SingleModule),
            _ => None,
        }
    }
}

/// The weak-reference-mismatches policy (M123, v74 wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdWeakReferenceMismatches {
    /// `-weak_reference_mismatches error` (the default).
    Error,
    /// Treat mismatched sites as weak.
    Weak,
    /// Treat mismatched sites as non-weak.
    NonWeak,
}

impl PgrdWeakReferenceMismatches {
    /// The wire byte (the v74 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Weak => 1,
            Self::NonWeak => 2,
        }
    }

    /// The policy from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Error),
            1 => Some(Self::Weak),
            2 => Some(Self::NonWeak),
            _ => None,
        }
    }
}

/// The commons resolution policy (M107, v58 wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdCommonsPolicy {
    /// The house default (ld64's tentative treatment).
    UseDylibs,
    /// Search dylibs for the definition.
    SearchDylibs,
    /// Use the external definition.
    UseExtern,
    /// Refuse the link.
    Error,
}

impl PgrdCommonsPolicy {
    /// The wire byte (the v58 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::UseDylibs => 0,
            Self::SearchDylibs => 1,
            Self::UseExtern => 2,
            Self::Error => 3,
        }
    }

    /// The policy from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::UseDylibs),
            1 => Some(Self::SearchDylibs),
            2 => Some(Self::UseExtern),
            3 => Some(Self::Error),
            _ => None,
        }
    }
}

/// The multiply-defined resolution policy (M108, v59 wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdMultiplyDefinedPolicy {
    /// Refuse the link (the default).
    Error,
    /// Warn and keep the first definition.
    Warning,
    /// Suppress the advisory.
    Suppress,
    /// Resolve by dynamic lookup.
    DynamicLookup,
}

impl PgrdMultiplyDefinedPolicy {
    /// The wire byte (the v59 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Warning => 1,
            Self::Suppress => 2,
            Self::DynamicLookup => 3,
        }
    }

    /// The policy from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Error),
            1 => Some(Self::Warning),
            2 => Some(Self::Suppress),
            3 => Some(Self::DynamicLookup),
            _ => None,
        }
    }
}

/// The read-only-relocations policy (M111, v62 wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdReadOnlyRelocs {
    /// Refuse the link (the default).
    Error,
    /// Warn about read-only targets.
    Warning,
    /// Suppress the pricing.
    Suppress,
}

impl PgrdReadOnlyRelocs {
    /// The wire byte (the v62 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Warning => 1,
            Self::Suppress => 2,
        }
    }

    /// The policy from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Error),
            1 => Some(Self::Warning),
            2 => Some(Self::Suppress),
            _ => None,
        }
    }
}

/// The CPU family (M10 rung 5 slice 2, v83 wire): the family a resident
/// relink produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PgrdCpuFamily {
    /// Arm64 (the default).
    Arm64,
    /// The X86_64 family.
    X86_64,
}

impl PgrdCpuFamily {
    /// The wire byte (the v83 alphabet).
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Arm64 => 0,
            Self::X86_64 => 1,
        }
    }

    /// The family from the wire byte (`None` off the alphabet).
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Arm64),
            1 => Some(Self::X86_64),
            _ => None,
        }
    }
}

/// The contracted `LinkConfig` — the FULL v1–v83 body
/// (`docs/contracts/peregrine.md`): every field peregrine's
/// `encode_config` writes, in its exact append order (the head the slice-a
/// contract pinned, the M9–M136 middle and tail). Flag fields are the wire
/// `u8` bytes (0/1); the `*_drop`/`*_off` names carry the wire's
/// suppression sense (the byte peregrine encodes as the negation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdLinkConfig {
    /// The output identifier (`v1 ident`).
    pub ident: String,
    /// The output file type (`v2 filetype`).
    pub filetype: PgrdFiletype,
    /// The entry symbol (`v3 entry_symbol`).
    pub entry_symbol: String,
    /// The platform (`v4 platform`).
    pub platform: u32,
    /// The deployment minimum (`v4 minos`).
    pub minos: u32,
    /// The SDK (`v4 sdk`).
    pub sdk: u32,
    /// `v5 dynamic_linker` (the wire `u8`).
    pub dynamic_linker: u8,
    /// `v5 fixup_chains` (the wire `u8`).
    pub fixup_chains: u8,
    /// `v5 adhoc` (the wire `u8`).
    pub adhoc: u8,
    /// `v5 flat_namespace` (the wire `u8`).
    pub flat_namespace: u8,
    /// `v6 undefined_policy`.
    pub undefined_policy: PgrdUndefinedPolicy,
    /// `v7 rpaths`.
    pub rpaths: Vec<String>,
    /// `v8 source_version` (`None` to omit).
    pub source_version: Option<u64>,
    /// `v9 install_name` (`None` to omit).
    pub install_name: Option<String>,
    /// `v10 current_version`.
    pub current_version: u32,
    /// `v10 compatibility_version`.
    pub compatibility_version: u32,
    /// `v11 exported_only` (`None` to omit).
    pub exported_only: Option<Vec<PgrdSymbolPattern>>,
    /// `v12 unexported`.
    pub unexported: Vec<PgrdSymbolPattern>,
    /// `v13 dead_strippable` (the wire `u8`).
    pub dead_strippable: u8,
    /// `v13 dead_strip` (the wire `u8`).
    pub dead_strip: u8,
    /// `v14 load_symbols` (`put_bytes` each).
    pub load_symbols: Vec<Vec<u8>>,
    /// `v15 icf`.
    pub icf: PgrdIcf,
    /// `v2 layout_slack` (`None` to omit).
    pub layout_slack: Option<PgrdLayoutSlack>,
    /// `v2 slack_anchor`.
    pub slack_anchor: Vec<PgrdSlackAnchor>,
    /// `v6–v61 dylibs`.
    pub dylibs: Vec<PgrdDylib>,
    /// `v6 chain_word_format`.
    pub chain_word_format: PgrdChainWordFormat,
    /// `v8 pagezero` (the validated `__PAGEZERO` vmsize).
    pub pagezero_vmsize: u64,
    /// `v9 init_offsets` (1 = the `__init_offsets` transform).
    pub init_offsets: u8,
    /// `v10 seg_prots`.
    pub seg_prots: Vec<PgrdSegProt>,
    /// `v11 stack_size` (`None` to omit).
    pub stack_size: Option<u64>,
    /// `v12 image_base` (`None` to omit).
    pub image_base: Option<u64>,
    /// `v13 umbrella`.
    pub umbrella: Vec<PgrdUmbrellaMember>,
    /// `v14 sub_clients`.
    pub sub_clients: Vec<String>,
    /// `v15 dyld_envs` (`DYLD_<var>=<value>` pairs).
    pub dyld_envs: Vec<String>,
    /// `v16 aliases`.
    pub aliases: Vec<PgrdAlias>,
    /// `v16 bundle_loader` (`None` to omit).
    pub bundle_loader: Option<PgrdBundleLoader>,
    /// `v17 dylinker` (`None` to omit).
    pub dylinker: Option<String>,
    /// `v18 no_pie` (the wire `u8`).
    pub no_pie: u8,
    /// `v19 sect_aligns`.
    pub sect_aligns: Vec<PgrdSectAlign>,
    /// `v20 header_pad` (`None` to omit).
    pub header_pad: Option<u64>,
    /// `v21` the data-in-code suppression byte (1 = the image drops
    /// `LC_DATA_IN_CODE`; peregrine encodes `!data_in_code`).
    pub data_in_code_drop: u8,
    /// `v22` the function-starts suppression byte.
    pub function_starts_drop: u8,
    /// `v23→v65 uuid_source`.
    pub uuid_source: PgrdUuidSource,
    /// `v66` the `ObjC` category-merging disable byte.
    pub objc_category_merging_off: u8,
    /// `v67 warn_commons` (the wire `u8`).
    pub warn_commons: u8,
    /// `v68 no_inits` (the wire `u8`).
    pub no_inits: u8,
    /// `v69 dtrace` (the wire `u8`).
    pub dtrace: u8,
    /// `v70 module_policy`.
    pub module_policy: PgrdModulePolicy,
    /// `v71 executable` (the explicit override byte).
    pub executable: u8,
    /// `v72 warn_duplicate` (the wire `u8`).
    pub warn_duplicate: u8,
    /// `v73 pie` (the positive-form twin of `no_pie`).
    pub pie: u8,
    /// `v74 weak_reference_mismatches`.
    pub weak_reference_mismatches: PgrdWeakReferenceMismatches,
    /// `v75 seg1addr` (`None` to omit).
    pub seg1addr: Option<u64>,
    /// `v76 force_cpusubtype_all` (the wire `u8`).
    pub force_cpusubtype_all: u8,
    /// `v77 subsections_via_symbols` (the wire `u8`).
    pub subsections_via_symbols: u8,
    /// `v78 interposable` (the wire `u8`).
    pub interposable: u8,
    /// `v79 application_extension` (the wire `u8`).
    pub application_extension: u8,
    /// `v24 keep_private_externs` (the wire `u8`).
    pub keep_private_externs: u8,
    /// `v25` the compact-unwind suppression byte.
    pub compact_unwind_drop: u8,
    /// `v26 header_pad_max_install_names` (the wire `u8`).
    pub header_pad_max_install_names: u8,
    /// `v27 make_undefined`.
    pub make_undefined: Vec<String>,
    /// `v28` the export-trie suppression byte.
    pub exported_symbols_drop: u8,
    /// `v29` the dedup-toggle-off byte (1 = D4 dedup disabled).
    pub deduplicate_off: u8,
    /// `v30 dead_strip_dylibs` (the wire `u8`).
    pub dead_strip_dylibs: u8,
    /// `v31 objc` (the wire `u8`).
    pub objc: u8,
    /// `v33 export_dynamic` (the wire `u8`).
    pub export_dynamic: u8,
    /// `v34` the branch-island suppression byte.
    pub branch_islands_drop: u8,
    /// `v35 init_symbol` (`None` to omit).
    pub init_symbol: Option<String>,
    /// `v49 term_symbol` (`None` to omit).
    pub term_symbol: Option<String>,
    /// `v50 named_uuid` (`None` to omit).
    pub named_uuid: Option<[u8; 16]>,
    /// `v36 no_weak_imports` (the wire `u8`).
    pub no_weak_imports: u8,
    /// `v37 allow_stack_execute` (the wire `u8`).
    pub allow_stack_execute: u8,
    /// `v38 no_dead_strip_inits_and_terms` (the wire `u8`).
    pub no_dead_strip_inits_and_terms: u8,
    /// `v39 renames`.
    pub renames: Vec<PgrdSectionRename>,
    /// `v47 symbol_order` (`None` to omit).
    pub symbol_order: Option<Vec<PgrdOrderEntry>>,
    /// `M91 cstring_order` (`None` to omit).
    pub cstring_order: Option<Vec<Vec<u8>>>,
    /// `v53 bind_at_load` (the wire `u8`).
    pub bind_at_load: u8,
    /// `v55 keep_local_symbols` (the wire `u8`).
    pub keep_local_symbols: u8,
    /// `v56 strip_debug` (the wire `u8`).
    pub strip_debug: u8,
    /// `v58 commons`.
    pub commons: PgrdCommonsPolicy,
    /// `v59 multiply_defined`.
    pub multiply_defined: PgrdMultiplyDefinedPolicy,
    /// `v60 fatal_warnings` (the wire `u8`).
    pub fatal_warnings: u8,
    /// `v80 suppress_warnings` (the wire `u8`).
    pub suppress_warnings: u8,
    /// `v81 whats_loaded` (the wire `u8`).
    pub whats_loaded: u8,
    /// `v82 warn_unused_dylibs` (the wire `u8`).
    pub warn_unused_dylibs: u8,
    /// `v62 read_only_relocs`.
    pub read_only_relocs: PgrdReadOnlyRelocs,
    /// `v63 print_statistics` (the wire `u8`).
    pub print_statistics: u8,
    /// `v64 trace_refs` (the wire `u8`).
    pub trace_refs: u8,
    /// `v83 cpu`.
    pub cpu: PgrdCpuFamily,
}

impl Default for PgrdLinkConfig {
    /// Peregrine's `LinkConfig::default()` as the wire carries it (the
    /// same values peregrine's `Default` impl names).
    fn default() -> Self {
        Self {
            ident: String::new(),
            filetype: PgrdFiletype::Execute,
            entry_symbol: "_main".to_owned(),
            platform: 1,
            minos: 0x000C_0000,
            sdk: 0x000E_0400,
            dynamic_linker: 1,
            fixup_chains: 1,
            adhoc: 1,
            flat_namespace: 0,
            undefined_policy: PgrdUndefinedPolicy::Error,
            rpaths: Vec::new(),
            source_version: None,
            install_name: None,
            current_version: 0,
            compatibility_version: 0,
            exported_only: None,
            unexported: Vec::new(),
            dead_strippable: 0,
            dead_strip: 0,
            load_symbols: Vec::new(),
            icf: PgrdIcf::None,
            layout_slack: None,
            slack_anchor: Vec::new(),
            dylibs: Vec::new(),
            chain_word_format: PgrdChainWordFormat::Offset64,
            pagezero_vmsize: 0x1_0000_0000,
            init_offsets: 0,
            seg_prots: Vec::new(),
            stack_size: None,
            image_base: None,
            umbrella: Vec::new(),
            sub_clients: Vec::new(),
            dyld_envs: Vec::new(),
            aliases: Vec::new(),
            bundle_loader: None,
            dylinker: None,
            no_pie: 0,
            sect_aligns: Vec::new(),
            header_pad: None,
            data_in_code_drop: 0,
            function_starts_drop: 0,
            uuid_source: PgrdUuidSource::Content,
            objc_category_merging_off: 0,
            warn_commons: 0,
            no_inits: 0,
            dtrace: 0,
            module_policy: PgrdModulePolicy::MultiModule,
            executable: 0,
            warn_duplicate: 0,
            pie: 0,
            weak_reference_mismatches: PgrdWeakReferenceMismatches::Error,
            seg1addr: None,
            force_cpusubtype_all: 0,
            subsections_via_symbols: 0,
            interposable: 0,
            application_extension: 0,
            keep_private_externs: 0,
            compact_unwind_drop: 0,
            header_pad_max_install_names: 0,
            make_undefined: Vec::new(),
            exported_symbols_drop: 0,
            deduplicate_off: 0,
            dead_strip_dylibs: 0,
            objc: 0,
            export_dynamic: 0,
            branch_islands_drop: 0,
            init_symbol: None,
            term_symbol: None,
            named_uuid: None,
            no_weak_imports: 0,
            allow_stack_execute: 0,
            no_dead_strip_inits_and_terms: 0,
            renames: Vec::new(),
            symbol_order: None,
            cstring_order: None,
            bind_at_load: 0,
            keep_local_symbols: 1,
            strip_debug: 0,
            commons: PgrdCommonsPolicy::UseDylibs,
            multiply_defined: PgrdMultiplyDefinedPolicy::Error,
            fatal_warnings: 0,
            suppress_warnings: 0,
            whats_loaded: 0,
            warn_unused_dylibs: 0,
            read_only_relocs: PgrdReadOnlyRelocs::Error,
            print_statistics: 0,
            trace_refs: 0,
            cpu: PgrdCpuFamily::Arm64,
        }
    }
}

/// The contracted `LinkRequest` body (`docs/contracts/peregrine.md`): the
/// `PROTO_VERSION` + the [`PgrdLinkConfig`] + the 16 tail fields peregrine's
/// `LinkRequest::encode` writes in order. Flag fields are the wire `u8`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdLinkRequest {
    /// The contracted link config.
    pub config: PgrdLinkConfig,
    /// `force_load` payloads.
    pub force_load: Vec<Vec<u8>>,
    /// The link inputs.
    pub inputs: Vec<PgrdInputEntry>,
    /// The archives.
    pub archives: Vec<PgrdArchiveEntry>,
    /// The record payload (`None` to omit).
    pub record: Option<Vec<u8>>,
    /// Whether to record the resolution (the wire `u8`).
    pub record_resolution: u8,
    /// The previous output hash (the warm-relink key, `None` for cold).
    pub prev_output: Option<[u8; 32]>,
    /// Whether to audit (the wire `u8`).
    pub audit: u8,
    /// Whether to request tiles (the warm relink, the wire `u8`).
    pub tiles: u8,
    /// Whether to request the time report (the wire `u8`).
    pub time: u8,
    /// Whether to request the trace timeline (the wire `u8`).
    pub trace: u8,
    /// Whether to verify (the wire `u8`).
    pub verify: u8,
    /// The verify check set (`None` to omit).
    pub verify_checks: Option<String>,
    /// The `why_export` names.
    pub why_export: Vec<String>,
    /// Whether to request `why_load` (the wire `u8`).
    pub why_load: u8,
    /// Whether to request the link map (the wire `u8`).
    pub map: u8,
    /// The `why_live` names.
    pub why_live: Vec<String>,
}

/// A pgrd frame: one of the nine wire messages. The `Link` and `Image`
/// variants are boxed so the enum stays pointer-sized (the bodies are
/// large; the codec never constructs them on the hot path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PgrdFrame {
    /// `HELLO`: the client's `PROTO_VERSION`.
    Hello {
        /// The proto the client speaks.
        proto: u32,
    },
    /// `HELLO_ACK`: the daemon's proto and version string.
    HelloAck {
        /// The proto the daemon speaks.
        proto: u32,
        /// The daemon's version string.
        version: String,
    },
    /// `LINK`: the link request body.
    Link(Box<PgrdLinkRequest>),
    /// `NEED`: the content hashes the daemon requests.
    Need(Vec<[u8; 32]>),
    /// `BLOB`: content for one requested hash.
    Blob {
        /// The hash this blob satisfies.
        hash: [u8; 32],
        /// The blob length.
        len: u64,
        /// The blob bytes.
        bytes: Vec<u8>,
    },
    /// `IMAGE`: the image reply (cold full image, or warm tiles + hash).
    Image(Box<PgrdImage>),
    /// `ERROR`: a daemon-side error message.
    Error(String),
    /// `SHUTDOWN`: the client's shutdown signal.
    Shutdown,
    /// `BYE`: the daemon's goodbye.
    Bye,
}

/// The `IMAGE` body — the REAL reply shape (v5 + the v40–v64 tails): the
/// layout identity, the fusion tail (the patch outcome, the refreshed
/// record, the audit verdict — each a present-byte option), the image
/// tail (the tile stream or the full image), then the report/advisory
/// tails the request's flags select and the always-present reference
/// trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdImage {
    /// The entry offset (`u64 entryoff`).
    pub entryoff: u64,
    /// The fixup-slot count (`u64 fixup_slots`).
    pub fixup_slots: u64,
    /// The cache hit count.
    pub hits: u32,
    /// The cache miss count.
    pub misses: u32,
    /// The patch outcome (`None` on a full link).
    pub patch: Option<PgrdPatchOutcome>,
    /// The refreshed record (`None` when the link captured none).
    pub record: Option<Vec<u8>>,
    /// The audit verdict (`None` unless asked and patched).
    pub audit: Option<PgrdAuditOutcome>,
    /// The image payload: tiles (the warm relink) or the full image bytes.
    pub body: PgrdImageBody,
    /// The v40 time report (`None` when the request did not ask).
    pub time_report: Option<PgrdTimeReport>,
    /// The v41 rendered timeline (`None` when the request did not ask).
    pub trace_json: Option<String>,
    /// The v43 verify verdict document (`None` when the request did not
    /// ask; the JSON rides verbatim).
    pub verify_report: Option<String>,
    /// The v45 provenance answers (`None` when the request did not ask).
    pub provenance: Option<PgrdProvenance>,
    /// The v46 link map document (`None` when the request did not ask).
    pub map_text: Option<String>,
    /// The v54 unresolved-open entries (the exit policy's advisory).
    pub policy_warnings: Vec<String>,
    /// The v59 collision entries.
    pub multiply_warnings: Vec<String>,
    /// The v67 common-symbol advisory entries.
    pub commons_warnings: Vec<String>,
    /// The v72 duplicate-symbol advisory entries.
    pub duplicate_warnings: Vec<String>,
    /// The v81 loaded-object inventory.
    pub loaded_objects: Vec<String>,
    /// The v82 unused-dylib advisory entries.
    pub unused_dylibs: Vec<String>,
    /// The v63 link-statistics report (`None` when the request did not
    /// ask).
    pub statistics: Option<PgrdStatistics>,
    /// The v64 reference trace (the present byte always rides on the
    /// wire; the list may be empty).
    pub references: Vec<PgrdReference>,
}

/// The patch outcome of a warm relink (the M9 fusion tail, v3 wire).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdPatchOutcome {
    /// The bytes the patch wrote.
    pub bytes_patched: u64,
    /// The dirty tile count.
    pub dirty_tiles: u32,
    /// The total tile count.
    pub total_tiles: u32,
    /// Whether the image was untouched (the wire `u8`).
    pub untouched: u8,
}

/// The audit verdict (the M9 GA rung 2 tail, v4 wire).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdAuditOutcome {
    /// Whether the sampled identity held (the wire `u8`).
    pub identity_ok: u8,
    /// Whether a divergence was healed in memory (the wire `u8`).
    pub healed: u8,
    /// The blocking verify issues (empty when none).
    pub verify_blocking: Vec<String>,
}

/// One reference-trace event (the v64 tail): the symbol and the object
/// that referenced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdReference {
    /// The referenced symbol name.
    pub name: String,
    /// The referencing object (verbatim).
    pub from: String,
}

/// The link-statistics report (the v63 tail).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdStatistics {
    /// The linked object count.
    pub objects: u64,
    /// The interned name count.
    pub interned: u64,
    /// The fixup-slot count.
    pub fixup_slots: u64,
    /// The image byte count.
    pub bytes: u64,
    /// The wall-clock span, in nanoseconds.
    pub wall_nanos: u64,
}

/// The provenance answers (the v45 tail): the export and liveness
/// renders plus the optional load report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdProvenance {
    /// The `why_export` answers (name, render) pairs.
    pub exports: Vec<(String, String)>,
    /// The `why_load` render (`None` when not asked).
    pub loads: Option<String>,
    /// The `why_live` answers (name, render) pairs.
    pub lives: Vec<(String, String)>,
}

/// One time-report phase event (the v40 tail): the raw phase/detail
/// tokens peregrine's `Phase`/`PhaseDetail` alphabets name, the detail's
/// flag and count payloads, and the elapsed span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdPhaseEvent {
    /// The phase token (`Parse`=0 … `Flush`=13).
    pub phase: u8,
    /// The detail kind token (0–13, the `PhaseDetail` alphabet).
    pub kind: u8,
    /// The detail's flag bytes (kinds 3, 4, 11).
    pub flags: Vec<u8>,
    /// The detail's count payloads (the `u64` rows).
    pub counts: Vec<u64>,
    /// The elapsed span, in microseconds.
    pub elapsed_us: u64,
}

/// The time report (the v40 tail): the phase events, the notes and the
/// optional emit/total spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdTimeReport {
    /// The phase events in report order.
    pub phases: Vec<PgrdPhaseEvent>,
    /// The report notes.
    pub notes: Vec<String>,
    /// The emit span, in microseconds (`None` when absent).
    pub emit_us: Option<u64>,
    /// The total span, in microseconds (`None` when absent).
    pub total_us: Option<u64>,
}

/// The per-detail-kind payload arity of the time-report alphabet: the
/// `(flags, counts)` each detail kind writes (0–13).
const PHASE_DETAIL_ARITY: [(usize, usize); 14] = [
    (0, 1), // 0 Objects
    (0, 1), // 1 Members
    (0, 1), // 2 Names
    (1, 0), // 3 Winners
    (1, 0), // 4 Live
    (0, 1), // 5 Folded
    (0, 2), // 6 Planned
    (0, 1), // 7 Reloc
    (0, 1), // 8 Gate
    (0, 2), // 9 Plan
    (0, 2), // 10 Patch
    (1, 1), // 11 Audit
    (0, 2), // 12 Emitted
    (0, 2), // 13 Flushed
];

/// The `IMAGE` body branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PgrdImageBody {
    /// The cold full image: `u64 len` + image bytes.
    Cold {
        /// The full image bytes.
        bytes: Vec<u8>,
    },
    /// The warm relink: the final size, the changed tiles and the image hash.
    Warm {
        /// The final image size.
        final_size: u64,
        /// The changed tiles (`offset` + bytes each).
        tiles: Vec<PgrdTile>,
        /// The SHA-256 image hash the client verifies.
        image_hash: [u8; 32],
    },
}

/// A changed tile in the warm-relink image stream: the offset and the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdTile {
    /// The image offset where the tile is written.
    pub offset: u64,
    /// The tile bytes.
    pub bytes: Vec<u8>,
}

/// The transport the [`PgrdClient`] speaks over: read/write pgrd frames.
/// The T2 [`ScriptedTransport`] and the T3 real-socket transport (under the
/// `real-pgrd` feature, macOS only) both implement this seam.
pub trait PgrdTransport {
    /// Writes a frame to the transport.
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdFrameMalformed`] (`HBR-0730`) when the transport
    /// cannot accept the frame (a closed/crashed daemon mid-relink).
    fn write_frame(&mut self, frame: &PgrdFrame) -> Result<(), LinkError>;

    /// Reads the next frame from the transport.
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdDaemonCrash`] (`HBR-0733`) when the transport closes
    /// mid-relink (the A3 fault); [`LinkError::PgrdFrameMalformed`] for a
    /// malformed frame; [`LinkError::PgrdTagUnknown`] for an unknown tag.
    fn read_frame(&mut self) -> Result<PgrdFrame, LinkError>;
}

/// The scripted transport (T2): a queue of frames to serve on read and a
/// record of the frames written. Used by the acceptance pins and the
/// recorded-frame conformance tests; the `real-pgrd` feature gates the
/// real-socket transport.
#[derive(Debug, Default)]
pub struct ScriptedTransport {
    inbound: std::collections::VecDeque<PgrdFrame>,
    outbound: Vec<PgrdFrame>,
    eof: bool,
}

impl ScriptedTransport {
    /// Builds an empty scripted transport.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues the frames the transport will serve on subsequent reads.
    #[must_use]
    pub fn with_inbound(mut self, frames: Vec<PgrdFrame>) -> Self {
        self.inbound.extend(frames);
        self
    }

    /// Marks the transport as crashed: the next read returns
    /// `PgrdDaemonCrash` (the A3 fault-injection seam).
    #[must_use]
    pub fn crash(mut self) -> Self {
        self.eof = true;
        self
    }

    /// The frames the client wrote to this transport, in write order.
    #[must_use]
    pub fn outbound(&self) -> &[PgrdFrame] {
        &self.outbound
    }
}

impl PgrdTransport for ScriptedTransport {
    fn write_frame(&mut self, frame: &PgrdFrame) -> Result<(), LinkError> {
        if self.eof {
            return Err(LinkError::PgrdDaemonCrash {
                detail: "the scripted transport is crashed".to_owned(),
            });
        }
        self.outbound.push(frame.clone());
        Ok(())
    }

    fn read_frame(&mut self) -> Result<PgrdFrame, LinkError> {
        if let Some(frame) = self.inbound.pop_front() {
            return Ok(frame);
        }
        // An exhausted or crashed transport is the A3 fault: the daemon
        // closed the connection mid-relink.
        Err(LinkError::PgrdDaemonCrash {
            detail: if self.eof {
                "the daemon closed the connection".to_owned()
            } else {
                "the daemon offered no further frames".to_owned()
            },
        })
    }
}

/// The resident-daemon client: speaks the contracted wire over a
/// [`PgrdTransport`], hard-gated on the pinned `PROTO_VERSION` (A1) and the
/// pinned release tag in `peregrine.lock`. The handshake refusal is the
/// safety net the wire churn demands; the warm relink (A2/A3) lives in the
/// `relink` path.
#[derive(Clone, Copy)]
pub struct PgrdClient<'a> {
    pin: &'a PeregrinePin,
}

impl<'a> PgrdClient<'a> {
    /// Builds the client over the pinned peregrine contract.
    #[must_use]
    pub fn new(pin: &'a PeregrinePin) -> Self {
        Self { pin }
    }

    /// The pinned `PROTO_VERSION` the client speaks.
    #[must_use]
    pub const fn proto_version(&self) -> u32 {
        // The pin's recorded proto (HM-59's contract surface) when present,
        // else the codec's constant (the unpinned default still hard-gates).
        match self.pin.proto_version {
            Some(proto) => proto,
            None => PGRD_PROTO_VERSION,
        }
    }

    /// Runs the handshake: sends `HELLO { proto }`, reads `HELLO_ACK`, and
    /// refuses to speak when the daemon's proto mismatches the pinned
    /// contract (A1: `HBR-0729`). The refusal is the fallback signal — the
    /// caller journals an `Event::Fallback` reason and falls back to the
    /// one-shot [`crate::PeregrineLinker`] then [`crate::Ld64Linker`].
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdProtoMismatch`] (`HBR-0729`) when the daemon's proto
    /// does not match the pinned contract; [`LinkError::PgrdDaemonCrash`]
    /// (`HBR-0733`) when the transport closes before the ack;
    /// [`LinkError::PgrdFrameMalformed`] (`HBR-0730`) for a malformed ack.
    pub fn consult(&self, transport: &mut dyn PgrdTransport) -> Result<PgrdHandshake, LinkError> {
        let ours = self.proto_version();
        transport.write_frame(&PgrdFrame::Hello { proto: ours })?;
        let ack = transport.read_frame()?;
        let PgrdFrame::HelloAck { proto, version } = ack else {
            return Err(LinkError::PgrdFrameMalformed {
                detail: "the daemon did not reply with HELLO_ACK".to_owned(),
            });
        };
        if proto != ours {
            return Err(LinkError::PgrdProtoMismatch {
                pinned: ours,
                daemon: proto,
                version,
            });
        }
        Ok(PgrdHandshake { proto, version })
    }

    /// Runs a warm relink over the resident daemon: handshake (A1) →
    /// `LINK` → the `NEED`/`BLOB` content fetch → `IMAGE` → hash-verify →
    /// atomic-rename write-through. The image is written to a sibling temp
    /// path and `rename`d into place only after the warm-relink
    /// `image_hash` verifies against the SHA-256 of the reassembled image
    /// (A2); a daemon crash mid-relink (the transport closes after `LINK`)
    /// leaves the previous output intact (A3, `HBR-0733`). The previous
    /// output is never partially overwritten. The `previous` bytes are the
    /// warm reassembly's base (the changed-tile stream patches them); a
    /// cold request may pass `None`.
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdProtoMismatch`] (`HBR-0729`) on a handshake
    /// mismatch; [`LinkError::PgrdDaemonCrash`] (`HBR-0733`) when the
    /// transport closes mid-relink; [`LinkError::PgrdImageHashMismatch`]
    /// (`HBR-0732`) when the warm-relink image hash does not verify;
    /// [`LinkError::PgrdFrameMalformed`] (`HBR-0730`) when a needed blob is
    /// missing or a frame is unexpected.
    pub fn relink(
        &self,
        transport: &mut dyn PgrdTransport,
        request: &PgrdLinkRequest,
        output: &Path,
        blobs: &dyn BlobSource,
        previous: Option<&[u8]>,
    ) -> Result<PgrdRelinkOutcome, LinkError> {
        self.consult(transport)?;
        transport.write_frame(&PgrdFrame::Link(Box::new(request.clone())))?;
        let image = drive_blob_exchange(transport, request, blobs, previous)?;
        let digest = content_hash(&image.bytes);
        // A2: the warm-relink image hash verified inside the reassembly
        // (`apply_warm_tiles` refuses a mismatch before any byte is
        // written) — the write-through below only sees a verified image.
        // A3: write through a sibling temp and rename into place — a crash
        // before the rename leaves the previous output intact.
        let temp = atomic_temp(output);
        if let Err(error) = std::fs::write(&temp, &image.bytes) {
            let _ = std::fs::remove_file(&temp);
            return Err(LinkError::PgrdFrameMalformed {
                detail: format!("the output temp write failed: {error}"),
            });
        }
        if let Err(error) = std::fs::rename(&temp, output) {
            let _ = std::fs::remove_file(&temp);
            return Err(LinkError::PgrdFrameMalformed {
                detail: format!("the atomic rename failed: {error}"),
            });
        }
        Ok(PgrdRelinkOutcome {
            digest,
            hits: image.hits,
            misses: image.misses,
        })
    }

    /// Runs the resident relink and maps any refusal into a [`ResidentOutcome`]
    /// the link session journals as an `Event::Fallback` reason before
    /// falling back to the one-shot [`crate::PeregrineLinker`] then
    /// [`crate::Ld64Linker`] (A1). A `Linked` outcome is a verified warm
    /// relink; a `Fallback` outcome carries the typed reason (the
    /// `HBR-07xx` diagnostic message) the session journals — never a silent
    /// fall-through.
    #[must_use]
    pub fn resident_or_fallback(
        &self,
        transport: &mut dyn PgrdTransport,
        request: &PgrdLinkRequest,
        output: &Path,
        blobs: &dyn BlobSource,
        previous: Option<&[u8]>,
    ) -> ResidentOutcome {
        match self.relink(transport, request, output, blobs, previous) {
            Ok(outcome) => ResidentOutcome::Linked(outcome),
            Err(error) => ResidentOutcome::Fallback {
                reason: error.diagnostic().message().to_owned(),
            },
        }
    }
}

/// The outcome of a resident relink attempt: a verified warm link, or the
/// typed fallback reason the session journals (A1) before the one-shot
/// ladder runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResidentOutcome {
    /// The resident daemon linked and the image verified.
    Linked(PgrdRelinkOutcome),
    /// The resident daemon refused (proto mismatch, crash, hash mismatch,
    /// …); the `reason` is the journaled `Event::Fallback` reason.
    Fallback {
        /// The `HBR-07xx` diagnostic message (the journaled fallback reason).
        reason: String,
    },
}

/// Drives the `NEED`/`BLOB` exchange until the daemon replies `IMAGE`,
/// then reassembles the image (cold bytes or warm tiles).
fn drive_blob_exchange(
    transport: &mut dyn PgrdTransport,
    request: &PgrdLinkRequest,
    blobs: &dyn BlobSource,
    previous: Option<&[u8]>,
) -> Result<ReassembledImage, LinkError> {
    loop {
        let frame = transport.read_frame()?;
        match frame {
            PgrdFrame::Need(hashes) => {
                for hash in hashes {
                    let bytes = blobs
                        .blob(&hash)
                        .ok_or_else(|| LinkError::PgrdFrameMalformed {
                            detail: format!(
                                "the daemon requested a blob hobereau cannot serve: {}",
                                hex(&hash)
                            ),
                        })?;
                    transport.write_frame(&PgrdFrame::Blob {
                        hash,
                        len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                        bytes,
                    })?;
                }
            }
            PgrdFrame::Image(image) => {
                return reassemble(*image, request.tiles != 0, previous);
            }
            PgrdFrame::Error(message) => {
                return Err(LinkError::PgrdFrameMalformed {
                    detail: format!("the daemon reported an error: {message}"),
                });
            }
            other => {
                return Err(LinkError::PgrdFrameMalformed {
                    detail: format!(
                        "the daemon sent an unexpected frame after LINK: {:?}",
                        other.tag()
                    ),
                });
            }
        }
    }
}

/// The reassembled image plus its cache counters.
struct ReassembledImage {
    bytes: Vec<u8>,
    hits: u32,
    misses: u32,
}

/// Reassembles the daemon's `IMAGE` into the final image bytes.
///
/// The cold branch's bytes are the full image. The warm branch's
/// changed-tile stream patches the PREVIOUS output (peregrine ships only
/// the dirty 16 KiB tiles; an untouched relink ships nothing): the base is
/// resized to `final_size`, the tiles are written at their offsets, and
/// the daemon's `image_hash` must verify against the SHA-256 of the
/// result — an unverifiable reassembly refuses, never writes. A warm
/// branch without the previous output bytes (or for a request that did
/// not ask for tiles) is malformed, never silently reassembled.
fn reassemble(
    image: PgrdImage,
    tiles_requested: bool,
    previous: Option<&[u8]>,
) -> Result<ReassembledImage, LinkError> {
    let PgrdImage {
        hits, misses, body, ..
    } = image;
    match body {
        PgrdImageBody::Cold { bytes } => Ok(ReassembledImage {
            bytes,
            hits,
            misses,
        }),
        PgrdImageBody::Warm {
            final_size,
            tiles,
            image_hash,
        } => {
            if !tiles_requested {
                return Err(malformed("the daemon sent warm tiles for a cold request"));
            }
            let bytes = apply_warm_tiles(final_size, tiles, previous, &image_hash)?;
            Ok(ReassembledImage {
                bytes,
                hits,
                misses,
            })
        }
    }
}

/// The public warm-reassembly seam: the cold branch returns the full
/// image; the warm branch patches the previous output and hash-verifies
/// the result (the same face [`PgrdClient::relink`] drives).
///
/// # Errors
///
/// [`LinkError::PgrdFrameMalformed`] when the warm branch has no previous
/// output to patch; [`LinkError::PgrdImageHashMismatch`] when the
/// reassembled image does not verify against the daemon's `image_hash`.
pub fn reassemble_warm(image: &PgrdImage, previous: Option<&[u8]>) -> Result<Vec<u8>, LinkError> {
    match &image.body {
        PgrdImageBody::Cold { bytes } => Ok(bytes.clone()),
        PgrdImageBody::Warm {
            final_size,
            tiles,
            image_hash,
        } => apply_warm_tiles(*final_size, tiles.clone(), previous, image_hash),
    }
}

/// Applies a warm tile stream onto the previous output: the base is
/// resized to `final_size` (the incremental relink may grow or shrink the
/// image), the tiles are written at their offsets, and the result must
/// hash to the daemon's asserted image.
fn apply_warm_tiles(
    final_size: u64,
    tiles: Vec<PgrdTile>,
    previous: Option<&[u8]>,
    image_hash: &[u8; 32],
) -> Result<Vec<u8>, LinkError> {
    let previous = previous.ok_or_else(|| {
        malformed("the warm relink shipped a tile stream without the previous output")
    })?;
    let final_size = usize::try_from(final_size)
        .map_err(|_| malformed("the warm image final_size overflows usize"))?;
    let mut bytes = previous.to_vec();
    bytes.resize(final_size, 0);
    for tile in tiles {
        let offset = usize::try_from(tile.offset)
            .map_err(|_| malformed("a warm tile offset overflows usize"))?;
        let end = offset
            .checked_add(tile.bytes.len())
            .ok_or_else(|| malformed("a warm tile overflows the image"))?;
        if end > final_size {
            return Err(malformed("a warm tile writes past the image end"));
        }
        bytes[offset..end].copy_from_slice(&tile.bytes);
    }
    let digest = content_hash(&bytes);
    if digest != *image_hash {
        return Err(LinkError::PgrdImageHashMismatch {
            detail: format!("expected {}, reassembled {}", hex(image_hash), hex(&digest)),
        });
    }
    Ok(bytes)
}

/// The sibling temp path the atomic write-through uses (`<output>.pgrd-tmp`).
fn atomic_temp(output: &Path) -> std::path::PathBuf {
    let mut temp = output.to_path_buf();
    let file_name = output.file_name().map_or_else(
        || "output".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    temp.set_file_name(format!("{file_name}.pgrd-tmp"));
    temp
}

/// A successful handshake: the daemon's proto and version string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdHandshake {
    /// The proto the daemon speaks (matches the pinned contract).
    pub proto: u32,
    /// The daemon's version string.
    pub version: String,
}

/// The source the [`PgrdClient`] draws blobs from to answer the daemon's
/// `NEED` hashes (the inputs and archives the link carries, keyed by their
/// SHA-256 content hashes). The T2 `VecBlobSource` and the real on-disk
/// source both implement this seam.
pub trait BlobSource {
    /// The blob for `hash`, or `None` when hobereau cannot serve it (the
    /// client refuses the relink rather than sending nothing).
    fn blob(&self, hash: &[u8; 32]) -> Option<Vec<u8>>;
}

/// A `BTreeMap`-backed blob source (T2): the test/example harness that
/// serves blobs keyed by their SHA-256 content hashes.
#[derive(Debug, Default, Clone)]
pub struct VecBlobSource {
    blobs: std::collections::BTreeMap<[u8; 32], Vec<u8>>,
}

impl VecBlobSource {
    /// Builds an empty blob source.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts `bytes` keyed by their SHA-256 content hash (the caller
    /// computes the hash via [`content_hash`] to wire it into a request).
    #[must_use]
    pub fn insert(mut self, bytes: Vec<u8>) -> Self {
        let hash = content_hash(&bytes);
        self.blobs.insert(hash, bytes);
        self
    }
}

impl BlobSource for VecBlobSource {
    fn blob(&self, hash: &[u8; 32]) -> Option<Vec<u8>> {
        self.blobs.get(hash).cloned()
    }
}

/// The outcome of a successful warm relink: the verified image digest and
/// the daemon's cache counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PgrdRelinkOutcome {
    /// The SHA-256 of the reassembled image (the verified output digest).
    pub digest: [u8; 32],
    /// The daemon's cache hit count.
    pub hits: u32,
    /// The daemon's cache miss count.
    pub misses: u32,
}

/// SHA-256 `content_hash` over `bytes` (the peregrine wire's content hash;
/// `docs/contracts/peregrine.md`). The `NEED`/`BLOB` exchange carries
/// content by these 32-byte hashes.
#[must_use]
pub fn content_hash(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

/// Lowercase hex of a 32-byte hash (the peregrine wire's `hex`).
#[must_use]
pub fn hex(hash: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in hash {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

// --- the codec: frame read/write + the contracted body encode/decode ---

/// Writes a `u32 LE` to `out`.
fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Writes a `u64 LE` to `out`.
fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Writes a `u8` to `out`.
fn put_u8(out: &mut Vec<u8>, value: u8) {
    out.push(value);
}

/// Writes a length-prefixed byte string (`u32 LE len` + bytes) to `out`.
fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    put_u32(out, len);
    out.extend_from_slice(bytes);
}

/// Writes a length-prefixed string (delegating to `put_bytes`).
fn put_str(out: &mut Vec<u8>, string: &str) {
    put_bytes(out, string.as_bytes());
}

/// Writes an optional string (`u8` present byte + string when present).
fn put_opt_str(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(string) => {
            put_u8(out, 1);
            put_str(out, string);
        }
        None => put_u8(out, 0),
    }
}

/// Writes a raw 32-byte hash (no length prefix).
fn put_hash(out: &mut Vec<u8>, hash: &[u8; 32]) {
    out.extend_from_slice(hash);
}

/// Writes a present-byte optional.
fn put_opt(out: &mut Vec<u8>, present: bool) {
    put_u8(out, u8::from(present));
}

/// Writes a symbol pattern (kind byte + source bytes).
fn put_pattern(out: &mut Vec<u8>, pattern: &PgrdSymbolPattern) {
    put_u8(out, pattern.kind());
    put_bytes(out, pattern.source().as_bytes());
}

/// The read cursor over a frame body: little-endian, length-prefixed, with
/// the `done` discipline that refuses trailing bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], LinkError> {
        let end = self
            .at
            .checked_add(count)
            .ok_or_else(|| malformed("the frame body overflows"))?;
        if end > self.bytes.len() {
            return Err(malformed("the frame body is truncated"));
        }
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, LinkError> {
        let slice = self.take(1)?;
        Ok(slice[0])
    }

    fn u32(&mut self) -> Result<u32, LinkError> {
        let slice = self.take(4)?;
        Ok(u32::from_le_bytes(
            slice.try_into().expect("exactly four bytes"),
        ))
    }

    fn u64(&mut self) -> Result<u64, LinkError> {
        let slice = self.take(8)?;
        Ok(u64::from_le_bytes(
            slice.try_into().expect("exactly eight bytes"),
        ))
    }

    fn bytes(&mut self) -> Result<Vec<u8>, LinkError> {
        let len = self.u32()?;
        let len = usize::try_from(len).map_err(|_| malformed("the byte length overflows usize"))?;
        Ok(self.take(len)?.to_vec())
    }

    fn str(&mut self) -> Result<String, LinkError> {
        let bytes = self.bytes()?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn opt_str(&mut self) -> Result<Option<String>, LinkError> {
        Ok(if self.u8()? != 0 {
            Some(self.str()?)
        } else {
            None
        })
    }

    fn hash(&mut self) -> Result<[u8; 32], LinkError> {
        let slice = self.take(32)?;
        Ok(slice.try_into().expect("exactly thirty-two bytes"))
    }

    /// Reads a fixed 16-byte array (the named-UUID row).
    fn array16(&mut self) -> Result<[u8; 16], LinkError> {
        let slice = self.take(16)?;
        Ok(slice.try_into().expect("exactly sixteen bytes"))
    }

    fn done(&mut self) -> Result<(), LinkError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(malformed("the frame body carries trailing bytes"))
        }
    }
}

/// Builds a `PgrdFrameMalformed` error with `detail`.
fn malformed(detail: &str) -> LinkError {
    LinkError::PgrdFrameMalformed {
        detail: detail.to_owned(),
    }
}

impl PgrdLinkConfig {
    /// Encodes the config into `out` (the head through the umbrella
    /// region), then hands the tail off to [`Self::encode_tail`] (the
    /// split keeps each half under the function-size budget; the wire
    /// order is one continuous append sequence).
    fn encode(&self, out: &mut Vec<u8>) {
        put_str(out, &self.ident);
        put_u8(out, self.filetype.as_u8());
        put_str(out, &self.entry_symbol);
        put_u32(out, self.platform);
        put_u32(out, self.minos);
        put_u32(out, self.sdk);
        put_u8(out, self.dynamic_linker);
        put_u8(out, self.fixup_chains);
        put_u8(out, self.adhoc);
        put_u8(out, self.flat_namespace);
        put_u8(out, self.undefined_policy.as_u8());
        put_u32(out, u32::try_from(self.rpaths.len()).unwrap_or(u32::MAX));
        for path in &self.rpaths {
            put_str(out, path);
        }
        match self.source_version {
            Some(version) => {
                put_opt(out, true);
                put_u64(out, version);
            }
            None => put_opt(out, false),
        }
        put_opt_str(out, self.install_name.as_deref());
        put_u32(out, self.current_version);
        put_u32(out, self.compatibility_version);
        match &self.exported_only {
            Some(patterns) => {
                put_opt(out, true);
                put_u32(out, u32::try_from(patterns.len()).unwrap_or(u32::MAX));
                for pattern in patterns {
                    put_pattern(out, pattern);
                }
            }
            None => put_opt(out, false),
        }
        put_u32(
            out,
            u32::try_from(self.unexported.len()).unwrap_or(u32::MAX),
        );
        for pattern in &self.unexported {
            put_pattern(out, pattern);
        }
        put_u8(out, self.dead_strippable);
        put_u8(out, self.dead_strip);
        put_u32(
            out,
            u32::try_from(self.load_symbols.len()).unwrap_or(u32::MAX),
        );
        for symbols in &self.load_symbols {
            put_bytes(out, symbols);
        }
        put_u8(out, self.icf.as_u8());
        match &self.layout_slack {
            Some(slack) => {
                put_opt(out, true);
                put_u32(out, slack.text_percent);
                put_u32(out, slack.data_percent);
                put_u64(out, slack.min_bytes);
                put_u64(out, slack.max_bytes);
            }
            None => put_opt(out, false),
        }
        put_u32(
            out,
            u32::try_from(self.slack_anchor.len()).unwrap_or(u32::MAX),
        );
        for anchor in &self.slack_anchor {
            put_str(out, &anchor.seg);
            put_str(out, &anchor.name);
            put_u64(out, anchor.padded);
        }
        put_u32(out, u32::try_from(self.dylibs.len()).unwrap_or(u32::MAX));
        for dylib in &self.dylibs {
            put_str(out, &dylib.install_name);
            put_u32(out, dylib.current_version);
            put_u32(out, dylib.compatibility_version);
            put_u32(out, u32::try_from(dylib.exports.len()).unwrap_or(u32::MAX));
            for export in &dylib.exports {
                put_bytes(out, export);
            }
            put_u8(out, dylib.weak);
            put_u8(out, dylib.reexport);
            put_u8(out, dylib.lazy);
            put_u8(out, dylib.upward);
            put_u8(out, dylib.needed);
            put_u8(out, dylib.hidden);
        }
        put_u8(out, self.chain_word_format.as_u8());
        put_u64(out, self.pagezero_vmsize);
        put_u8(out, self.init_offsets);
        put_u32(out, u32::try_from(self.seg_prots.len()).unwrap_or(u32::MAX));
        for prot in &self.seg_prots {
            put_str(out, &prot.name);
            put_u32(out, prot.maxprot);
            put_u32(out, prot.initprot);
        }
        match self.stack_size {
            Some(bytes) => {
                put_opt(out, true);
                put_u64(out, bytes);
            }
            None => put_opt(out, false),
        }
        match self.image_base {
            Some(vmaddr) => {
                put_opt(out, true);
                put_u64(out, vmaddr);
            }
            None => put_opt(out, false),
        }
        put_u32(out, u32::try_from(self.umbrella.len()).unwrap_or(u32::MAX));
        for member in &self.umbrella {
            put_u8(out, member.kind.as_u8());
            put_str(out, &member.name);
        }
        put_u32(
            out,
            u32::try_from(self.sub_clients.len()).unwrap_or(u32::MAX),
        );
        for client in &self.sub_clients {
            put_str(out, client);
        }
        put_u32(out, u32::try_from(self.dyld_envs.len()).unwrap_or(u32::MAX));
        for pair in &self.dyld_envs {
            put_str(out, pair);
        }
        put_u32(out, u32::try_from(self.aliases.len()).unwrap_or(u32::MAX));
        for alias in &self.aliases {
            put_str(out, &alias.alias);
            put_str(out, &alias.definition);
        }
        match &self.bundle_loader {
            Some(loader) => {
                put_opt(out, true);
                put_str(out, &loader.name);
                put_u32(out, u32::try_from(loader.exports.len()).unwrap_or(u32::MAX));
                for export in &loader.exports {
                    put_str(out, export);
                }
            }
            None => put_opt(out, false),
        }
        match &self.dylinker {
            Some(path) => {
                put_opt(out, true);
                put_str(out, path);
            }
            None => put_opt(out, false),
        }
        put_u8(out, self.no_pie);
        put_u32(
            out,
            u32::try_from(self.sect_aligns.len()).unwrap_or(u32::MAX),
        );
        for align in &self.sect_aligns {
            put_str(out, &align.segment);
            put_str(out, &align.section);
            put_u8(out, align.align_log2);
        }
        match self.header_pad {
            Some(floor) => {
                put_opt(out, true);
                put_u64(out, floor);
            }
            None => put_opt(out, false),
        }
        self.encode_tail(out);
    }

    /// Encodes the config tail (the v19–v83 append sequence after the
    /// umbrella region).
    fn encode_tail(&self, out: &mut Vec<u8>) {
        put_u8(out, self.data_in_code_drop);
        put_u8(out, self.function_starts_drop);
        put_u8(out, self.uuid_source.as_u8());
        put_u8(out, self.objc_category_merging_off);
        put_u8(out, self.warn_commons);
        put_u8(out, self.no_inits);
        put_u8(out, self.dtrace);
        put_u8(out, self.module_policy.as_u8());
        put_u8(out, self.executable);
        put_u8(out, self.warn_duplicate);
        put_u8(out, self.pie);
        put_u8(out, self.weak_reference_mismatches.as_u8());
        match self.seg1addr {
            Some(vmaddr) => {
                put_opt(out, true);
                put_u64(out, vmaddr);
            }
            None => put_opt(out, false),
        }
        put_u8(out, self.force_cpusubtype_all);
        put_u8(out, self.subsections_via_symbols);
        put_u8(out, self.interposable);
        put_u8(out, self.application_extension);
        put_u8(out, self.keep_private_externs);
        put_u8(out, self.compact_unwind_drop);
        put_u8(out, self.header_pad_max_install_names);
        put_u32(
            out,
            u32::try_from(self.make_undefined.len()).unwrap_or(u32::MAX),
        );
        for name in &self.make_undefined {
            put_str(out, name);
        }
        put_u8(out, self.exported_symbols_drop);
        put_u8(out, self.deduplicate_off);
        put_u8(out, self.dead_strip_dylibs);
        put_u8(out, self.objc);
        put_u8(out, self.export_dynamic);
        put_u8(out, self.branch_islands_drop);
        match &self.init_symbol {
            Some(name) => {
                put_opt(out, true);
                put_str(out, name);
            }
            None => put_opt(out, false),
        }
        match &self.term_symbol {
            Some(name) => {
                put_opt(out, true);
                put_str(out, name);
            }
            None => put_opt(out, false),
        }
        match &self.named_uuid {
            Some(uuid) => {
                put_opt(out, true);
                out.extend_from_slice(uuid);
            }
            None => put_opt(out, false),
        }
        put_u8(out, self.no_weak_imports);
        put_u8(out, self.allow_stack_execute);
        put_u8(out, self.no_dead_strip_inits_and_terms);
        put_u32(out, u32::try_from(self.renames.len()).unwrap_or(u32::MAX));
        for rename in &self.renames {
            put_str(out, &rename.from_seg);
            put_str(out, &rename.from_sect);
            put_str(out, &rename.to_seg);
            put_str(out, &rename.to_sect);
        }
        match &self.symbol_order {
            Some(entries) => {
                put_opt(out, true);
                put_u32(out, u32::try_from(entries.len()).unwrap_or(u32::MAX));
                for entry in entries {
                    put_opt_str(out, entry.object.as_deref());
                    put_str(out, &entry.symbol);
                    put_u32(out, entry.line);
                }
            }
            None => put_opt(out, false),
        }
        match &self.cstring_order {
            Some(ranks) => {
                put_opt(out, true);
                put_u32(out, u32::try_from(ranks.len()).unwrap_or(u32::MAX));
                for entry in ranks {
                    put_bytes(out, entry);
                }
            }
            None => put_opt(out, false),
        }
        put_u8(out, self.bind_at_load);
        put_u8(out, self.keep_local_symbols);
        put_u8(out, self.strip_debug);
        put_u8(out, self.commons.as_u8());
        put_u8(out, self.multiply_defined.as_u8());
        put_u8(out, self.fatal_warnings);
        put_u8(out, self.suppress_warnings);
        put_u8(out, self.whats_loaded);
        put_u8(out, self.warn_unused_dylibs);
        put_u8(out, self.read_only_relocs.as_u8());
        put_u8(out, self.print_statistics);
        put_u8(out, self.trace_refs);
        put_u8(out, self.cpu.as_u8());
    }

    /// Decodes the contracted config from a reader (the v1–v18 order).
    fn decode(reader: &mut Reader<'_>) -> Result<Self, LinkError> {
        let ident = reader.str()?;
        let filetype = PgrdFiletype::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config filetype byte is unknown"))?;
        let entry_symbol = reader.str()?;
        let platform = reader.u32()?;
        let minos = reader.u32()?;
        let sdk = reader.u32()?;
        let dynamic_linker = reader.u8()?;
        let fixup_chains = reader.u8()?;
        let adhoc = reader.u8()?;
        let flat_namespace = reader.u8()?;
        let undefined_policy = PgrdUndefinedPolicy::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config undefined_policy byte is unknown"))?;
        let rpaths = read_list(reader, read_str)?;
        let source_version = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
        let install_name = reader.opt_str()?;
        let current_version = reader.u32()?;
        let compatibility_version = reader.u32()?;
        let exported_only = if reader.u8()? != 0 {
            Some(read_list(reader, read_pattern)?)
        } else {
            None
        };
        let unexported = read_list(reader, read_pattern)?;
        let dead_strippable = reader.u8()?;
        let dead_strip = reader.u8()?;
        let load_symbols = read_list(reader, read_bytes)?;
        let icf = PgrdIcf::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config icf byte is unknown"))?;
        let layout_slack = if reader.u8()? != 0 {
            Some(PgrdLayoutSlack {
                text_percent: reader.u32()?,
                data_percent: reader.u32()?,
                min_bytes: reader.u64()?,
                max_bytes: reader.u64()?,
            })
        } else {
            None
        };
        let slack_anchor = read_list(reader, |r| {
            Ok(PgrdSlackAnchor {
                seg: r.str()?,
                name: r.str()?,
                padded: r.u64()?,
            })
        })?;
        let dylibs = read_dylibs(reader)?;
        let chain_word_format = PgrdChainWordFormat::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config chain_word_format byte is unknown"))?;
        let pagezero_vmsize = reader.u64()?;
        let init_offsets = reader.u8()?;
        let seg_prots = read_list(reader, |r| {
            Ok(PgrdSegProt {
                name: r.str()?,
                maxprot: r.u32()?,
                initprot: r.u32()?,
            })
        })?;
        let stack_size = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
        let image_base = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
        let umbrella = read_list(reader, |r| {
            let kind = PgrdUmbrellaKind::from_u8(r.u8()?)
                .ok_or_else(|| malformed("an umbrella member kind byte is unknown"))?;
            Ok(PgrdUmbrellaMember {
                kind,
                name: r.str()?,
            })
        })?;
        let sub_clients = read_list(reader, read_str)?;
        let dyld_envs = read_list(reader, read_str)?;
        let aliases = read_list(reader, |r| {
            Ok(PgrdAlias {
                alias: r.str()?,
                definition: r.str()?,
            })
        })?;
        let bundle_loader = if reader.u8()? != 0 {
            Some(PgrdBundleLoader {
                name: reader.str()?,
                exports: read_list(reader, read_str)?,
            })
        } else {
            None
        };
        let dylinker = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let no_pie = reader.u8()?;
        let sect_aligns = read_list(reader, |r| {
            Ok(PgrdSectAlign {
                segment: r.str()?,
                section: r.str()?,
                align_log2: r.u8()?,
            })
        })?;
        let header_pad = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
        let data_in_code_drop = reader.u8()?;
        let function_starts_drop = reader.u8()?;
        let uuid_source = PgrdUuidSource::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config uuid_source byte is unknown"))?;
        let objc_category_merging_off = reader.u8()?;
        let warn_commons = reader.u8()?;
        let no_inits = reader.u8()?;
        let dtrace = reader.u8()?;
        let module_policy = PgrdModulePolicy::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config module_policy byte is unknown"))?;
        let executable = reader.u8()?;
        let warn_duplicate = reader.u8()?;
        let pie = reader.u8()?;
        let weak_reference_mismatches = PgrdWeakReferenceMismatches::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config weak_reference_mismatches byte is unknown"))?;
        let seg1addr = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
        let force_cpusubtype_all = reader.u8()?;
        let subsections_via_symbols = reader.u8()?;
        let interposable = reader.u8()?;
        let application_extension = reader.u8()?;
        let keep_private_externs = reader.u8()?;
        let compact_unwind_drop = reader.u8()?;
        let header_pad_max_install_names = reader.u8()?;
        let make_undefined = read_list(reader, read_str)?;
        let exported_symbols_drop = reader.u8()?;
        let deduplicate_off = reader.u8()?;
        let dead_strip_dylibs = reader.u8()?;
        let objc = reader.u8()?;
        let export_dynamic = reader.u8()?;
        let branch_islands_drop = reader.u8()?;
        let init_symbol = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let term_symbol = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let named_uuid = (reader.u8()? != 0).then(|| reader.array16()).transpose()?;
        let no_weak_imports = reader.u8()?;
        let allow_stack_execute = reader.u8()?;
        let no_dead_strip_inits_and_terms = reader.u8()?;
        let renames = read_list(reader, |r| {
            Ok(PgrdSectionRename {
                from_seg: r.str()?,
                from_sect: r.str()?,
                to_seg: r.str()?,
                to_sect: r.str()?,
            })
        })?;
        let symbol_order = if reader.u8()? != 0 {
            Some(read_list(reader, |r| {
                Ok(PgrdOrderEntry {
                    object: r.opt_str()?,
                    symbol: r.str()?,
                    line: r.u32()?,
                })
            })?)
        } else {
            None
        };
        let cstring_order = (reader.u8()? != 0)
            .then(|| read_list(reader, read_bytes))
            .transpose()?;
        let bind_at_load = reader.u8()?;
        let keep_local_symbols = reader.u8()?;
        let strip_debug = reader.u8()?;
        let commons = PgrdCommonsPolicy::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config commons byte is unknown"))?;
        let multiply_defined = PgrdMultiplyDefinedPolicy::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config multiply_defined byte is unknown"))?;
        let fatal_warnings = reader.u8()?;
        let suppress_warnings = reader.u8()?;
        let whats_loaded = reader.u8()?;
        let warn_unused_dylibs = reader.u8()?;
        let read_only_relocs = PgrdReadOnlyRelocs::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config read_only_relocs byte is unknown"))?;
        let print_statistics = reader.u8()?;
        let trace_refs = reader.u8()?;
        let cpu = PgrdCpuFamily::from_u8(reader.u8()?)
            .ok_or_else(|| malformed("the config cpu byte is unknown"))?;
        Ok(Self {
            ident,
            filetype,
            entry_symbol,
            platform,
            minos,
            sdk,
            dynamic_linker,
            fixup_chains,
            adhoc,
            flat_namespace,
            undefined_policy,
            rpaths,
            source_version,
            install_name,
            current_version,
            compatibility_version,
            exported_only,
            unexported,
            dead_strippable,
            dead_strip,
            load_symbols,
            icf,
            layout_slack,
            slack_anchor,
            dylibs,
            chain_word_format,
            pagezero_vmsize,
            init_offsets,
            seg_prots,
            stack_size,
            image_base,
            umbrella,
            sub_clients,
            dyld_envs,
            aliases,
            bundle_loader,
            dylinker,
            no_pie,
            sect_aligns,
            header_pad,
            data_in_code_drop,
            function_starts_drop,
            uuid_source,
            objc_category_merging_off,
            warn_commons,
            no_inits,
            dtrace,
            module_policy,
            executable,
            warn_duplicate,
            pie,
            weak_reference_mismatches,
            seg1addr,
            force_cpusubtype_all,
            subsections_via_symbols,
            interposable,
            application_extension,
            keep_private_externs,
            compact_unwind_drop,
            header_pad_max_install_names,
            make_undefined,
            exported_symbols_drop,
            deduplicate_off,
            dead_strip_dylibs,
            objc,
            export_dynamic,
            branch_islands_drop,
            init_symbol,
            term_symbol,
            named_uuid,
            no_weak_imports,
            allow_stack_execute,
            no_dead_strip_inits_and_terms,
            renames,
            symbol_order,
            cstring_order,
            bind_at_load,
            keep_local_symbols,
            strip_debug,
            commons,
            multiply_defined,
            fatal_warnings,
            suppress_warnings,
            whats_loaded,
            warn_unused_dylibs,
            read_only_relocs,
            print_statistics,
            trace_refs,
            cpu,
        })
    }
}

/// Reads the dylib list (the v6–v61 records).
fn read_dylibs(reader: &mut Reader<'_>) -> Result<Vec<PgrdDylib>, LinkError> {
    let count = reader.u32()? as usize;
    let mut dylibs = Vec::with_capacity(count);
    for _ in 0..count {
        dylibs.push(PgrdDylib {
            install_name: reader.str()?,
            current_version: reader.u32()?,
            compatibility_version: reader.u32()?,
            exports: read_list(reader, read_bytes)?,
            weak: reader.u8()?,
            reexport: reader.u8()?,
            lazy: reader.u8()?,
            upward: reader.u8()?,
            needed: reader.u8()?,
            hidden: reader.u8()?,
        });
    }
    Ok(dylibs)
}

/// Reads a count-prefixed list via `read_one`.
fn read_list<T>(
    reader: &mut Reader<'_>,
    read_one: fn(&mut Reader<'_>) -> Result<T, LinkError>,
) -> Result<Vec<T>, LinkError> {
    let count = reader.u32()? as usize;
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(read_one(reader)?);
    }
    Ok(items)
}

/// Reads a symbol pattern (kind byte + source bytes).
fn read_pattern(reader: &mut Reader<'_>) -> Result<PgrdSymbolPattern, LinkError> {
    let kind = reader.u8()?;
    let source = reader.str()?;
    Ok(match kind {
        0 => PgrdSymbolPattern::Exact(source),
        1 => PgrdSymbolPattern::Glob(source),
        _ => return Err(malformed("a symbol pattern kind byte is unknown")),
    })
}

impl PgrdLinkRequest {
    /// Encodes the `LINK` body: `PROTO_VERSION` + config + the 16 tail
    /// fields, in peregrine's `LinkRequest::encode` order.
    fn encode_body(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_u32(&mut out, PGRD_PROTO_VERSION);
        self.config.encode(&mut out);
        put_u32(
            &mut out,
            u32::try_from(self.force_load.len()).unwrap_or(u32::MAX),
        );
        for payload in &self.force_load {
            put_bytes(&mut out, payload);
        }
        put_u32(
            &mut out,
            u32::try_from(self.inputs.len()).unwrap_or(u32::MAX),
        );
        for input in &self.inputs {
            put_str(&mut out, &input.name);
            put_hash(&mut out, &input.hash);
        }
        put_u32(
            &mut out,
            u32::try_from(self.archives.len()).unwrap_or(u32::MAX),
        );
        for archive in &self.archives {
            put_str(&mut out, &archive.name);
            put_u8(&mut out, archive.all_load);
            put_hash(&mut out, &archive.hash);
        }
        match &self.record {
            Some(record) => {
                put_opt(&mut out, true);
                put_bytes(&mut out, record);
            }
            None => put_opt(&mut out, false),
        }
        put_u8(&mut out, self.record_resolution);
        match self.prev_output {
            Some(hash) => {
                put_opt(&mut out, true);
                put_hash(&mut out, &hash);
            }
            None => put_opt(&mut out, false),
        }
        put_u8(&mut out, self.audit);
        put_u8(&mut out, self.tiles);
        put_u8(&mut out, self.time);
        put_u8(&mut out, self.trace);
        put_u8(&mut out, self.verify);
        match &self.verify_checks {
            Some(set) => {
                put_opt(&mut out, true);
                put_str(&mut out, set);
            }
            None => put_opt(&mut out, false),
        }
        put_u32(
            &mut out,
            u32::try_from(self.why_export.len()).unwrap_or(u32::MAX),
        );
        for name in &self.why_export {
            put_str(&mut out, name);
        }
        put_u8(&mut out, self.why_load);
        put_u8(&mut out, self.map);
        put_u32(
            &mut out,
            u32::try_from(self.why_live.len()).unwrap_or(u32::MAX),
        );
        for name in &self.why_live {
            put_str(&mut out, name);
        }
        out
    }

    /// Decodes a `LINK` body.
    fn decode_body(reader: &mut Reader<'_>) -> Result<Self, LinkError> {
        let proto = reader.u32()?;
        if proto != PGRD_PROTO_VERSION {
            return Err(LinkError::PgrdProtoMismatch {
                pinned: PGRD_PROTO_VERSION,
                daemon: proto,
                version: String::new(),
            });
        }
        let config = PgrdLinkConfig::decode(reader)?;
        let force_load = read_list(reader, read_bytes)?;
        let inputs = read_list(reader, read_input_entry)?;
        let archives = read_list(reader, read_archive_entry)?;
        let record = (reader.u8()? != 0).then(|| reader.bytes()).transpose()?;
        let record_resolution = reader.u8()?;
        let prev_output = (reader.u8()? != 0).then(|| reader.hash()).transpose()?;
        let audit = reader.u8()?;
        let tiles = reader.u8()?;
        let time = reader.u8()?;
        let trace = reader.u8()?;
        let verify = reader.u8()?;
        let verify_checks = reader.opt_str()?;
        let why_export = read_list(reader, read_str)?;
        let why_load = reader.u8()?;
        let map = reader.u8()?;
        let why_live = read_list(reader, read_str)?;
        Ok(Self {
            config,
            force_load,
            inputs,
            archives,
            record,
            record_resolution,
            prev_output,
            audit,
            tiles,
            time,
            trace,
            verify,
            verify_checks,
            why_export,
            why_load,
            map,
            why_live,
        })
    }

    /// Lowers a hbr-link [`LinkRequest`] into the contracted pgrd request,
    /// reading the input bytes off disk under `root` to compute the
    /// SHA-256 content hashes the wire carries (the contracted lowering; the
    /// v19–v83 config tail a real link may need is deferred, ADR-0022).
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdFrameMalformed`] when an input file cannot be read
    /// under `root`.
    pub fn from_link_request(req: &LinkRequest, root: &Path) -> Result<Self, LinkError> {
        let filetype = match req.output_kind {
            OutputKind::Execute => PgrdFiletype::Execute,
            OutputKind::Dylib => PgrdFiletype::Dylib,
            OutputKind::Bundle => PgrdFiletype::Bundle,
            OutputKind::Relocatable => PgrdFiletype::Relocatable,
        };
        let mut inputs = Vec::new();
        for input in &req.inputs {
            let bytes = read_input(root, input.token.as_str())?;
            inputs.push(PgrdInputEntry {
                name: input.token.to_string(),
                hash: content_hash(&bytes),
            });
        }
        let mut dylibs = Vec::new();
        let mut archives = Vec::new();
        for library in &req.libraries {
            match library {
                LinkLibrary::Dylib { name }
                | LinkLibrary::DylibWeak { name }
                | LinkLibrary::DylibNeeded { name }
                | LinkLibrary::DylibHidden { name }
                | LinkLibrary::DylibReexport { name } => {
                    let mut dylib = resolve_dylib_name(root, name, req)?;
                    dylib.weak = u8::from(matches!(library, LinkLibrary::DylibWeak { .. }));
                    dylib.reexport = u8::from(matches!(library, LinkLibrary::DylibReexport { .. }));
                    dylib.needed = u8::from(matches!(library, LinkLibrary::DylibNeeded { .. }));
                    dylib.hidden = u8::from(matches!(library, LinkLibrary::DylibHidden { .. }));
                    dylibs.push(dylib);
                }
                LinkLibrary::Tbd { token } => {
                    dylibs.push(read_tbd_dylib(root, token.as_str())?);
                }
                LinkLibrary::Static { token } => {
                    // The archive rides the daemon's archive list (the
                    // needed-member load, never `-all_load` — the row's
                    // flag is the wire's decision).
                    let bytes = read_input(root, token.as_str())?;
                    archives.push(PgrdArchiveEntry {
                        name: token.as_str().to_owned(),
                        all_load: 0,
                        hash: content_hash(&bytes),
                    });
                }
                LinkLibrary::Framework { name }
                | LinkLibrary::FrameworkWeak { name }
                | LinkLibrary::FrameworkNeeded { name }
                | LinkLibrary::FrameworkReexport { name } => {
                    let mut dylib = resolve_framework_name(root, name, req)?;
                    dylib.weak = u8::from(matches!(library, LinkLibrary::FrameworkWeak { .. }));
                    dylib.reexport =
                        u8::from(matches!(library, LinkLibrary::FrameworkReexport { .. }));
                    dylib.needed = u8::from(matches!(library, LinkLibrary::FrameworkNeeded { .. }));
                    dylibs.push(dylib);
                }
                // ld64 has no flag for the kind (the CLI argv path
                // refuses it, `HBR-0708`); the daemon path refuses the
                // same way — never a silently-dropped reference.
                LinkLibrary::FrameworkHidden { .. } => {
                    return Err(LinkError::LibraryKindUnsupported {
                        kind: "hidden framework".to_owned(),
                        fix: "ld64 has no flag for the kind; link the \
                              framework re-exported or drop the reference"
                            .to_owned(),
                    });
                }
            }
        }
        let config = PgrdLinkConfig {
            // The byte-identity pair (A2): the one-shot CLI never names
            // the config ident (its `LinkConfig::default()` rides empty,
            // so the ad-hoc signature's identity string is empty); the
            // resident lane sends the same empty ident or the images
            // diverge in the CodeDirectory.
            ident: String::new(),
            filetype,
            // The one-shot CLI's defaults (the parity pair the resident
            // lane must reproduce): the `_main` entry, the dynamic,
            // chained-fixup, ad-hoc-signed macOS shape, the SDK pinned to
            // the deployment minimum (the argv builder's platform pair).
            entry_symbol: "_main".to_owned(),
            platform: platform_wire_id(&req.platform)?,
            minos: packed_version(&req.min_os)?,
            sdk: packed_version(&req.min_os)?,
            dynamic_linker: 1,
            fixup_chains: 1,
            adhoc: 1,
            flat_namespace: 0,
            undefined_policy: PgrdUndefinedPolicy::Error,
            rpaths: req.rpaths.clone(),
            source_version: None,
            install_name: req.install_name.clone(),
            current_version: 0,
            compatibility_version: 0,
            exported_only: None,
            unexported: Vec::new(),
            dead_strippable: 0,
            dead_strip: u8::from(req.flags.dead_strip()),
            load_symbols: Vec::new(),
            icf: PgrdIcf::None,
            dylibs,
            cpu: arch_cpu_family(&req.arch),
            ..PgrdLinkConfig::default()
        };
        Ok(Self {
            config,
            force_load: Vec::new(),
            inputs,
            archives,
            record: None,
            record_resolution: 0,
            prev_output: None,
            audit: 0,
            tiles: 0,
            time: 0,
            trace: 0,
            verify: 0,
            verify_checks: None,
            why_export: Vec::new(),
            why_load: 0,
            map: 0,
            why_live: Vec::new(),
        })
    }
}

/// Reads an input entry (the name + hash row).
fn read_input_entry(reader: &mut Reader<'_>) -> Result<PgrdInputEntry, LinkError> {
    Ok(PgrdInputEntry {
        name: reader.str()?,
        hash: reader.hash()?,
    })
}

/// Reads an archive entry (the name + `all_load` + hash row).
fn read_archive_entry(reader: &mut Reader<'_>) -> Result<PgrdArchiveEntry, LinkError> {
    Ok(PgrdArchiveEntry {
        name: reader.str()?,
        all_load: reader.u8()?,
        hash: reader.hash()?,
    })
}

/// Reads a string row (a `read_list` adapter over `Reader::str`).
fn read_str(reader: &mut Reader<'_>) -> Result<String, LinkError> {
    reader.str()
}

/// Reads a hash row (a `read_list` adapter over `Reader::hash`).
fn read_hash(reader: &mut Reader<'_>) -> Result<[u8; 32], LinkError> {
    reader.hash()
}

/// Reads a bytes row (a `read_list` adapter over `Reader::bytes`).
fn read_bytes(reader: &mut Reader<'_>) -> Result<Vec<u8>, LinkError> {
    reader.bytes()
}

/// Reads an input file off disk under `root` (the content-hash source).
fn read_input(root: &Path, token: &str) -> Result<Vec<u8>, LinkError> {
    std::fs::read(root.join(token))
        .map_err(|error| malformed(&format!("the input {token} is unreadable: {error}")))
}

/// The `LC_BUILD_VERSION` platform word (the `pgr-format` constants the
/// daemon validates): the canonical names the policy knows.
fn platform_wire_id(platform: &str) -> Result<u32, LinkError> {
    let id = match platform {
        "macos" => 1,
        "ios" => 2,
        "tvos" => 3,
        "watchos" => 4,
        "ios-simulator" => 7,
        "visionos" => 11,
        other => {
            return Err(unresolved(&format!(
                "the platform {other} has no wire id the daemon validates"
            )));
        }
    };
    Ok(id)
}

/// The CPU family byte from the arch string (the v83 alphabet).
fn arch_cpu_family(arch: &str) -> PgrdCpuFamily {
    match arch {
        "x86_64" => PgrdCpuFamily::X86_64,
        _ => PgrdCpuFamily::Arm64,
    }
}

/// Packs an `X.Y[.Z]` version string into the wire's
/// `(X << 16) | (Y << 8) | Z` word (the `-platform_version` form).
fn packed_version(version: &str) -> Result<u32, LinkError> {
    let mut parts = version.split('.');
    let major = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .ok_or_else(|| unresolved(&format!("the version {version} has no major component")))?;
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .ok_or_else(|| unresolved(&format!("the version {version} has no minor component")))?;
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Ok((major << 16) | (minor << 8) | patch)
}

/// Resolves a `-l` name over the request's Library search paths (the
/// CLI's candidate grid, `pgr-driver` `resolve_lib`, PathsFirst order:
/// `lib<name>.tbd`, `<name>.tbd`, `lib<name>.dylib`, `<name>.dylib`) and
/// lowers the hit into the dylib row. A `.dylib` binary hit refuses — the
/// daemon path lowers rows from text-based stubs, never from a Mach-O
/// export-trie parse.
fn resolve_dylib_name(root: &Path, name: &str, req: &LinkRequest) -> Result<PgrdDylib, LinkError> {
    let forms = [
        format!("lib{name}.tbd"),
        format!("{name}.tbd"),
        format!("lib{name}.dylib"),
        format!("{name}.dylib"),
    ];
    let mut probed = Vec::new();
    for path in &req.search_paths {
        if path.kind == SearchPathKind::Library {
            for form in &forms {
                let token = format!("{}/{}", path.token.as_str(), form);
                probed.push(token.clone());
                let bytes = match std::fs::read(root.join(&token)) {
                    Ok(bytes) => bytes,
                    Err(_) => continue,
                };
                return lower_tbd(&token, &bytes);
            }
        }
    }
    Err(unresolved(&format!(
        "the name {name} resolved to no tbd stub over the search paths (probed {probed:?})"
    )))
}

/// Resolves a `-framework` name over the Framework search paths (the
/// `<name>.framework/<name>.tbd` layout ld64 probes).
fn resolve_framework_name(
    root: &Path,
    name: &str,
    req: &LinkRequest,
) -> Result<PgrdDylib, LinkError> {
    let mut probed = Vec::new();
    for path in &req.search_paths {
        if path.kind == SearchPathKind::Framework {
            let token = format!("{}/{}.framework/{}.tbd", path.token.as_str(), name, name);
            probed.push(token.clone());
            let bytes = match std::fs::read(root.join(&token)) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };
            return lower_tbd(&token, &bytes);
        }
    }
    Err(unresolved(&format!(
        "the framework {name} resolved to no tbd stub over the search paths (probed {probed:?})"
    )))
}

/// Reads the named tbd stub and lowers it into the dylib row.
fn read_tbd_dylib(root: &Path, token: &str) -> Result<PgrdDylib, LinkError> {
    let bytes = read_input(root, token)?;
    lower_tbd(token, &bytes)
}

/// Lowers tbd bytes into the dylib row: the install name, the packed
/// version pair and the export surface (the fields the daemon resolves
/// references from). An unparsable stub refuses — never a guessed row.
fn lower_tbd(token: &str, bytes: &[u8]) -> Result<PgrdDylib, LinkError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| unresolved(&format!("the stub {token} is not UTF-8 text")))?;
    let mut install_name = None;
    let mut current_version = None;
    let mut compatibility_version = None;
    let mut exports: Vec<Vec<u8>> = Vec::new();
    let mut in_exports = false;
    let mut in_symbols = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("install-name:") {
            install_name = Some(trimmed["install-name:".len()..].trim().to_owned());
            in_exports = false;
            in_symbols = false;
        } else if trimmed.starts_with("current-version:") {
            current_version = Some(trimmed["current-version:".len()..].trim().to_owned());
            in_exports = false;
            in_symbols = false;
        } else if trimmed.starts_with("compatibility-version:") {
            compatibility_version =
                Some(trimmed["compatibility-version:".len()..].trim().to_owned());
            in_exports = false;
            in_symbols = false;
        } else if trimmed == "exports:" {
            in_exports = true;
            in_symbols = false;
        } else if in_exports && trimmed.starts_with("symbols:") {
            let rest = trimmed["symbols:".len()..].trim();
            in_symbols = true;
            if rest.starts_with('[') {
                for symbol in rest
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                {
                    let symbol = symbol.trim();
                    if !symbol.is_empty() {
                        exports.push(symbol.as_bytes().to_vec());
                    }
                }
                in_symbols = false;
            }
        } else if in_symbols && trimmed.starts_with("- ") {
            let symbol = trimmed[2..].trim();
            if !symbol.is_empty() && !symbol.starts_with("targets:") {
                exports.push(symbol.as_bytes().to_vec());
            }
        } else if trimmed.starts_with("--- ") || trimmed == "..." {
            in_exports = false;
            in_symbols = false;
        }
    }
    let install_name = install_name
        .ok_or_else(|| unresolved(&format!("the stub {token} names no install-name row")))?;
    let current = current_version
        .map(|v| packed_version(&v))
        .transpose()?
        .unwrap_or(0);
    let compatibility = compatibility_version
        .map(|v| packed_version(&v))
        .transpose()?
        .unwrap_or(0);
    Ok(PgrdDylib {
        install_name,
        current_version: current,
        compatibility_version: compatibility,
        exports,
        weak: 0,
        reexport: 0,
        lazy: 0,
        upward: 0,
        needed: 0,
        hidden: 0,
    })
}

/// The typed lowering refusal (`HBR-0735`).
fn unresolved(detail: &str) -> LinkError {
    LinkError::PgrdDylibUnresolved {
        detail: detail.to_owned(),
    }
}

impl PgrdFrame {
    /// Encodes the frame to wire bytes: `u32 LE payload-length | u32 LE tag |
    /// body`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        put_u32(&mut payload, self.tag().as_u32());
        self.encode_body(&mut payload);
        let mut out = Vec::new();
        put_u32(&mut out, u32::try_from(payload.len()).unwrap_or(u32::MAX));
        out.extend_from_slice(&payload);
        out
    }

    /// The tag for this frame.
    #[must_use]
    pub const fn tag(&self) -> PgrdTag {
        match self {
            Self::Hello { .. } => PgrdTag::Hello,
            Self::HelloAck { .. } => PgrdTag::HelloAck,
            Self::Link(_) => PgrdTag::Link,
            Self::Need(_) => PgrdTag::Need,
            Self::Blob { .. } => PgrdTag::Blob,
            Self::Image(_) => PgrdTag::Image,
            Self::Error(_) => PgrdTag::Error,
            Self::Shutdown => PgrdTag::Shutdown,
            Self::Bye => PgrdTag::Bye,
        }
    }

    /// Encodes the frame body into `out` (after the tag).
    fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            Self::Hello { proto } => put_u32(out, *proto),
            Self::HelloAck { proto, version } => {
                put_u32(out, *proto);
                put_str(out, version);
            }
            Self::Link(request) => out.extend_from_slice(&request.encode_body()),
            Self::Need(hashes) => {
                put_u32(out, u32::try_from(hashes.len()).unwrap_or(u32::MAX));
                for hash in hashes {
                    put_hash(out, hash);
                }
            }
            Self::Blob { hash, len, bytes } => {
                // The REAL wire's BLOB body: the 32-byte hash, the u64
                // length, then the bytes RAW (no inner length prefix — the
                // daemon reads the body to the frame end, the real client
                // writes exactly this shape).
                put_hash(out, hash);
                put_u64(out, *len);
                out.extend_from_slice(bytes);
            }
            Self::Image(image) => image.encode(out),
            Self::Error(message) => put_str(out, message),
            Self::Shutdown | Self::Bye => {}
        }
    }

    /// Decodes a frame from wire bytes (the inverse of [`Self::encode`]).
    ///
    /// # Errors
    ///
    /// [`LinkError::PgrdFrameMalformed`] for a truncated/malformed frame;
    /// [`LinkError::PgrdTagUnknown`] for an unknown tag;
    /// [`LinkError::PgrdProtoMismatch`] when a `LINK` body carries a foreign
    /// proto.
    pub fn decode(bytes: &[u8]) -> Result<Self, LinkError> {
        let mut outer = Reader::new(bytes);
        let payload_len = outer.u32()?;
        let payload_len = usize::try_from(payload_len)
            .map_err(|_| malformed("the payload length overflows usize"))?;
        let payload = outer.take(payload_len)?;
        let mut payload_reader = Reader::new(payload);
        let tag_raw = payload_reader.u32()?;
        let tag = PgrdTag::from_u32(tag_raw).ok_or(LinkError::PgrdTagUnknown { tag: tag_raw })?;
        let frame = match tag {
            PgrdTag::Hello => Self::Hello {
                proto: payload_reader.u32()?,
            },
            PgrdTag::HelloAck => Self::HelloAck {
                proto: payload_reader.u32()?,
                version: payload_reader.str()?,
            },
            PgrdTag::Link => {
                Self::Link(Box::new(PgrdLinkRequest::decode_body(&mut payload_reader)?))
            }
            PgrdTag::Need => Self::Need(read_list(&mut payload_reader, read_hash)?),
            PgrdTag::Blob => {
                // The REAL wire's BLOB body: hash + u64 len + raw bytes
                // (the frame's payload bounds the take; no inner prefix).
                let hash = payload_reader.hash()?;
                let len = payload_reader.u64()?;
                let byte_len = usize::try_from(len)
                    .map_err(|_| malformed("the blob length overflows usize"))?;
                let bytes = payload_reader.take(byte_len)?.to_vec();
                Self::Blob { hash, len, bytes }
            }
            PgrdTag::Image => Self::Image(Box::new(PgrdImage::decode(&mut payload_reader)?)),
            PgrdTag::Error => Self::Error(payload_reader.str()?),
            PgrdTag::Shutdown => Self::Shutdown,
            PgrdTag::Bye => Self::Bye,
        };
        payload_reader.done()?;
        Ok(frame)
    }
}

impl PgrdImage {
    /// Encodes the image body into `out` (the REAL reply shape: the
    /// patch/record/audit present-bytes, the branch byte, the
    /// report/advisory tails, the always-present references byte).
    fn encode(&self, out: &mut Vec<u8>) {
        put_u64(out, self.entryoff);
        put_u64(out, self.fixup_slots);
        put_u32(out, self.hits);
        put_u32(out, self.misses);
        match &self.patch {
            Some(patch) => {
                put_opt(out, true);
                put_u64(out, patch.bytes_patched);
                put_u32(out, patch.dirty_tiles);
                put_u32(out, patch.total_tiles);
                put_u8(out, patch.untouched);
            }
            None => put_opt(out, false),
        }
        match &self.record {
            Some(record) => {
                put_opt(out, true);
                put_bytes(out, record);
            }
            None => put_opt(out, false),
        }
        match &self.audit {
            Some(audit) => {
                put_opt(out, true);
                put_u8(out, audit.identity_ok);
                put_u8(out, audit.healed);
                put_u32(
                    out,
                    u32::try_from(audit.verify_blocking.len()).unwrap_or(u32::MAX),
                );
                for issue in &audit.verify_blocking {
                    put_str(out, issue);
                }
            }
            None => put_opt(out, false),
        }
        match &self.body {
            PgrdImageBody::Cold { bytes } => {
                put_u8(out, 0);
                put_u64(out, u64::try_from(bytes.len()).unwrap_or(u64::MAX));
                out.extend_from_slice(bytes);
            }
            PgrdImageBody::Warm {
                final_size,
                tiles,
                image_hash,
            } => {
                put_u8(out, 1);
                put_u64(out, *final_size);
                put_u32(out, u32::try_from(tiles.len()).unwrap_or(u32::MAX));
                for tile in tiles {
                    put_u64(out, tile.offset);
                    put_bytes(out, &tile.bytes);
                }
                put_hash(out, image_hash);
            }
        }
        encode_time_report(out, self.time_report.as_ref());
        match &self.trace_json {
            Some(json) => {
                put_u8(out, 1);
                put_str(out, json);
            }
            None => put_u8(out, 0),
        }
        match &self.verify_report {
            Some(json) => {
                put_u8(out, 1);
                put_str(out, json);
            }
            None => put_u8(out, 0),
        }
        match &self.provenance {
            Some(served) => {
                put_u8(out, 1);
                put_u32(out, u32::try_from(served.exports.len()).unwrap_or(u32::MAX));
                for (name, render) in &served.exports {
                    put_str(out, name);
                    put_str(out, render);
                }
                match &served.loads {
                    Some(render) => {
                        put_u8(out, 1);
                        put_str(out, render);
                    }
                    None => put_u8(out, 0),
                }
                put_u32(out, u32::try_from(served.lives.len()).unwrap_or(u32::MAX));
                for (name, render) in &served.lives {
                    put_str(out, name);
                    put_str(out, render);
                }
            }
            None => put_u8(out, 0),
        }
        match &self.map_text {
            Some(text) => {
                put_u8(out, 1);
                put_str(out, text);
            }
            None => put_u8(out, 0),
        }
        put_str_list(out, &self.policy_warnings);
        put_str_list(out, &self.multiply_warnings);
        put_str_list(out, &self.commons_warnings);
        put_str_list(out, &self.duplicate_warnings);
        put_str_list(out, &self.loaded_objects);
        put_str_list(out, &self.unused_dylibs);
        match &self.statistics {
            Some(stats) => {
                put_u8(out, 1);
                put_u64(out, stats.objects);
                put_u64(out, stats.interned);
                put_u64(out, stats.fixup_slots);
                put_u64(out, stats.bytes);
                put_u64(out, stats.wall_nanos);
            }
            None => put_u8(out, 0),
        }
        // The references present byte always rides (the real wire's
        // `encode_references` writes `1` unconditionally).
        put_u8(out, 1);
        put_u32(
            out,
            u32::try_from(self.references.len()).unwrap_or(u32::MAX),
        );
        for reference in &self.references {
            put_str(out, &reference.name);
            put_str(out, &reference.from);
        }
    }

    /// Decodes the image body from a reader (the REAL reply shape).
    fn decode(reader: &mut Reader<'_>) -> Result<Self, LinkError> {
        let entryoff = reader.u64()?;
        let fixup_slots = reader.u64()?;
        let hits = reader.u32()?;
        let misses = reader.u32()?;
        let patch = if reader.u8()? != 0 {
            Some(PgrdPatchOutcome {
                bytes_patched: reader.u64()?,
                dirty_tiles: reader.u32()?,
                total_tiles: reader.u32()?,
                untouched: reader.u8()?,
            })
        } else {
            None
        };
        let record = (reader.u8()? != 0).then(|| reader.bytes()).transpose()?;
        let audit = if reader.u8()? != 0 {
            Some(PgrdAuditOutcome {
                identity_ok: reader.u8()?,
                healed: reader.u8()?,
                verify_blocking: read_list(reader, read_str)?,
            })
        } else {
            None
        };
        let body = read_image_body(reader)?;
        let time_report = decode_time_report(reader)?;
        let trace_json = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let verify_report = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let provenance = if reader.u8()? != 0 {
            Some(PgrdProvenance {
                exports: read_str_pairs(reader)?,
                loads: (reader.u8()? != 0).then(|| reader.str()).transpose()?,
                lives: read_str_pairs(reader)?,
            })
        } else {
            None
        };
        let map_text = (reader.u8()? != 0).then(|| reader.str()).transpose()?;
        let policy_warnings = read_list(reader, read_str)?;
        let multiply_warnings = read_list(reader, read_str)?;
        let commons_warnings = read_list(reader, read_str)?;
        let duplicate_warnings = read_list(reader, read_str)?;
        let loaded_objects = read_list(reader, read_str)?;
        let unused_dylibs = read_list(reader, read_str)?;
        let statistics = if reader.u8()? != 0 {
            Some(PgrdStatistics {
                objects: reader.u64()?,
                interned: reader.u64()?,
                fixup_slots: reader.u64()?,
                bytes: reader.u64()?,
                wall_nanos: reader.u64()?,
            })
        } else {
            None
        };
        let references = if reader.u8()? != 0 {
            read_str_pairs(reader)?
                .into_iter()
                .map(|(name, from)| PgrdReference { name, from })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            entryoff,
            fixup_slots,
            hits,
            misses,
            patch,
            record,
            audit,
            body,
            time_report,
            trace_json,
            verify_report,
            provenance,
            map_text,
            policy_warnings,
            multiply_warnings,
            commons_warnings,
            duplicate_warnings,
            loaded_objects,
            unused_dylibs,
            statistics,
            references,
        })
    }
}

/// Writes a count-prefixed list of strings (the advisory tails).
fn put_str_list(out: &mut Vec<u8>, entries: &[String]) {
    put_u32(out, u32::try_from(entries.len()).unwrap_or(u32::MAX));
    for entry in entries {
        put_str(out, entry);
    }
}

/// Reads a list of (name, render) pairs (the provenance/reference rows).
fn read_str_pairs(reader: &mut Reader<'_>) -> Result<Vec<(String, String)>, LinkError> {
    let count = reader.u32()? as usize;
    let mut pairs = Vec::with_capacity(count);
    for _ in 0..count {
        pairs.push((reader.str()?, reader.str()?));
    }
    Ok(pairs)
}

/// Encodes the time-report tail (`None` writes the absent byte; the
/// phase events carry the raw tokens and the arity-known payloads).
fn encode_time_report(out: &mut Vec<u8>, report: Option<&PgrdTimeReport>) {
    let Some(report) = report else {
        put_u8(out, 0);
        return;
    };
    put_u8(out, 1);
    put_u32(out, u32::try_from(report.phases.len()).unwrap_or(u32::MAX));
    for event in &report.phases {
        put_u8(out, event.phase);
        put_u8(out, event.kind);
        for flag in &event.flags {
            put_u8(out, *flag);
        }
        for count in &event.counts {
            put_u64(out, *count);
        }
        put_u64(out, event.elapsed_us);
    }
    put_str_list(out, &report.notes);
    match report.emit_us {
        Some(us) => {
            put_u8(out, 1);
            put_u64(out, us);
        }
        None => put_u8(out, 0),
    }
    match report.total_us {
        Some(us) => {
            put_u8(out, 1);
            put_u64(out, us);
        }
        None => put_u8(out, 0),
    }
}

/// Decodes the time-report tail (`None` on the absent byte; an unknown
/// detail kind is a malformed body — the arity table refuses).
fn decode_time_report(reader: &mut Reader<'_>) -> Result<Option<PgrdTimeReport>, LinkError> {
    if reader.u8()? == 0 {
        return Ok(None);
    }
    let count = reader.u32()? as usize;
    let mut phases = Vec::with_capacity(count);
    for _ in 0..count {
        let phase = reader.u8()?;
        let kind = reader.u8()?;
        let Some((flags_len, counts_len)) = PHASE_DETAIL_ARITY
            .get(usize::from(kind))
            .copied()
            .filter(|_| usize::from(kind) < PHASE_DETAIL_ARITY.len())
        else {
            return Err(malformed("the time-report detail kind is unknown"));
        };
        let mut flags = Vec::with_capacity(flags_len);
        for _ in 0..flags_len {
            flags.push(reader.u8()?);
        }
        let mut counts = Vec::with_capacity(counts_len);
        for _ in 0..counts_len {
            counts.push(reader.u64()?);
        }
        let elapsed_us = reader.u64()?;
        phases.push(PgrdPhaseEvent {
            phase,
            kind,
            flags,
            counts,
            elapsed_us,
        });
    }
    let notes = read_list(reader, read_str)?;
    let emit_us = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
    let total_us = (reader.u8()? != 0).then(|| reader.u64()).transpose()?;
    Ok(Some(PgrdTimeReport {
        phases,
        notes,
        emit_us,
        total_us,
    }))
}

/// Reads the image body branch (`u8` discriminant then the branch): `0` the
/// cold full image (`u64 len` + bytes), `1` the warm tiles (`u64 final_size`,
/// `u32 tile_count`, tiles, then the 32-byte image hash).
fn read_image_body(reader: &mut Reader<'_>) -> Result<PgrdImageBody, LinkError> {
    let discriminant = reader.u8()?;
    match discriminant {
        0 => {
            let len = reader.u64()?;
            let len =
                usize::try_from(len).map_err(|_| malformed("the image length overflows usize"))?;
            let bytes = reader.take(len)?.to_vec();
            Ok(PgrdImageBody::Cold { bytes })
        }
        1 => {
            let final_size = reader.u64()?;
            let tile_count = reader.u32()? as usize;
            let mut tiles = Vec::with_capacity(tile_count);
            for _ in 0..tile_count {
                tiles.push(PgrdTile {
                    offset: reader.u64()?,
                    bytes: reader.bytes()?,
                });
            }
            let image_hash = reader.hash()?;
            Ok(PgrdImageBody::Warm {
                final_size,
                tiles,
                image_hash,
            })
        }
        _ => Err(malformed("the image body discriminant byte is unknown")),
    }
}

#[cfg(feature = "real-pgrd")]
mod socket {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;

    use super::PgrdFrame;
    use crate::error::LinkError;

    /// The T3 real-socket transport: a `UnixStream` to a resident `pgrd`
    /// daemon (macOS only; feature-gated `real-pgrd`). Compiles on Linux
    /// (the `--all-features` gate) but the integration test skips when no
    /// daemon is reachable — the real-pgrd conformance lane (ADR-0022).
    pub struct SocketTransport {
        stream: UnixStream,
    }

    impl SocketTransport {
        /// Connects to the `pgrd` Unix socket at `path`.
        ///
        /// # Errors
        ///
        /// [`LinkError::PgrdFrameMalformed`] (`HBR-0730`) when the socket
        /// cannot be opened.
        pub fn connect(path: &Path) -> Result<Self, LinkError> {
            UnixStream::connect(path)
                .map(|stream| Self { stream })
                .map_err(|error| LinkError::PgrdFrameMalformed {
                    detail: format!("the pgrd socket connect failed: {error}"),
                })
        }
    }

    impl super::PgrdTransport for SocketTransport {
        fn write_frame(&mut self, frame: &PgrdFrame) -> Result<(), LinkError> {
            let bytes = frame.encode();
            self.stream
                .write_all(&bytes)
                .map_err(|error| LinkError::PgrdDaemonCrash {
                    detail: format!("the pgrd socket write failed: {error}"),
                })
        }

        fn read_frame(&mut self) -> Result<PgrdFrame, LinkError> {
            let mut len_buf = [0u8; 4];
            self.stream
                .read_exact(&mut len_buf)
                .map_err(|_| LinkError::PgrdDaemonCrash {
                    detail: "the pgrd socket closed before the frame length".to_owned(),
                })?;
            let len = u32::from_le_bytes(len_buf);
            let len = usize::try_from(len).map_err(|_| LinkError::PgrdFrameMalformed {
                detail: "the pgrd frame length overflows usize".to_owned(),
            })?;
            let mut payload = vec![0u8; len];
            self.stream
                .read_exact(&mut payload)
                .map_err(|_| LinkError::PgrdDaemonCrash {
                    detail: "the pgrd socket closed mid-frame".to_owned(),
                })?;
            let mut framed = len_buf.to_vec();
            framed.extend_from_slice(&payload);
            PgrdFrame::decode(&framed)
        }
    }
}

#[cfg(feature = "real-pgrd")]
pub use socket::SocketTransport;

#[cfg(test)]
mod tests {
    use super::*;

    /// The image reply's report/advisory tails, all absent/empty (the
    /// minimal reply a plain relink receives).
    fn empty_image_tails() -> PgrdImage {
        PgrdImage {
            entryoff: 0,
            fixup_slots: 0,
            hits: 0,
            misses: 0,
            patch: None,
            record: None,
            audit: None,
            body: PgrdImageBody::Cold { bytes: Vec::new() },
            time_report: None,
            trace_json: None,
            verify_report: None,
            provenance: None,
            map_text: None,
            policy_warnings: Vec::new(),
            multiply_warnings: Vec::new(),
            commons_warnings: Vec::new(),
            duplicate_warnings: Vec::new(),
            loaded_objects: Vec::new(),
            unused_dylibs: Vec::new(),
            statistics: None,
            references: Vec::new(),
        }
    }

    fn sample_config() -> PgrdLinkConfig {
        PgrdLinkConfig {
            ident: "build/bin/app".to_owned(),
            filetype: PgrdFiletype::Execute,
            entry_symbol: "_main".to_owned(),
            platform: 1,
            minos: 0x10000,
            sdk: 0x10000,
            dynamic_linker: 1,
            fixup_chains: 1,
            adhoc: 0,
            flat_namespace: 0,
            undefined_policy: PgrdUndefinedPolicy::Error,
            rpaths: vec!["@executable_path/Frameworks".to_owned()],
            source_version: Some(1),
            install_name: None,
            current_version: 0,
            compatibility_version: 0,
            exported_only: Some(vec![PgrdSymbolPattern::Exact("_main".to_owned())]),
            unexported: Vec::new(),
            dead_strippable: 0,
            dead_strip: 1,
            load_symbols: Vec::new(),
            icf: PgrdIcf::Safe,
            dylibs: vec![PgrdDylib {
                install_name: "@rpath/Lib.dylib".to_owned(),
                current_version: 1,
                compatibility_version: 1,
                exports: Vec::new(),
                weak: 0,
                reexport: 0,
                lazy: 0,
                upward: 0,
                needed: 1,
                hidden: 0,
            }],
            ..PgrdLinkConfig::default()
        }
    }

    fn sample_request() -> PgrdLinkRequest {
        PgrdLinkRequest {
            config: sample_config(),
            force_load: Vec::new(),
            inputs: vec![PgrdInputEntry {
                name: "obj/foo.o".to_owned(),
                hash: content_hash(b"hello"),
            }],
            archives: Vec::new(),
            record: None,
            record_resolution: 0,
            prev_output: None,
            audit: 0,
            tiles: 0,
            time: 0,
            trace: 0,
            verify: 0,
            verify_checks: None,
            why_export: Vec::new(),
            why_load: 0,
            map: 0,
            why_live: Vec::new(),
        }
    }

    #[test]
    fn every_frame_round_trips_through_the_codec() {
        let frames = vec![
            PgrdFrame::Hello {
                proto: PGRD_PROTO_VERSION,
            },
            PgrdFrame::HelloAck {
                proto: PGRD_PROTO_VERSION,
                version: "pgr (Peregrine) 0.22.0".to_owned(),
            },
            PgrdFrame::Link(Box::new(sample_request())),
            PgrdFrame::Need(vec![content_hash(b"hello")]),
            PgrdFrame::Blob {
                hash: content_hash(b"hello"),
                len: 5,
                bytes: b"hello".to_vec(),
            },
            PgrdFrame::Image(Box::new(PgrdImage {
                entryoff: 0x1000,
                fixup_slots: 0,
                hits: 1,
                misses: 0,
                patch: None,
                record: None,
                audit: None,
                body: PgrdImageBody::Cold {
                    bytes: b"hello".to_vec(),
                },
                ..empty_image_tails()
            })),
            PgrdFrame::Image(Box::new(PgrdImage {
                entryoff: 0x1000,
                fixup_slots: 0,
                hits: 2,
                misses: 1,
                patch: None,
                record: None,
                audit: None,
                body: PgrdImageBody::Warm {
                    final_size: 5,
                    tiles: vec![PgrdTile {
                        offset: 0,
                        bytes: b"hello".to_vec(),
                    }],
                    image_hash: content_hash(b"hello"),
                },
                ..empty_image_tails()
            })),
            PgrdFrame::Error("boom".to_owned()),
            PgrdFrame::Shutdown,
            PgrdFrame::Bye,
        ];
        for frame in frames {
            let bytes = frame.encode();
            let decoded = PgrdFrame::decode(&bytes).expect("decodes");
            assert_eq!(decoded, frame);
        }
    }

    #[test]
    fn content_hash_is_sha256_of_the_known_vector() {
        // SHA-256("hello") = 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
        assert_eq!(
            hex(&content_hash(b"hello")),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn an_unknown_tag_refuses_typed() {
        let mut payload = Vec::new();
        put_u32(&mut payload, 99);
        let mut bytes = Vec::new();
        put_u32(&mut bytes, u32::try_from(payload.len()).unwrap());
        bytes.extend_from_slice(&payload);
        let error = PgrdFrame::decode(&bytes).expect_err("unknown tag refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0731");
    }
}
