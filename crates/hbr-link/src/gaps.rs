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
pub const UPSTREAM_GAPS: &[UpstreamGap] = &[
    UpstreamGap {
        id: "pgr-min-version",
        note: "the integration consumes the peregrine v0.22 CLI contract \
               (A.9/A.1); a probed pgr older than the contract minimum is \
               refused instead of being driven with unknown semantics",
    },
    UpstreamGap {
        id: "time-json-key-names",
        note: "peregrine M58 documents the --time-json interchange shape \
               (single-line rows/notes, walls in whole microseconds, \
               permille shares) but not the exact key names at v0.22; \
               hbr-link pins the documented shape reading (rows[].phase/\
               detail/wall_us/permille, notes[]) until recorded real \
               output pins the vocabulary",
    },
    UpstreamGap {
        id: "pgr-debug-map",
        note: "peregrine does not emit the debug map dsymutil consumes (the D3                history); a dSYM build downgrades to the ld64 backend with the                typed HBR-0721 diagnostic instead of driving peregrine with \
               unknown semantics",
    },
    UpstreamGap {
        id: "pgr-linker-option",
        note: "peregrine's v0.22 contract does not document consuming the                LC_LINKER_OPTION autolink entries clang embeds in objects;                driving peregrine with autolink-carrying objects would                silently miss frameworks the code requires, so the HM-49 A4                capability gate refuses the request (HBR-0727) until                recorded real output pins the consumption contract",
    },
    UpstreamGap {
        id: "dependency-info-header-constants",
        note: "peregrine M60 documents the dependency-info opcode table \
               (0x00/0x10/0x11/0x40, rows sorted by opcode and path) but \
               not the header constants below it at v0.22; the decoder \
               validates the zero field and the opcode rows and pins the \
               header constants only against recorded real records",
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
