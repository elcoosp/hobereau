# ADR-0032 — S3: Native .car writer; NO-GO — actool via remote execution stays the asset-catalog path (HM-74 closes)

Status: accepted (HM-74 spike S3 — "Native asset catalog (.car) writer").
HM-74's spike line (`milestones/HM-74.md`): "Reverse-engineer the CAR/BOM
container via assetutil dumps; estimate subset coverage and maintenance
cost. Output: go/no-go ADR." The spike protocol (ROADMAP C.6) and the A1
pin ("A go/no-go ADR is recorded before implementation; if no-go this
milestone closes with the ADR only.") require this ADR to name the
decision before any production code starts.

## Question

Can hobereau compile the common asset-catalog subset (colors, imagesets
with scales and appearances, app icon sets, data sets) natively on a
Linux host into a `.car` file that real CoreUI/`assetutil` loads and that
lists the same renditions `actool` produces — at a maintenance cost the
plan can sustain for a closed, undocumented, annually-moving format?

## Method and evidence

The sandbox has no macOS host, so no `assetutil` dump could be recorded
and no `.car` fixture exists in-repo (`fixtures/` carries none from the
HM-72/73 sessions). This spike is **secondary research** over the public
reverse-engineering record, with every claim tiered like ADR-0031; the
evidence is recorded in `fixtures/car/provenance.md`. The chain:

- **The parse side is public and deep.** The 2026-02 deep dive
  (`https://dbg.re/posts/car-file-format/`, documented against macOS
  26.2, building on Timac's 2018 parser writeup
  `https://blog.timac.org/2018/1018-reverse-engineering-the-car-file-format/`)
  documents the `BOMStore` container, the 436-byte `carheader`
  (`'RATC'`/`'CTAR'`, `storageVersion` 15–17), the `renditionkeyfmt`
  attribute layout, the named trees (RENDITIONS, FACETKEYS,
  APPEARANCEKEYS, BITMAPKEYS, COLORS), the 184-byte `csiheader`, the
  pixel formats and the 12 compression types (RLE, zip, LZVN, LZFSE,
  JPEG-wrapped, KCBC chunking, palette-img). Reading `.car` is a solved
  problem.
- **The write side is not.** The same source enumerates exactly what a
  writer needs that no public document provides: the exact tree-header
  and root construction (including the inline-key flag at offset 356),
  the `associatedChecksum` algorithm, the `EXTENDED_METADATA` block
  contents beyond name/size, and the encoder-side compression choices
  CoreUI expects per rendition class. The author *claims* a private
  "parser and compiler" but publishes a parse-side WebAssembly demo only;
  no writer code, no writer spec.
- **No public open-source writer exists.** The ecosystem tools are
  read-side or mutation-side: AssetCatalogTinkerer
  (`https://github.com/insidegui/AssetCatalogTinkerer`) opens and exports;
  the Appdome writeup
  (`https://www.appdome.com/dev-sec-blog/editing-assets-car-file-with-no-apple-tools/`)
  performs an in-place icon insertion into an existing catalog, not
  compilation from a `.xcassets` tree. Nobody demonstrates
  `.xcassets → .car` outside Apple's tools.
- **The format moves.** `storageVersion` moved 15 → 17 across macOS
  releases (2018 parse vs 2026 dump; CoreUI versions 691/804 in the same
  dump), and the milestone's own risk row says "Format changes yearly".
  A writer must pin a version old enough that every reader accepts and
  new enough for the subset's features — a chase with no published
  compatibility contract, forever.
- **Validation is asymmetric.** The only ground-truth validators — the
  CoreUI renderer and `assetutil --info` — are macOS-only (A2's T3 pin).
  Every writer bug is invisible at build time on Linux and surfaces on a
  device. A build orchestrator whose thesis is *provable* determinism
  (Part A, R0 and `verify`) would emit artifacts it cannot validate
  off-macOS, permanently.
- **The alternative is real, wired and byte-perfect by construction.**
  HM-99's `RemoteRunner` executes the real `actool` on a macOS worker
  through the same `ToolDriver` seam HM-73 pins (A1: argv golden, XML
  diagnostics, cached by catalog-tree digest). HM-102's ship path
  classifies `.xcassets` with remote execution as the *shipped* option
  today (`crates/hbr-cli/src/ship.rs`, the limits registry and census).
  Remote `actool` output is actool output — no format chase, no
  differential lane to maintain beyond the existing oracle discipline.
- **The plan already hedged.** The Goal line reads "Optional: compile
  the common asset subset natively for Linux hosts and speed. May close
  with an ADR only."; HM-73's FENCE excluded the writer from the actool
  delegate row; Part A's thesis 5 is "Interop, not replacement"; the
  diagnostic block HBR-13xx was reserved but no registry entry was ever
  needed for it in landed code.

## Decision

**NO-GO.** hobereau does not write `.car` files natively. HM-74 closes
with this ADR per its own A1 pin ("if no-go this milestone closes with
the ADR only."). The asset-catalog compile path stays: the real `actool`
through remote execution on a macOS worker (HM-99's `RemoteRunner` over
the HM-73 delegate seam); on a Linux host without remote execution
configured, the typed census/limits refusal (`HBR-0912`) names remote
execution as the option.

Consequent code change in this same change set (the ADR's implementation,
not a silent reconciliation — reported in the PR Drift section): the
`LinuxPosture::RemoteOrNativeEngine` variant and the "remote execution or
the native .car engine" option text are withdrawn from
`crates/hbr-cli/src/ship.rs` and the `HBR-0912` remediation
(`crates/hbr-cli/src/error.rs`); asset catalogs become `Remote` in the
limits registry; the HM-102 pin suite's assertions updated with this
ADR's citation. HM-102's A3 letter ("...naming the remote-execution or
native-engine option") stays satisfied: the diagnostic names the
remote-execution option.

## Consequences

- HM-74's status becomes `done` (closed-no-go); no `.car` writer code is
  written; the reserved `HBR-13xx` block stays unused (unused blocks are
  free — the registry rule permits gaps).
- The ship-path option text for every macOS-only kind is now uniformly
  "remote execution"; the `LinuxPosture` enum carries a single variant.
- The A2/A4 pins are closed with the scope, per A1's own letter; the
  `assetutil`-parity and 10x-speed claims are never made by hobereau.
- Re-open triggers (ratchet: closed stays closed without new evidence):
  (a) a writer-grade public specification or a maintained open-source
  writer appears; (b) recorded adoption data shows asset catalogs are
  the blocking kind for Linux-only ships and remote execution cannot
  absorb it. Re-opening is a docs milestone that supersedes this ADR.
- The HM-73 actool delegate, its cache and the differential-oracle
  discipline are untouched; they remain the correctness story for
  catalogs on every host.

## Sources

- `https://dbg.re/posts/car-file-format/` — "A Deep Dive into Apple's
  .car File Format" (Ordinal0, Feb 2026, macOS 26.2); opened 2026-12-16.
- `https://blog.timac.org/2018/1018-reverse-engineering-the-car-file-format/`
  — Timac, Oct 2018, the CARParser writeup; opened 2026-12-16.
- `https://mjtsai.com/blog/2026/02/18/apples-car-file-format/` — the
  community summary confirming the parse-only published state; opened
  2026-12-16.
- `https://github.com/insidegui/AssetCatalogTinkerer` — the read-side
  ecosystem tool (search-result surface, snippet-level).
- `https://www.appdome.com/dev-sec-blog/editing-assets-car-file-with-no-apple-tools/`
  — in-place catalog mutation, not compilation (search-result surface,
  snippet-level).
