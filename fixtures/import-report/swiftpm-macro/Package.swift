// swift-tools-version:5.9

let package = Package(
    name: "MacroDemo",
    targets: [
        .macro(name: "MyMacro"),
        .target(name: "Lib", dependencies: ["MyMacro"]),
    ]
)
