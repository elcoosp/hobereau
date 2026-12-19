# Hermeticity

A build is hermetic when its outcome is a function of its declared
inputs — nothing else. hobereau enforces this on four surfaces:

1. **Argv, not tool state.** Every producer action declares its tool
   invocation as a typed argv surface (the `hbr-compile` factories);
   the argv digest, not wall-clock or environment, is part of the
   action key. The argv itself never enters the journal (P1
   hermeticity): the `tool_exec` event carries `argv_digest` only.
2. **Whitelisted environments.** Apple tools run under the §6
   `EnvPolicy` whitelist: the environment a tool sees is the declared,
   policy-filtered one, so a hostile `DYLD_*` or `SOURCEKIT_*` variable
   cannot leak into an output.
3. **No network by default.** Nothing in the default pipeline performs
   network I/O. The one networked surface is the explicit
   `hobereau upgrade` command; see the
   [network help topic](../reference/cli.md) and the
   [no-network policy](../faq.md#is-hobereau-telemetry-free).
4. **Content-addressed outputs.** Every action's outputs land in the
   CAS under their BLAKE3 digests; a dependent's key contains the
   digests of its inputs, so an unchanged dependency output stops
   propagation (the constructive-trace early cutoff).

Hermeticity is enforced by tests, not asserted: the fixture-project
snippets on this site run the real binary under a scrubbed environment,
and the `r0` reproducibility gate rebuilds the same sample at two
checkout roots and compares bytes.

## What is *not* hermetic

The host toolchain is a declared input, not a hidden one: toolchain
fingerprints (the SDK version, the Swift compiler build) are part of
the key slot that cache hits respect. A toolchain upgrade therefore
invalidates exactly the actions whose tool changed — and the
[doctor](../reference/cli.md) reports the fingerprint it sees.
