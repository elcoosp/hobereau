//! The peregrine upstream-gap register (HM-27): behavior gaps between
//! what hobereau consumes and what peregrine documents at the pinned
//! release. A gap is recorded data — a stable id and a note naming the
//! peregrine side and hobereau's reading — surfaced as typed
//! diagnostics ([`LinkError::UpstreamGap`], `HBR-0714`) plus PR-body
//! drift notes. The register only grows and shrinks with the peregrine
//! contract: hobereau never patches peregrine (ADR-0013).

use crate::error::LinkError;

/// One recorded peregrine upstream gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpstreamGap {
    /// The stable gap id (rides diagnostics and PR drift notes).
    pub id: &'static str,
    /// What peregrine documents (or does not), and how hobereau reads
    /// it until recorded real output pins the contract.
    pub note: &'static str,
}

/// The register, in id order. A hit on any of these is a typed
/// `HBR-0714` refusal, never a silent attempt.
///
/// Ratchet history (HM-27 drift repair, the recorded-truth stamp:
/// peregrine `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, `pgr
/// (Peregrine) 0.22.0`, binary sha256
/// `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`):
/// `time-json-key-names` and `dependency-info-header-constants` SHRANK —
/// the exact key vocabulary and the byte layout are pinned by the
/// recorded real goldens (`tests/goldens/pgr_time_json_v1.json`,
/// `tests/goldens/pgr_dependency_info_v1.bin`) and their parsing tests.
pub const UPSTREAM_GAPS: &[UpstreamGap] = &[
    UpstreamGap {
        id: "pgr-min-version",
        note: "the integration consumes the peregrine v0.22 CLI contract \
               (A.9/A.1); a probed pgr older than the contract minimum is \
               refused instead of being driven with unknown semantics",
    },
    UpstreamGap {
        id: "pgr-debug-map",
        note: "the debug map dsymutil consumes: the recorded REAL evidence \
               (tests/goldens/pgr_debug_map_stabs_v1.txt, peregrine \
               60f1138bced2a1e8a5e8719f1513ced013d85cc5) shows the pinned \
               pgr DOES emit the M129 stab set (N_SO/N_OSO/N_FUN with the \
               object-file anchor and real addresses) into the linked \
               image's symtab when the inputs carry stabs — the earlier \
               note's \"does not emit\" reading is stale; the HBR-0721 \
               downgrade stays until a recorded dsymutil consumption pins \
               the map end-to-end (dsymutil is macOS-only, not-run on the \
               repair host)",
    },
    UpstreamGap {
        id: "pgr-linker-option",
        note: "peregrine's v0.22 contract does not document consuming the \
               LC_LINKER_OPTION autolink entries clang embeds in objects \
               (the pinned source carries an undocumented consumption path \
               — pgr-driver lib.rs::extract_linker_options + \
               resolve_linker_options — seen in the drift scan; no \
               documented contract, no recorded real evidence); driving \
               peregrine with autolink-carrying objects would silently \
               miss frameworks the code requires, so the HM-49 A4 \
               capability gate refuses the request (HBR-0727) until \
               recorded real output pins the consumption contract",
    },
];

/// The register accessor.
#[must_use]
pub fn upstream_gaps() -> &'static [UpstreamGap] {
    UPSTREAM_GAPS
}

/// The gap ids, for diagnostics that name their gap.
pub(crate) const GAP_MIN_VERSION: &str = "pgr-min-version";

/// The upstream-gap refusal: `HBR-0714` naming the gap id.
pub(crate) fn gap_hit(gap: &str, detail: String) -> LinkError {
    LinkError::UpstreamGap {
        gap: gap.to_owned(),
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_register_is_stable_and_self_describing() {
        assert!(UPSTREAM_GAPS.len() >= 3, "the v0.22 gaps are recorded");
        let mut ids: Vec<&str> = UPSTREAM_GAPS.iter().map(|gap| gap.id).collect();
        ids.sort_unstable();
        let unique = ids.len() == UPSTREAM_GAPS.len();
        assert!(unique, "gap ids are unique: {ids:?}");
        assert!(
            UPSTREAM_GAPS.iter().all(|gap| gap.note.len() > 40),
            "every gap carries a substantive note"
        );
    }

    #[test]
    fn a_gap_hit_maps_to_hbr_0714_and_names_the_gap() {
        let error = gap_hit(
            GAP_MIN_VERSION,
            "probed pgr 0.21.0 is below the contract minimum 0.22.0".to_owned(),
        );
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0714");
        assert!(
            error.to_string().contains("pgr-min-version"),
            "the diagnostic names the gap id: {error}"
        );
    }
}
