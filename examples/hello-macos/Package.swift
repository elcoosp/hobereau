// swift-tools-version:5.9
import PackageDescription

// The phase-1 demo app (docs/ARCHITECTURE.md §12 HM-12): a minimal macOS
// executable target with one resource. On Linux, `hobereau build --repo
// examples/hello-macos` (or the hbr-cli tests) drives it entirely through
// the §5.4 fake tools; on macOS the same layout builds with the real
// toolchain and pgr.

let package = Package(
    name: "HelloApp",
    platforms: [
        .macOS(.v13)
    ],
    targets: [
        .executableTarget(
            name: "HelloApp",
            path: "Sources/HelloApp",
            resources: [
                .copy("Assets/carrot.txt")
            ]
        )
    ]
)
