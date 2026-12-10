// swift-tools-version:5.9

let package = Package(
    name: "PluginDemo",
    targets: [
        .target(name: "Lib"),
        .plugin(name: "GenPlugin", capability: .buildTool),
    ]
)
