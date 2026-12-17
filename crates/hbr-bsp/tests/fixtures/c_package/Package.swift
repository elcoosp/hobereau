// swift-tools-version:5.9
// The HM-106 compdb fixture: a minimal SwiftPM package with a C target
// (A4: "covering all C-family TUs"). The declarative subset the real
// importer accepts — a plain target, no dependencies.
import PackageDescription

let package = Package(
    name: "CPackage",
    targets: [
        .target(name: "CCore")
    ]
)
