// swift-tools-version:5.9
let package = Package(
    name: "ResDemo",
    targets: [
        .target(
            name: "Shiny",
            resources: [.process("Assets/ShinyAssets.xcassets")]
        ),
    ]
)
