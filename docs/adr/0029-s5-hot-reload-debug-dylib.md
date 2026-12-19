# ADR-0029 — S5 hot reload: the debug-dylib layout and a socket-transport prototype lane

Status: accepted (HM-96 A4, spike S5; slice a of the L row — the
socket-transport implementation is slice b).

## Question

Can hobereau adopt the Xcode 16+ debug-dylib build layout and prototype
save-to-reload (dynamic replacement thunks driven by an injected agent
over a socket) without competing with Previews, and which Swift
constructs does the prototype support?

## Method

Read the public record: Apple's build-product layout documentation and
build-settings reference, the Xcode 16.3 release notes, ecosystem
reports of the `<name>.debug.dylib` naming (third-party build systems
and community posts), and the reverse-engineering write-ups of the
Previews engine's swiftc flags (the Guardsquare "Behind SwiftUI
Previews" analysis; the axe project's build-flag notes; the
rules_xcodeproj issue tracking the Xcode 16 requirement). No macOS host
or Xcode exists in the analysis sandbox; nothing was run against the
real tools — every fact below carries its source, and the layout golden
(`crates/hbr-link/tests/goldens/hm96_debug_dylib_layout.txt`) pins the
documented shape, labeled as such.

## Evidence

| Fact | Source |
|---|---|
| `ENABLE_DEBUG_DYLIB` controls the split-product mode and defaults to YES when the build target is a bundled executable | Apple, "Understanding build product layout changes in Xcode" (developer.apple.com/documentation/xcode/understanding-build-product-layout-changes). |
| "A stub executor that loads the dylib will be the main binary" | Apple, Xcode build settings reference (developer.apple.com/documentation/xcode/build-settings-reference, the `ENABLE_DEBUG_DYLIB` row). |
| Enabling the setting is required for the previews execution engine | The same build-settings reference row. |
| The product splits into a stub executable plus a `*.debug.dylib` (e.g. `App.app/App` + `App.app/App.debug.dylib`) | The layout-changes documentation; the naming confirmed by community reports (dev.to/puritanic "Why Xcode skips libSwiftCompatibilitySpandYlib…", reddit r/Xcode "phantom App.debug.dylib error"). |
| On-device debugging with the layout became supported in Xcode 16.3 (the earlier `ENABLE_DEBUG_DYLIB=NO` workaround "should no longer be necessary") | Apple, Xcode 16.3 release notes (developer.apple.com/documentation/xcode-release-notes/xcode-16_3-release-notes). |
| Third-party build systems must adopt the layout: Xcode 16 previews of executable targets refuse builds without `ENABLE_DEBUG_DYLIB=YES` | MobileNativeFoundation/rules_xcodeproj issue #3201 ("The executable target "XXX" needs the build setting "ENABLE_DEBUG_DYLIB" set to "YES""). |
| The Previews engine builds the app module with the swiftc frontend flags `-enable-implicit-dynamic` and `-enable-private-imports`, which relax the requirements for `@_dynamicReplacement(for:)` thunks (non-`dynamic` symbols and private imports become replaceable) | Guardsquare, "Behind SwiftUI Previews" (guardsquare.com/blog/behind-swiftui-previews); the axe project's README build-flag notes (github.com/k-kohey/axe). |

## Decision

Decision: go — for the T2 prototype scope; no-go stays fenced around
Previews.

1. **The layout is adopted as the plan-side capability** (HM-96 A1):
   with `ENABLE_DEBUG_DYLIB`, the build plans the stub executable (the
   product name stays the main binary) plus the sibling
   `<name>.debug.dylib`, whose install name is
   `@rpath/<name>.debug.dylib`, with the stub's rpath
   `@executable_path` resolving it inside the bundle. The link-side
   planning lives in `hbr-link` (`debug_dylib`,
   `debug_dylib_layout`/`dylib_link_argv`/`stub_link_argv`), the
   golden pins the documented oracle shape.
2. **The prototype transport is a socket protocol with an injected
   agent**, restricted to simulator and macOS destinations in debug
   configurations (A3's typed refusals gate everything else). The agent
   (slice b) receives the replacement dylib over the socket and applies
   dynamic-replacement thunks; the T2 lane runs against a fake agent
   exactly as the plan's pin requires. This is the prototype lane the
   spike was asked to price — not a Previews replacement.
3. **Supported Swift constructs** (the spike's second question): the
   replacement dylib supports what `@_dynamicReplacement(for:)`
   supports when the app module builds with `-enable-implicit-dynamic`
   and `-enable-private-imports` — function replacement across private
   and implicit-dynamic symbols, the mechanism the Previews engine
   itself builds with. Structural replacement (type layout changes,
   stored-property additions) is out: dynamic replacement swaps
   functions, not declarations. The compile side passes the two
   frontend flags through the settings catalog (`hbr-compile`), the
   same way every other setting lowers.

## Consequences

- `hbr-link` grows the layout planner (slice a); `hbr-device` grows the
  hot-reload gate and, in slice b, the socket transport and the
  recompile-deliver loop (A2).
- The linker risk the plan named ("linker may lack -interposable") is
  absorbed by the design: dynamic replacement does not need
  `-interposable` — the thunk mechanism rides the Swift runtime's
  replacement registration when the replacement dylib loads, which is
  how the Previews engine operates on the stock linker. The upstream
  gap register stays empty for this row unless the slice-b fake-agent
  protocol reveals otherwise.
- The refusals are typed and registry-backed (`HBR-1630` device
  destinations, `HBR-1631` release configurations); the FENCE (no
  Previews replacement) holds — hobereau delivers dylibs to an agent,
  it does not render previews.
- The documented-shape golden (no local Xcode capture exists here)
  ratchets: when a macOS corpus run records the real Xcode 16 layout,
  the golden updates only to MATCH it (the recorded capture wins over
  the documented shape, per the differential-oracle decision D12).
