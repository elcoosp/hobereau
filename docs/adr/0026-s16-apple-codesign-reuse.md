# ADR-0026 — S16: hbr-sign implements the ad-hoc signing subset itself; the apple-codesign crate is not adopted (HM-78)

Status: accepted (HM-78 spike S16). HM-78's scope names the spike:
"evaluate the apple-codesign crate (MPL-2.0, file-level copyleft) behind an
hbr-sign facade; ADR records license and API-stability decision. Default:
depend if the license policy allows, else implement the subset", and the
spike protocol (ROADMAP C.6) requires this ADR to name the decision before
production code starts. The decision is the milestone's own default clause:
the license policy does not allow the dependency, so the subset is
implemented in `hbr-sign`.

## Question

Should `hbr-sign` (HM-78, and the notarization milestone HM-85 that shares
the spike) adopt the `apple-codesign` crate behind a facade for superblob
parsing/building and ad-hoc sealing, or implement the ad-hoc subset the
milestone scopes on top of the `hbr-sign` machinery HM-13 already landed?

## Method and evidence

Web evidence, gathered 2026-12-13 (no signing was performed on the Linux
session host; the `codesign --verify --strict` T3 parity stays the macOS CI
`corpus` lane per C.7):

- crates.io API, `apple-codesign` 0.29.0 (latest, published 2024-11-29;
  https://crates.io/crates/apple-codesign): license `MPL-2.0`, crate size
  ~603 KB, 23 published versions on a 0.x line ("Pure Rust interface to
  code signing on Apple platforms").
- crates.io API, dependency list of `apple-codesign` 0.29.0
  (/api/v1/crates/apple-codesign/0.29.0/dependencies): 77 normal
  dependencies, 71 of them required (the 6 optional ones are the
  notarization/smartcard stack: `app-store-connect`, the AWS S3 SDK trio,
  `yubikey`). The required set carries a full CMS/certificate stack the
  workspace does not otherwise depend on — `ring`, `rsa`, `p256`,
  `elliptic-curve`, `pkcs1`/`pkcs8`/`spki`/`der`/`bcder`/`yasna`/`rasn`,
  `x509`/`x509-certificate`/`cryptographic-message-syntax`/`p12`/`pem` —
  plus `reqwest`/`tungstenite` for the online features.
- The workspace license policy (`deny.toml`, G4) allows permissive licenses
  only (MIT, Apache-2.0, BSD-2/3-Clause, ISC, Unicode-3.0, Zlib, CC0-1.0);
  MPL-2.0 is not in the allow set and the ROADMAP risk register (risk 9)
  lists "License constraints (MPL apple-codesign …)" with "ADRs before
  adoption" as the mitigation.
- The scope HM-78 assigns is exactly the subset `hbr-sign` already carries
  the foundations for (v1 HM-13 heritage): `CS_SuperBlob` parse/emit,
  `CodeDirectory` build/parse with SHA-256 page and special slots,
  `CodeResources` synthesis, deterministic re-seal. What HM-78 adds
  (entitlements/DER-entitlements special slots, the CS_RUNTIME flag,
  LC_CODE_SIGNATURE strip/re-append with `__LINKEDIT` resize, the
  `Signer`/`AdhocSigner` seam, page-hash verify) is blob arithmetic — none
  of it needs the CMS, certificate, package or online surfaces that make up
  most of the crate's weight.

## Decision

**No-go on the dependency; implement the subset.** `hbr-sign` extends its
own blob machinery to cover the HM-78 scope. Rationale, in the spike's
three axes:

1. **License policy**: adoption would require widening the G4 allow list
   with a file-level copyleft license — a policy change that per C.8 needs
   a human-merged ADR. The milestone's default clause already resolves the
   fallback ("else implement the subset"), and the subset is small because
   HM-13 pre-landed the format core.
2. **Dependency weight**: 71 required direct dependencies (a
   CMS/certificate/crypto/HTTP stack) against a scope with zero CMS
   surface; every one of them enters the cargo-deny graph and the supply
   chain for a build tool that today ships with a leaf dependency set
   (ADR-0005).
3. **API stability and determinism**: the crate is a 0.x line; the
   `hbr-sign` public API is the plan-assigned seam (`Signer`/
   `AdhocSigner`) and its determinism contract (A2: no timestamps,
   byte-identical re-seals) is easier to hold on code the workspace owns —
   the same reasoning as ADR-0005's audited leaf dependencies.

The facade option (wrap `apple-codesign` behind `hbr-sign`) was evaluated
and rejected together with the direct dependency: the facade still carries
the full license and weight cost, and the trait it would expose is exactly
the seam the subset implements natively.

## Consequences

- HM-78 proceeds on the in-house blob machinery; the T2 goldens pin every
  emitted structure and the macOS CI `corpus` lane keeps the T3 oracle
  (`codesign --verify --strict`) as the ground truth nothing hardware-gated
  is faked from.
- HM-85 (notarization) re-opens this evaluation: CMS signing and the
  Apple submission API are outside this subset, and if the CMS requirement
  lands, the crate (or a CMS-scoped crate such as
  `cryptographic-message-syntax`) is the candidate — with the license
  policy decision taken by a human-merged ADR at that point.
- No new third-party dependency lands in this milestone; the workspace
  dependency graph and the G4 allow list are unchanged.
