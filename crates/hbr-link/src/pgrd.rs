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
use crate::request::{LinkLibrary, LinkRequest, OutputKind};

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

/// The contracted `LinkConfig` (v1–v18, `docs/contracts/peregrine.md`):
/// the link surface hobereau's [`LinkRequest`] maps. Flag fields are the
/// wire `u8` bytes (0/1); the v19–v83 config tail is deferred (ADR-0022).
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
    /// `v6–v61 dylibs`.
    pub dylibs: Vec<PgrdDylib>,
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

/// The `IMAGE` body (the contracted subset): the layout identity, the
/// (empty in the contracted subset) patch/record/audit lists, and the
/// tiles-or-full-image branch selected by the request's `tiles` flag.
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
    /// The image payload: tiles (the warm relink) or the full image bytes.
    pub body: PgrdImageBody,
}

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
    /// output is never partially overwritten.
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
    ) -> Result<PgrdRelinkOutcome, LinkError> {
        self.consult(transport)?;
        transport.write_frame(&PgrdFrame::Link(Box::new(request.clone())))?;
        let image = drive_blob_exchange(transport, request, blobs)?;
        let digest = content_hash(&image.bytes);
        // A2: the warm-relink image hash must verify against the reassembled
        // image — never write an unverifiable output.
        if let Some(expected) = image.image_hash
            && expected != digest
        {
            return Err(LinkError::PgrdImageHashMismatch {
                detail: format!("expected {}, recomputed {}", hex(&expected), hex(&digest)),
            });
        }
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
    ) -> ResidentOutcome {
        match self.relink(transport, request, output, blobs) {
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
            PgrdFrame::Image(image) => return reassemble(*image, request.tiles != 0),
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

/// The reassembled image plus its cache counters and (for the warm relink)
/// the image hash the daemon asserted.
struct ReassembledImage {
    bytes: Vec<u8>,
    image_hash: Option<[u8; 32]>,
    hits: u32,
    misses: u32,
}

/// Reassembles the daemon's `IMAGE` into the final image bytes. For the
/// cold branch the bytes are the full image; for the warm branch the tiles
/// are written at their offsets into a `final_size` buffer and the
/// daemon's `image_hash` is carried for the client to verify.
fn reassemble(image: PgrdImage, warm: bool) -> Result<ReassembledImage, LinkError> {
    let PgrdImage {
        entryoff: _,
        fixup_slots: _,
        hits,
        misses,
        body,
    } = image;
    match body {
        PgrdImageBody::Cold { bytes } => Ok(ReassembledImage {
            bytes,
            image_hash: None,
            hits,
            misses,
        }),
        PgrdImageBody::Warm {
            final_size,
            tiles,
            image_hash,
        } => {
            // The warm branch is only valid when the request asked for
            // tiles; a cold request that receives tiles is malformed.
            if !warm {
                return Err(LinkError::PgrdFrameMalformed {
                    detail: "the daemon sent warm tiles for a cold request".to_owned(),
                });
            }
            let final_size = usize::try_from(final_size)
                .map_err(|_| malformed("the warm image final_size overflows usize"))?;
            let mut bytes = vec![0u8; final_size];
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
            Ok(ReassembledImage {
                bytes,
                image_hash: Some(image_hash),
                hits,
                misses,
            })
        }
    }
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
    /// Encodes the contracted config into `out` (the v1–v18 order).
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
        let dylibs = read_dylibs(reader)?;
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
            dylibs,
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
        for library in &req.libraries {
            if let LinkLibrary::Dylib { name }
            | LinkLibrary::DylibWeak { name }
            | LinkLibrary::DylibNeeded { name }
            | LinkLibrary::DylibHidden { name }
            | LinkLibrary::DylibReexport { name } = library
            {
                dylibs.push(PgrdDylib {
                    install_name: name.clone(),
                    current_version: 0,
                    compatibility_version: 0,
                    exports: Vec::new(),
                    weak: u8::from(matches!(library, LinkLibrary::DylibWeak { .. })),
                    reexport: u8::from(matches!(library, LinkLibrary::DylibReexport { .. })),
                    lazy: 0,
                    upward: 0,
                    needed: u8::from(matches!(library, LinkLibrary::DylibNeeded { .. })),
                    hidden: u8::from(matches!(library, LinkLibrary::DylibHidden { .. })),
                });
            }
        }
        let config = PgrdLinkConfig {
            ident: req.output.to_string_lossy().into_owned(),
            filetype,
            entry_symbol: String::new(),
            platform: 0,
            minos: 0,
            sdk: 0,
            dynamic_linker: 0,
            fixup_chains: 0,
            adhoc: 0,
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
        };
        Ok(Self {
            config,
            force_load: Vec::new(),
            inputs,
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
                put_hash(out, hash);
                put_u64(out, *len);
                put_bytes(out, bytes);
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
            PgrdTag::Blob => Self::Blob {
                hash: payload_reader.hash()?,
                len: payload_reader.u64()?,
                bytes: payload_reader.bytes()?,
            },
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
    /// Encodes the image body into `out` (the contracted subset: the layout
    /// identity, empty patch/record/audit lists, a `u8` branch discriminant
    /// — `0` cold, `1` warm — then the branch body). The discriminant makes
    /// the branch self-describing: peregrine's wire selects the branch by
    /// the request's `tiles` flag (no discriminant), so the contracted
    /// IMAGE is a self-describing independent-codec choice the T3 real-pgrd
    /// conformance reconciles (ADR-0022 drift).
    fn encode(&self, out: &mut Vec<u8>) {
        put_u64(out, self.entryoff);
        put_u64(out, self.fixup_slots);
        put_u32(out, self.hits);
        put_u32(out, self.misses);
        // The contracted subset writes empty patch/record/audit lists.
        put_u32(out, 0);
        put_u32(out, 0);
        put_u32(out, 0);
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
    }

    /// Decodes the image body from a reader.
    fn decode(reader: &mut Reader<'_>) -> Result<Self, LinkError> {
        let entryoff = reader.u64()?;
        let fixup_slots = reader.u64()?;
        let hits = reader.u32()?;
        let misses = reader.u32()?;
        // The contracted subset reads (and discards) the patch/record/audit
        // lists — they are empty in the contracted wire.
        let _patch = reader.u32()?;
        let _record = reader.u32()?;
        let _audit = reader.u32()?;
        let body = read_image_body(reader)?;
        Ok(Self {
            entryoff,
            fixup_slots,
            hits,
            misses,
            body,
        })
    }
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
                body: PgrdImageBody::Cold {
                    bytes: b"hello".to_vec(),
                },
            })),
            PgrdFrame::Image(Box::new(PgrdImage {
                entryoff: 0x1000,
                fixup_slots: 0,
                hits: 2,
                misses: 1,
                body: PgrdImageBody::Warm {
                    final_size: 5,
                    tiles: vec![PgrdTile {
                        offset: 0,
                        bytes: b"hello".to_vec(),
                    }],
                    image_hash: content_hash(b"hello"),
                },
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
