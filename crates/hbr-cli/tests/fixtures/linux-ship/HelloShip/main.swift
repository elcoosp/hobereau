// The HM-102 fixture app: one source, no storyboard, no Metal — the shape
// a Linux host ships with native engines only. Foundation-free on
// purpose: a swift.org toolchain carries no Darwin Swift overlays, so
// `import Foundation` cannot cross-compile for iOS from Linux (the T4
// lanes in `.github/workflows/linux-ship-t4.yml` compile this exact
// file on both hosts and compare the pre-signature digests, A1). The
// string catalog beside it still ships as a compiled resource.
let greetingKey = "greeting"
print("HelloShip: \(greetingKey)")
