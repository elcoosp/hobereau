# Security Policy

Hobereau is a build tool that runs on developer machines and consumes
untrusted bytes every session: project files, remote cache entries,
downloaded archives, network API responses and the environment. This
document is the disclosure and advisory process (HM-123 A4); the threat
model over the entry points themselves lives in
[docs/THREAT_MODEL.md](docs/THREAT_MODEL.md), and the machine-readable
matrix it must stay in sync with is
[security/threat-model.toml](security/threat-model.toml) (enforced by
`cargo xtask security-check` in CI).

## Supported versions

Security fixes land on `main` and ride the next release. There are no
long-term support branches: the released binaries are produced by the
tagged release workflow, and every release carries the same gate set as
`main` (G0–G7 plus the security-audit and supply-chain checks). If you
cannot upgrade, the practical mitigation is to keep the tool offline:
every networked surface (`upgrade`, remote cache, notary) is explicit
and opt-in.

## Reporting a vulnerability

- **Do not open a public issue for a security report.** Use GitHub's
  private security advisory for `elcoosp/hobereau` (Security tab →
  Report a vulnerability), which reaches the maintainers directly and
  keeps the report private until a fix ships.
- Include: the affected command or crate, the untrusted-input surface
  (one of the five in the threat model), a minimal reproducer (a fixture
  archive, a project tree, a recorded wire response), and the impact you
  believe it has. A reproducer that rides the real seam (the CLI argv,
  a crafted container) is worth more than a description.
- You will get an acknowledgement within 5 business days, an assessment
  within 10, and a fix or an explicit decision (wontfix / by-design /
  upstream) within 30. If the fix needs longer, the advisory carries the
  interim state.

## Disclosure and advisory process

1. The report lands as a private GitHub security advisory.
2. The fix follows the repo's TDD discipline: a failing test quoting the
   reproduced shape, then the fix, then the gates. The test lands before
   the advisory publishes.
3. A release carrying the fix is cut, and the advisory is published with
   the affected version range, the fix version and credit for the
   reporter (unless they prefer anonymity).
4. If the vulnerability is exploited in the wild before the fix, the
   advisory publishes immediately with the mitigation, fix or no fix.

## Supply chain

- **Dependency policy**: the approved-list discipline from the ROADMAP
  (C.3) plus `cargo deny` (licenses and bans, gate G4) on every change.
- **Audits**: the cargo-vet store lives in `supply-chain/` in cargo-vet
  0.10's native three-file layout — `config.toml` (the exemption
  ledger, every entry carrying its `notes` reason and cargo-vet's
  criteria) plus `audits.toml` (first-party delta audits) and
  `imports.lock` (the import snapshot; no import peers are configured,
  so vetting never touches the network). At bootstrap every third-party
  dependency is exempt-listed with its reason; the audit backlog shrinks
  that list over time. The offline enforcement is `cargo xtask
  security-check` (the `vet` check, which reads the same store), and CI
  runs both the offline check and `cargo vet`.
- **Provenance**: release artifacts carry a CycloneDX SBOM
  (`cargo xtask release sbom`), a `SHA256SUMS` manifest and GitHub
  build-provenance attestations (`actions/attest-build-provenance`),
  and the release workflow verifies the staged set before publishing.
- **Reproducibility**: the release pipeline double-builds the same tag
  and records the byte-identity verdict (`cargo xtask release
  rebuild-check`).

## Hardening invariants

These are the properties the codebase maintains and tests pin; a
regression here is a security bug, not a style issue:

- Archive extraction (zip, tar, xip, xar) refuses path traversal,
  absolute entry paths and symlink escapes as typed refusals before any
  byte reaches the disk (HM-123 A2).
- Every untrusted-input entry point maps to a fuzz target or a test
  (HM-123 A1); the parsers run under `ParseLimits` (HM-118) so hostile
  inputs refuse bounded.
- No first-party `unsafe`, no wall-clock in keyed or cached content, no
  absolute paths, hostnames or usernames in anything keyed or journaled
  (C.3).
- Secrets live in `Secret` holders that redact on drop and in logs; the
  redacting-sink tests pin it.
- Cache writes are deny-by-default; cache reads verify keyed writer
  signatures and quarantine suspects (HM-98).
