# Release checklist (HM-32)

The steps to cut a hobereau release. The plan of record is
[`ROADMAP.md`](../ROADMAP.md); this checklist is the human half of the
pipeline [`cargo xtask release`](../xtask/src/release.rs) and
[`.github/workflows/release.yml`](../.github/workflows/release.yml)
automate — nothing here is optional, and everything the machines already
prove is listed so the reviewer knows what to look at.

## 1. Freeze

- Confirm the release milestone set is complete: the roadmap rows for the
  release (v0.1 = HM-01..HM-33) are done **in code** — verify in the
  repository, never trust the `status` front-matter field.
- `cargo xtask gates` green locally (G0-G7, exactly what CI runs).
- The workspace version (`[workspace.package] version` in the root
  `Cargo.toml`) is the version you intend to ship; the default release tag
  is `v<version>`.

## 2. Tag

- Tag the release commit: `git tag -a v0.1.0 -m "v0.1.0"` and push the tag
  (`git push origin v0.1.0`). The release workflow triggers only on `v*`
  tags.
- The tag commit's unix epoch becomes `SOURCE_DATE_EPOCH` for every build
  — never the wall clock.

## 3. CI build matrix

`.github/workflows/release.yml` runs on the tag push:

1. **build** — four native jobs (macOS arm64/x86_64, Linux
   x86_64/aarch64), each `cargo build --release --locked` with
   `SOURCE_DATE_EPOCH` and `RUSTFLAGS --remap-path-prefix`, staging
   `dist/hobereau-<target>` and the `hobereau-<target>.tar.gz` archive
   (reproducible `tar`: sorted names, root owner, the tag-epoch mtime).
2. `cargo xtask release checksums` writes `SHA256SUMS` over everything in
   `dist/`; `cargo xtask release sbom` writes the CycloneDX 1.5 document
   from `Cargo.lock` (deterministic: no timestamp, no serial).
3. **attest** — `actions/attest-build-provenance` signs the build
   provenance over the staged artifacts (`id-token: write`).
4. **release** — `git-cliff` (cliff.toml) renders `CHANGELOG.md` from the
   Conventional Commits history; the GitHub release publishes the
   artifacts, `SHA256SUMS` and the changelog; the Homebrew tap formula is
   rendered from `packaging/hobereau.rb.template` and pushed to
   `elcoosp/homebrew-hobereau` when `HOMEBREW_TAP_TOKEN` is set.
5. **reproducibility** — `cargo xtask release rebuild-check` builds the
   tag twice (package-clean between) and exits non-zero unless the binary
   digests match. A red reproducibility job is a stop-ship: do not publish
   or announce.

## 4. Post-flight verification

- Download the release, run `sha256sum -c SHA256SUMS` — every line ok.
- `curl -s https://github.com/elcoosp/hobereau/releases/download/v0.1.0/...`
  plus the `attestations` API: the provenance statement references the tag
  and the workflow run.
- Smoke the installer on both OSes (macOS uses `shasum -a 256`, Linux
  `sha256sum`):

  ```sh
  sh install.sh --version v0.1.0 --destination /tmp/hobereau-bin
  /tmp/hobereau-bin/hobereau --version --json
  ```

  The JSON report carries the crate version, the baked git sha and the
  schema versions (journal, config).
- Tamper check (the A3 pin): edit any byte of a downloaded artifact,
  `sh install.sh --from <tampered-dir> --destination /tmp/x` must refuse
  with a checksum mismatch and install nothing.
- `cargo binstall hobereau` resolves the release archives through the
  `[package.metadata.binstall]` metadata in `crates/hbr-cli/Cargo.toml`.

## 5. Announce

- Publish the release notes (git-cliff output) and update the README
  quickstart if the install path changed. Notarizing hobereau itself is
  dogfooded later (HM-85); cross-built macOS binaries ship unsigned until
  then — documented in the milestone's risk register.
