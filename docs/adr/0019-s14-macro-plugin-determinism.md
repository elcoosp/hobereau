# ADR-0019 — S14: macro-plugin determinism keys on the macro action's identity, never the plugin binary's bytes (HM-44)

Status: accepted (HM-44 spike S14 — "Macro plugin determinism"). HM-44's
spike line: "Why macro executables produce unstable digests and how to make
host tools reproducible." The spike protocol (ROADMAP C.6) requires this ADR
to name the decision before production code starts.

## Question

Why do macro plugin executables produce unstable cache keys, and what does
hobereau's host-tool build contract (R0 — cross-checkout-root byte identity)
need so dependents of a macro target invalidate exactly when the macro
semantics change?

## Method and evidence

The Swift forums thread "Compile-cache key instability from
non-deterministic macro plugin binaries" (referenced in ROADMAP Appendix B,
"Compilation caching" sources) describes the mechanism end to end:

- The per-source compile cache key of any compilation that loads a macro
  plugin transitively hashes the plugin binary's **full bytes**: the
  dependency scanner adds the plugin's library path to the CAS include-tree,
  and that root id feeds the consumer compile key.
- On Apple platforms each link produces binaries that differ in the
  **`LC_UUID` load command and the ad-hoc code signature blob**, so two
  builds with identical inputs yield different keys for every
  plugin-consuming compile. The reporter measures ~99.9% of CAS entries
  reproducing across builds while roughly one key per plugin-consuming
  Swift compile stays build-unique.
- The proposed mitigations discussed in the thread:
  1. **Mach-O canonicalization** (mask `LC_UUID`/signature before hashing)
     — rejected there as fragile (SDK timestamps, DWARF paths and LINKEDIT
     ordering also drift).
  2. **Hash plugin identity, not content** — derive the key from the
     producer's stable inputs instead of the binary; the reporter sketches a
     `.cachekey` sidecar beside the plugin. Steven Wu's pushback: a
     standalone key file can go stale and cannot verify the scanned library
     is the one actually loaded.
  3. Status quo plus `LD_DETERMINISTIC_MODE` — unacceptable for
     cross-machine reuse on its own.
- Keith Smiley's counterpoint: linker UUIDs default to a content hash and
  ad-hoc signatures are reproducible, with deterministic linking on by
  default in recent Xcode; isolating the variables is possible with
  `-no_uuid`/`-no_adhoc_codesign`.

## Decision

**Go** — hobereau adopts mitigation 2 (identity over content) *structurally*,
no sidecar file, no binary-byte hashing:

1. A macro target plans as a **host-platform action** whose
   [`ActionKey`] rides the closed A.6 `plugin` domain over the R0 host-tool
   contract: the synthesized `swiftc -emit-executable` argv is repo-relative,
   carries both prefix maps (`-file-prefix-map=<root>=@repo`,
   `-debug-prefix-map=<root>=@repo`), a deterministic repo-relative output
   path (`build/macros/<name>/<name>`) and no wall clock; the key preimage
   carries the source digests and the expanded settings, never the checkout
   path.
2. Dependents carry the macro build's **action key** in their own key
   (`dep:macro:<module>`, the same constructive-trace contract the explicit
   module table uses) and load the executable through
   `-load-plugin-executable <path>#<module>` with a repo-relative path. No
   consumer of a macro hashes the binary.
3. The real-byte determinism risk the thread reports (`LC_UUID` + ad-hoc
   signature at real link time) is **reported, not hidden**: the T2 pin
   proves the *planned* build is root-independent (identical keys and
   normalized argv from two different roots) and that identical faked
   products digest identically; the residual binary-level nondeterminism is
   exactly the "nondeterminism source" A2 names, mitigated on real hosts by
   deterministic linking (default in recent Xcode per the thread) — the
   macOS corpus job records the real digests when the artifacts land.
4. **swift-syntax caching through the CAS** rides the same action key: an
   unchanged macro target's key is unchanged, so its CAS payload (the
   executable) is fetched, not rebuilt; a changed swift-syntax source moves
   the key and rebuilds exactly the macro plus its dependents. This is the
   HM-44 Scope line "Caching of swift-syntax builds through the CAS"; the
   FENCE ("no macro expansion caching of its own") is untouched — expansion
   results are never cached, only the macro build.
5. **Prebuilt macro executables** (consuming a checked-in plugin binary
   instead of building it) is **deferred**: the digest-provenance question
   (who signed the binary, which toolchain built it) needs the digest-trust
   stage of D11 before a prebuilt plugin can fail closed honestly. Revisit
   when the trust model's trusted-by-digest tier lands.

## Consequences

- Macro executables key in the `plugin` domain; dependents' keys move when
  the macro's sources, settings or toolchain fingerprint move — and never
  on root moves (R0) or cache-harmless rebuilds.
- A real-world `LC_UUID`/signature drift cannot poison keys because no key
  consumes binary bytes; the drift only surfaces where it belongs, in the
  executable's own digest, which nothing keys on.
- The A2 test asserts planning-level R0 identity; the ADR is the A2 escape
  hatch's named report if a real toolchain ever violates byte identity.
