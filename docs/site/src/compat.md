# Compatibility

hobereau's compatibility story is recorded, not claimed: every upstream
surface the tool drives has a pinned document that says what is proven,
what falls back and what is refused.

## xcodebuild compatibility

`docs/XCODEBUILD-COMPAT.md` is the matrix of `.xcodeproj` and SwiftPM
constructs against their lowering: which build settings land in the
model, which build phases map to producer actions and which constructs
require a fallback. The migration guide walks the
[adoption path](howtos/migrate-from-xcodebuild.md); the matrix is the
reference you check when a construct refuses.

## peregrine (the linker)

The linker lives in the upstream [peregrine](https://github.com/elcoosp/peregrine)
project; `docs/contracts/peregrine.md` is the pinned contract — the
supported input formats, the fallback ladder (`fallback` journal
events name the backend chosen and the reason the preferred one was
refused) and the version expectations. The linker's own compatibility
document is upstream; the contract here is what hobereau relies on.

## Apple tool surfaces

Every Apple tool invocation goes through the recorded oracles: the
settings oracle (`cargo xtask oracle`) pins
`xcodebuild -showBuildSettings -json` behavior for the pinned samples,
the argv oracle (`cargo xtask argv-oracle`) pins the recorded build
description (the llbuild manifest plus the Xcode 26.4 SwiftDriver task
store and its `SwiftFileList` response file) and the synthesized
invocations, and the corpus job
(`cargo xtask corpus run`, macOS CI) builds the pinned sample with the
real toolchain. A tool change that would alter behavior is caught by
the oracle diff, not by a user's broken build.

## Editors and agents

The BSP server (`hbr-bsp`), the editor schemas under `editors/` and the
MCP agent interface (`hbr-mcp`) track the surface versions of their
protocols in their own docs pages (BSP, editors, MCP in `docs/`); the
contracts are additive — an older client keeps working when the server
gains a capability.
