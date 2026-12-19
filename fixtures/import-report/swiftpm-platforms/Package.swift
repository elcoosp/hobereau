// swift-tools-version:5.9
let package = Package(
    name: "MultiDemo",
    platforms: [.macOS(.v13), .iOS(.v17), .tvOS(.v17)],
    targets: [
        .executableTarget(name: "App"),
    ]
)
