# Signing

Code signing rides the `hbr-sign` crate's credential model and the
v0.5 "Sign & Ship" train: ad-hoc signing, CMS deep signing, profiling
provisioning, archive/IPA and the preflight validation that refuses an
unsigned or mismarked artifact before it ships.

## Credentials

Credentials come from declared sources — the keychain on macOS, the
environment or a credential file on other hosts — and the source of
every credential is recorded (`CredentialSource`); a credential's
material never enters a key, a cache artifact or a journal event.

## The signing surface

The signing actions are part of the plan graph like every other
producer action: their invocations are typed argv surfaces, their keys
content-derived, their outputs CAS-tracked. `hobereau why` on a
signing action shows the identity, entitlements and provisioning
profile that hashed into the key.

## Deep signing

A bundle's nested code signs inside-out — every framework, dylib,
extension and XPC service before the app — through
`hbr_sign::deep_reseal`: the order is dependencies-first and
deterministic from the discovered component graph, and every component
is cached by the BLAKE3 digest of its pre-seal inputs plus the signing
identity, so mutating one resource re-signs only the owning chain (a
child's re-sealed blob is content under its parent) and the journal
records the hits and the re-seals. Each component's
`_CodeSignature/CodeResources` follows real `codesign`'s manifest: the
`files2` dict carries the raw SHA-256 `hash2` of every resource and the
`cdhash`/`requirement` pair of every nested component, with the
`rules`/`rules2` rule sets `codesign` emits (versioned frameworks place
their manifest at `Versions/A/_CodeSignature`). The deterministic
render is pinned against recorded `codesign` oracle manifests, and the
macOS corpus lane verifies the deep-sealed fixture with
`codesign --verify --deep --strict`.

## Preflight

`hobereau verify` validates an archive or IPA against the project's
declared signing intent before distribution: bundle identifiers,
entitlements, profile validity and the deep-signature structure. A
refusal carries a registered diagnostic with the remediation text —
`hobereau explain HBR-xxxx` renders it anywhere, no project required:

```sh
hobereau explain HBR-0902
```

## Notarization

Notarization is the one signing-adjacent step that talks to a remote
service; it is explicit, feature-scoped and never runs as part of a
plain build (the same posture as [hermeticity](../concepts/hermeticity.md)
demands: no network by default). The recorded fixtures for the
notary upload endpoints carry tool version stamps — the golden
behavior is pinned, not improvised.
