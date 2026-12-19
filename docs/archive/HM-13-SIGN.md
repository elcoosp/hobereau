# OLD ARCHITECTURE HM-13 — `hbr-sign`: ad-hoc CS_SuperBlob re-seal (full spec)

Status: the phase-2 spec this milestone implements, per
`docs/ARCHITECTURE.md` §13 ("full specs land via a docs milestone before
implementation"). This document is the deliverable of that docs milestone;
the code milestone lands `crates/hbr-sign` against it.

Plan pin (§13, quoted verbatim):

> HM-13 hbr-sign: ad-hoc CS_SuperBlob re-seal after bundle mutation. Pin:
> "a mutated bundle re-seals to a blob that `codesign --verify --strict`
> accepts (T3) and matches golden blob structure (T2)."

## 1. Scope

After a bundle is assembled (HM-11) and then mutated — a resource edit, an
Info.plist edit, or a re-link that changes the executable — the ad-hoc code
signature must be re-sealed: the embedded `CS_SuperBlob` of the main
executable and the `Contents/_CodeSignature/CodeResources` manifest are
recomputed from the current tree, deterministically, with zero tool
invocations.

In scope:

- Parsing and emitting the embedded signature structures: `CS_SuperBlob`
  (`CSMAGIC_EMBEDDED_SIGNATURE = 0xFADE0B0B`), `CS_CodeDirectory`
  (`CSMAGIC_CODEDIRECTORY = 0xFADE0C02`, version `0x20400`), and an empty
  `CS_REQUIREMENTS` set (`CSMAGIC_REQUIREMENTS = 0xFADE0C01`).
- `CodeResources` synthesis from the assembled tree.
- The re-seal operation over an assembled bundle tree, idempotent: sealing
  an already-sealed tree produces identical bytes.
- Wiring: the CLI build pipeline re-seals each assembled bundle after the
  HM-11 assembly and journals `sign`-domain events (§9 vocabulary, §5.2
  domain set — both already carry `sign`).

Out of scope (FENCE, unchanged):

- CMS signatures, certificates, provisioning profiles — HM-14.
- Entitlements: no entitlements slot is emitted in phase 2.1 (the
  entitlements special slot stays zero-filled-absent, see §3).
- xcassets/actool, localization — HM-11 fence stays fenced.
- Mach-O load-command _insertion_: never rewrite the header to add an
  `LC_CODE_SIGNATURE`. Binaries are re-sealed in place when a load command
  exists (§4); fixture-shaped binaries without one get the blob appended
  (§4).
- `pgr-*` crates (§2 firewall) — the sign crate depends on nothing
  peregrine-shaped.

## 2. Dependency edges (DAG addition recorded here, per §3)

```
hbr-sign ← diag, fs
```

- `hbr-diag`: the §8 error convention (`thiserror` + `fn diagnostic()`).
- `hbr-fs`: `walk_sorted` (§5.1 sorted iteration), `write_atomic`
  (§5.1 temp+rename), `PathToken` (repo-relative paths).
- `sha2`: the approved list (§3) admits SHA-2 "only where Apple formats
  require SHA" — the Code Signing format is exactly that: the
  `CodeDirectory` hash type is SHA-256 (`CS_HASHTYPE_SHA256 = 2`) and the
  legacy `files` dict of `CodeResources` is SHA-1.
- Base64 (the `<data>` payload encoding of `CodeResources`) is a ~20-line
  encoder inside `hbr-sign` using the RFC 4648 standard alphabet with
  padding; adding the `base64` crate for one direction of one encoding was
  judged not worth an approved-list addition.

The CLI (`hbr-cli`) already depends on the whole workspace; its new
`hbr-sign` dependency follows the existing pattern.

## 3. Blob structures (canonical, T2 golden-pinned)

### 3.1 `CS_SuperBlob`

```
magic    u32 = 0xFADE0B0B
length   u32 = total blob bytes
count    u32 = slot count
index[]  { type u32, offset u32 }  // offsets are absolute from blob start
```

Slot types emitted: `CSSLOT_CODEDIRECTORY = 0x10000`,
`CSSLOT_REQUIREMENTS = 0x10002`, `CSSLOT_SIGNATURESLOT = 0x10005`. Slot
order in the index is ascending by type; slot bytes are laid out in the
same order, each aligned to 8 bytes with zero padding between blobs (the
padding bytes are not part of any slot's `length`). The signature slot of
an ad-hoc re-seal is the empty CMS blob (exactly 8 bytes: magic
`0xFADE0B01` + length 8). No entitlements slot (`0x10003`).

### 3.2 `CS_CodeDirectory` (version `0x20400`)

```
magic          u32 = 0xFADE0C02
length         u32
version        u32 = 0x20400
flags          u32 = CS_ADHOC (0x2)
hashOffset     u32  // offset of the first code-slot hash
identOffset    u32  // offset of the identifier string
nSpecialSlots  u32  // count of special-slot hashes carried
nCodeSlots     u32
codeLimit      u32  // bytes of the executable covered by code slots
hashSize       u8  = 32
hashType       u8  = 2 (SHA-256)
platform       u8  = 0
pageSize       u8  = 12 (log2(4096))
spare2         u32 = 0
scatterOffset  u32 = 0
teamOffset     u32 = 0
spare3         u32 = 0
codeLimit64    u64 = 0
execSegBase    u64 = 0
execSegLimit   u64 = codeLimit (the executable text extent)
execSegFlags   u64 = 0x1 (CS_EXECSEG_MAIN_BINARY)
```

After the header: the identifier string (UTF-8, NUL-terminated), then the
special-slot hashes stored in reverse slot order (slot −1 first), then the
code-slot hashes. Special slots carried: −1 Info.plist, −2 requirements
blob, −3 resources manifest (CodeResources). The entitlements slot (−4) is
not carried: `nSpecialSlots = 3`.

### 3.3 Hash rules

- Code slots: the executable bytes before the signature blob, split into
  4096-byte pages; every full page and the final partial page is hashed
  exactly as-is (no zero padding — the final partial page is hashed over
  its own length; pages entirely past the code are never hashed).
- Special slots: SHA-256 of the exact bytes of (−1) the bundle's
  `Contents/Info.plist`, (−2) the empty `CS_REQUIREMENTS` blob,
  (−3) the `Contents/_CodeSignature/CodeResources` bytes.
- `CodeResources` legacy `files` dict values: SHA-1 (`sha2` crate does not
  do SHA-1; the one-block SHA-1 implementation lives in `hbr-sign` with a
  test vector pin). Rationale for keeping SHA-1: real `codesign` writes
  SHA-1 hashes in the legacy dict and verifier tools expect it; the
  authoritative `files2` dict is SHA-256.

### 3.4 `CodeResources` (canonical)

XML plist, UTF-8, the Apple DOCTYPE preamble, top-level `<dict>` with keys
sorted, rendered deterministically:

- `files`: SHA-1 base64 per resource, nested dicts for subdirectories,
  keys relative to `Contents` (e.g. `Resources/carrot.txt` nests as
  `Resources` → `carrot.txt`).
- `files2`: SHA-256 base64 per resource, plus the `Info.plist` entry
  (hash of the exact file bytes), same nesting; the main executable and
  `_CodeSignature` itself are excluded.
- `rules2`: the minimal special-rule set real `codesign` emits for a
  bundle without nested code: `^Contents/MacOS` omitted, omitted entirely
  — the golden pins the two dicts `files`/`files2` plus nothing else.

Every dict key is sorted lexicographically at every nesting level; base64
uses the standard alphabet with padding; the file ends with a trailing
newline.

## 4. Re-seal operation

`reseal(app_dir) -> ResealReport`:

1. Read `Contents/Info.plist`; extract `CFBundleExecutable` and
   `CFBundleIdentifier`. Missing identifier → fail closed (`HBR-0810`).
2. Read `Contents/MacOS/<executable>`. Determine the code region:
   - Parse the Mach-O header's load commands for `LC_CODE_SIGNATURE`
     (`0x1d`, fields `dataoff`/`datasize`). When present, the code region
     is `[0, dataoff)` and the emitted blob must fit in `datasize`
     (zero-padding the remainder); a blob larger than `datasize` fails
     closed (`HBR-0809`) with remediation to re-link with more signature
     space.
   - Otherwise (fixture-shaped binaries): scan the trailing bytes for a
     self-consistent embedded SuperBlob (magic `0xFADE0B0B` whose `length`
     reaches exactly EOF); when found, the code region is everything
     before it (re-seal is idempotent); when absent, the whole file is the
     code region and the blob is appended.
   - A trailing magic that does not parse as a well-formed SuperBlob is a
     fail-closed error (`HBR-0808`).
3. Walk `Contents` sorted (§5.1) to build `CodeResources`; write it
   atomically.
4. Build the `CodeDirectory` (§3) with the identifier, code slots over the
   code region and special slots over Info.plist / requirements / the
   freshly written CodeResources.
5. Emit the SuperBlob, write the executable (patched or appended per step
   2) atomically.

All writes are `hbr-fs::write_atomic`; the re-seal never mutates anything
outside the bundle tree; the re-seal never invokes a tool (asserted by
tests with the §5.4 FakeDriver invocation log).

`ResealReport` carries the SHA-256 hex digests of the emitted SuperBlob
and CodeResources, the code/special slot counts and the mechanism used
(`patched | appended`), for the journal and the build summary.

Determinism: identical trees at two roots re-seal to identical bytes
(every input is content, never a path or a clock). A resource-only edit
changes only the resources special slot and the CodeResources bytes — the
code slots are unchanged (the pin's "after bundle mutation" case). A
re-linked executable changes the code slots.

## 5. Diagnostics (append-only registry additions)

- `HBR-0807` (`hbr-sign`): bundle signature inputs are unreadable
  (Info.plist or executable missing/unreadable).
- `HBR-0808` (`hbr-sign`): an existing embedded signature is malformed
  (trailing magic without a parseable SuperBlob).
- `HBR-0809` (`hbr-sign`): the re-sealed blob does not fit the reserved
  `LC_CODE_SIGNATURE` space.
- `HBR-0810` (`hbr-sign`): `CFBundleIdentifier` is missing from the
  Info.plist.

## 6. Testing tiers (§10)

- T1: blob encode/decode roundtrips, hash rules (page boundaries, partial
  pages), base64 and SHA-1 vector pins, identifier edge cases.
- T2: build a bundle tree from the HM-05 fixtures + HM-11 assembly,
  re-seal, golden-check the parsed SuperBlob JSON and the CodeResources
  XML (`HBR_UPDATE_GOLDENS=1` refresh only); mutate a resource and prove
  the code slots are unchanged while the resources slot changes; prove
  re-seal idempotency; prove zero tool invocations via the FakeDriver log.
- T3 (ignored, `corpus` feature, macOS CI only): `codesign --verify
  --strict` accepts the re-sealed bundle (the pin's T3 clause); never a
  merge gate.

The acceptance pin quoted above is carried verbatim in the first failing
test and in the crate docs.
