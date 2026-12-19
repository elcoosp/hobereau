# ADR index

Architecture decisions live in `docs/adr/NNNN-<topic>.md`. The index
below is curated around the site's concepts; the full, append-only set
is the `docs/adr/` directory in the repository. A decision record is
the only way plan-level behavior changes (ROADMAP section C.8) — code
and plan disagreements go through a record, never through a silent
edit.

| ADR | Topic |
|---|---|
| [0001](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0001-tool-driver-lives-in-hbr-exec.md) | The tool driver lives in hbr-exec (the one spawn seam) |
| [0002](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0002-action-key-tlv-preimage.md) | Action key TLV preimage |
| [0003](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0003-two-level-keys-and-early-cutoff.md) | Two-level keys and early cutoff |
| [0004](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0004-digest-newtype-and-racy-safe-stat-cache.md) | Digest newtype and racy-safe stat cache |
| [0005](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0005-audited-leaf-dependencies-for-io.md) | Audited leaf dependencies for I/O |
| [0006](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0006-data-driven-diagnostic-registry.md) | Data-driven diagnostic registry |
| [0007](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0007-hbr-events-single-observability-seam.md) | hbr-events: the single observability seam |
| [0008](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0008-platform-model-is-first-class.md) | The platform model is first-class |
| [0009](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0009-resident-daemon-and-persisted-state.md) | Resident daemon and persisted state |
| [0010](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0010-remote-execution-via-reapi.md) | Remote execution via REAPI |
| [0011](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0011-deny-by-default-trust-model.md) | Deny-by-default trust model |
| [0012](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0012-differential-oracles-and-equivalence-gates.md) | Differential oracles and equivalence gates |
| [0013](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0013-peregrine-firewall-v2.md) | Peregrine firewall v2 |
| [0014](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0014-agent-first-interfaces.md) | Agent-first interfaces |
| [0015](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0015-msrv-claimed-vs-tested.md) | MSRV: claimed vs tested |
| [0016](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0016-s9-settings-expansion-semantics.md) | Settings expansion semantics |
| [0017](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0017-s13-pbxproj-objectversions-and-synchronized-folders.md) | pbxproj object versions and synchronized folders |
| [0018](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0018-s9-argv-oracle-capture-source.md) | argv oracle capture source |
| [0019](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0019-s14-macro-plugin-determinism.md) | Macro plugin determinism |
| [0020](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0020-s10-swiftdeps-incremental.md) | swiftdeps incremental compilation |
| [0021](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0021-sandbox-technology-for-scripts.md) | Sandbox technology for scripts |
| [0022](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0022-s10-pgrd-protocol-contract.md) | PGRD protocol contract |
| [0023](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0023-llvm-cas-compile-caching.md) | LLVM CAS compile caching |
| [0024](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0024-casproxy-remote-protocol.md) | casproxy remote protocol |
| [0025](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0025-s12-metal-toolchain-availability.md) | Metal toolchain availability |
| [0026](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0026-s16-apple-codesign-reuse.md) | Apple codesign reuse |
| [0027](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0027-s4-appstore-connect-upload-path.md) | App Store Connect upload path |
| [0028](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0028-s6-physical-devices-from-linux.md) | Physical devices from Linux |
| [0029](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0029-s5-hot-reload-debug-dylib.md) | Hot-reload debug dylib |
| [0030](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0030-s8-reapi-digest-functions.md) | REAPI digest functions |
| [0031](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0031-linux-sdk-go-no-go.md) | Linux SDK: go / no-go |
| [0032](https://github.com/elcoosp/hobereau/blob/main/docs/adr/0032-native-car-writer-no-go.md) | Native `.car` writer: no-go |

Decisions whose outcome was **no-go** or **defer** close the dependent
scope honestly: the affected milestone's progress log records the
closure and the remaining pins stay open.
