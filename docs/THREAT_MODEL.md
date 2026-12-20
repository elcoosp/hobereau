# Threat model (HM-123)

Hobereau consumes bytes it did not write in five places. This document is
the STRIDE threat model over those places: what an attacker controls at
each entry point, which harm categories apply, and where the harness that
exercises the shape lives. The machine-readable half of this model is
[`security/threat-model.toml`](../security/threat-model.toml) — the
inventory `cargo xtask security-check` validates: every entry point it
names must map to a test or fuzz target that exists in the repository,
and every scope surface must stay covered (HM-123 A1). The narrative here
and the inventory there move together; a new untrusted-input surface
needs both.

## Method

The walk starts at every process boundary where attacker-controlled bytes
enter hobereau and asks the STRIDE questions per entry point: can the
input spoof an identity (S), tamper with content (T), repudiate an action
(R), disclose information (I), deny service (D), or elevate privilege
(E)? Each entry point then lands in the matrix with at least one harness:
a cargo-fuzz target (`fuzz/fuzz_targets/`, random bytes through the real
parser) or a dedicated test file (crafted shapes through the real seam).
The fuzz program and its limits tests come from HM-118; the matrix check
binds the two so neither can rot silently.

## Surfaces and entry points

**Repository contents (the parsed project).** The largest surface: a
malicious or corrupted project is the everyday attack. The parsers —
`pbxproj`, `xcconfig`, property lists, `Package.swift` manifests, depfiles,
importer YAML (`yamlish`), export-options plists, `xcstrings` catalogs,
the diagnostic registry, code-signature blobs, linked binary formats and
the BSP/MCP framing — each run attacker bytes through a bounded parser
(HM-118's `ParseLimits`), each has a fuzz target, and the bundled CLI
verdicts stay fail-closed: a parse refusal is a typed `HBR-xxxx`
diagnostic, never a best-effort interpretation. The harm the model
records here is tampering (a project that hides targets or redirects
products), denial of service (pathological inputs that hang a session)
and elevation (a manifest that smuggles build settings into the compile
plan).

**Remote cache entries.** Cache content is hostile by assumption: another
machine wrote it, over a network, for a different workspace. The digest
paths (`reapi_digest`) refuse malformed names and sizes; the pack store
refuses truncated or oversized containers; the poisoning defense
(`hbr-remote` `trust.rs`) verifies keyed-BLAKE3 writer signatures before
a fetched action result is trusted, and quarantines suspects (HM-98);
the policy lane denies cache writes by default with an explicit CI
allow-list. The categories are spoofing (a forged writer identity),
tampering (a poisoned result replayed into a build) and elevation (a
cache entry that survives validation only to steer a later build).

**Downloaded binaries.** The `upgrade --apply` release archive and the
`sdk import` `.xip` are the two imports of executable or SDK content.
Both extract archives — the classic zip-slip surface. The hardening pins
(HM-123 A2) require extraction to refuse path traversal (`..`
components), absolute entry paths and symlink escapes (links pointing
out of, or writing through, the extraction root) as typed refusals
before any bytes reach the disk, for every container format the tool
accepts: zip, tar, xip and xar.

**Network APIs.** The notary submission client, the REAPI wire and the
OIDC token transport talk to services that may be a proxy or an
impersonator. Responses are schema-checked and fail closed (HM-85, HM-97,
HM-98); tokens ride `Secret` types and the redacting-sink tests prove
credentials never reach logs; every request carries the env whitelist and
no absolute-path rule from C.3.

**Environment.** Environment variables and credentials feed the spawn
seam and the remote auth lane. The `EnvPolicy` whitelist (§6) decides
what a child tool may see; credential sources (`file`, `env`, keychain)
are probed by `doctor secrets` and refused typed where the host cannot
honor them; secrets are `Secret<[u8; 32]>`/`Secret<String>` holders that
redact on drop and in logs. The categories are information disclosure
and spoofing.

## Matrix maintenance

- Adding an entry point: add the `[[entry]]` row (surface, STRIDE
  categories, consuming symbol, coverage), land the harness in the same
  change, and re-run `cargo xtask security-check`.
- The check is part of CI (the `Security audit check (HM-123 A1)` step
  next to the fuzz-program check), so an unmapped entry point cannot
  merge.
- The supply-chain half (dependency audits, SBOM, provenance) lives in
  [`SECURITY.md`](../SECURITY.md) and `supply-chain/`; the disclosure
  process is `SECURITY.md`'s to own.
