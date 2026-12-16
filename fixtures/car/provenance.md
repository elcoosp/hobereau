# Spike S3 fixtures provenance — the native .car writer question (HM-74, ADR-0032)

Spike recorded 2026-12-16 (session eighty-four). The spike sandbox has no
macOS host, so **no `assetutil` dump and no `.car` binary fixture was
recorded** — none exists in-repo from any prior session either. The spike
is secondary research; this file records what was opened and the load-
bearing facts extracted, so the ADR's evidence chain is checkable without
re-searching.

## Sources actually opened (2026-12-16)

1. `https://dbg.re/posts/car-file-format/` — "A Deep Dive into Apple's
   .car File Format" (Ordinal0, Feb 2026; structures documented against
   macOS 26.2, build 25C56).
2. `https://blog.timac.org/2018/1018-reverse-engineering-the-car-file-format/`
   — Timac's CARParser writeup (Oct 2018, macOS Mojave / iOS 12 era).
3. `https://mjtsai.com/blog/2026/02/18/apples-car-file-format/` — the
   community summary of the deep dive.

## Load-bearing facts extracted

- Container: `BOMStore` magic, version 1, big-endian block index +
  variables table mapping names (CARHEADER, RENDITIONS, FACETKEYS,
  APPEARANCEKEYS, BITMAPKEYS, COLORS, EXTENDED_METADATA, KEYFORMAT) to
  blocks; trees are `"tree"`-magic B-trees with leaf links.
- Header: 436-byte little-endian `carheader`, tag `'RATC'`/`'CTAR'`;
  `storageVersion` 15 in the 2018-era parse, **17** in the 2026
  `assetutil` dump; CoreUI versions 691/804; `schemaVersion` 2.
- Renditions: 184-byte `csiheader` tag `'CTSI'`; payloads `RAWD` (raw or
  LZFSE), `COLR` (colors, layout 1009), `CELM` (bitmaps; 12 compression
  types incl. RLE, zip, LZVN, LZFSE, JPEG-wrapped, KCBC chunks,
  palette-img with `0xCAFEF00D` wrapper).
- Writer-side gaps the deep dive names but does not fill: exact
  tree-header/root construction (inline-key flag at offset 356), the
  `associatedChecksum` algorithm, `EXTENDED_METADATA` contents, and the
  encoder-side compression choices per rendition class.
- The deep-dive author claims a private "custom parser and compiler";
  only a parse-side WebAssembly demo is published.
- Ecosystem tools are read-side (AssetCatalogTinkerer, cartool,
  acextract) or mutate an existing catalog in place (Appdome icon
  insertion); no public `.xcassets → .car` compiler exists.
- Apple's own tools: `actool` (compile/print/update/verify) and
  `assetutil` (`-I` JSON dump) — both closed-source, macOS-only.

## Consequence

ADR-0032 records the NO-GO; HM-74 closes with the ADR per its A1 pin.
No `.car` writer code is written; this provenance note is the spike's
only in-repo fixture.
