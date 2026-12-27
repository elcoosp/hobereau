#!/usr/bin/env python3
"""Generate a multi-module Swift corpus for the build benchmarks.

A realistic shape: N library targets in a dependency chain, each with M
source files that carry a small type and a couple of functions, plus one
executable that pulls them all in.

Usage: gen_corpus.py <dir> [modules] [files-per-module]
"""
import os
import shutil
import sys

OUT = sys.argv[1]
MODULES = int(sys.argv[2]) if len(sys.argv) > 2 else 24
FILES = int(sys.argv[3]) if len(sys.argv) > 3 else 6

shutil.rmtree(OUT, ignore_errors=True)
os.makedirs(os.path.join(OUT, "Sources"), exist_ok=True)


def module_source(module, index, count, file_index):
    deps = [f"Mod{index - k:02d}" for k in (1, 2, 3) if index - k >= 0]
    imports = "".join(f"import {dep}\n" for dep in deps)
    recall = "".join(
        f"        total += {dep}.{dep}Seed\n" for dep in deps
    )
    lines = [imports]
    if file_index == 0:
        lines.extend([
            f"/// The public surface of {module}.",
            f"public struct {module}Model {{",
            "    public var id: Int",
            "    public var label: String",
            "    public init(id: Int, label: String) {",
            "        self.id = id",
            "        self.label = label",
            "    }",
            "}",
            "",
            f"public let {module}Seed = {index + 1}",
            "",
            f"public func {module}Sum(_ values: [Int]) -> Int {{",
            "    var total = 0",
            "    for value in values {",
            "        total += value * value",
            "    }",
            recall.rstrip("\n"),
            "    return total",
            "}",
            "",
            f"public func {module}Describe(_ model: {module}Model) -> String {{",
            '    "\\(model.id):\\(model.label):\\(model.id % 7)"',
            "}",
            "",
        ])
    stem = f"{module}File{file_index}"
    for k in range(count):
        lines.extend([
            f"public func {stem}Helper{k}(_ value: Int) -> Int {{",
            f"    let base = value % {k + 3}",
            f"    return base * base + {k} + {module}Seed",
            "}",
            "",
            f"public struct {stem}Record{k} {{",
            "    public var amount: Int",
            "    public var name: String",
            "    public init(amount: Int, name: String) {",
            "        self.amount = amount",
            "        self.name = name",
            "    }",
            f"    public func scaled() -> Int {{ amount * {k + 2} }}",
            "}",
            "",
        ])
    return "\n".join(lines)


targets = []
for index in range(MODULES):
    module = f"Mod{index:02d}"
    deps = [f"Mod{index - k:02d}" for k in (1, 2, 3) if index - k >= 0]
    target_dir = os.path.join(OUT, "Sources", module)
    os.makedirs(target_dir, exist_ok=True)
    for f in range(FILES):
        name = "*.swift" if False else f"{module}File{f}.swift"
        with open(os.path.join(target_dir, name), "w") as handle:
            handle.write(module_source(module, index, FILES, f))
    targets.append((module, deps))

app_dir = os.path.join(OUT, "Sources", "BenchApp")
os.makedirs(app_dir, exist_ok=True)
app_imports = "".join(f"import {name}\n" for name, _ in targets)
app_body = "\n".join(
    f"let v{index} = {name}File0Helper0({index + 1})" for index, (name, _) in enumerate(targets)
)
app_total = " + ".join(f"v{index}" for index in range(len(targets)))
with open(os.path.join(app_dir, "main.swift"), "w") as handle:
    handle.write(
        f"{app_imports}\n{app_body}\nlet benchTotal = {app_total}\n"
        'print("BenchKit total: \\(benchTotal), \\(Mod00Sum([1, 2, 3]))")\n'
    )

manifest = [
    "// swift-tools-version:5.9",
    "import PackageDescription",
    "",
    "let package = Package(",
    '    name: "BenchKit",',
    "    platforms: [.macOS(.v13)],",
    "    targets: [",
]
for name, deps in targets:
    dep_list = ", ".join(f'"{dep}"' for dep in deps)
    manifest.append(
        f'        .target(name: "{name}",'
        + (f" dependencies: [{dep_list}]," if dep_list else "")
        + f' path: "Sources/{name}"),' 
    )
all_deps = ", ".join(f'"{name}"' for name, _ in targets)
manifest.append(
    f'        .executableTarget(name: "BenchApp", dependencies: [{all_deps}],'
    ' path: "Sources/BenchApp"),'

)
manifest.extend(["    ]", ")", ""])
with open(os.path.join(OUT, "Package.swift"), "w") as handle:
    handle.write("\n".join(manifest))

with open(os.path.join(OUT, "hobereau.toml"), "w") as handle:
    handle.write(
        '[project]\nname = "BenchApp"\nplatforms = ["macos"]\nmin_os = "13.0"\n'
        'bundle_identifier = "dev.elcoosp.benchkit"\n\n[link]\nbackend = "auto"\n\n'
        "[build]\njobs = 10\n"
    )

files = sum(len(names) for _, _, names in os.walk(os.path.join(OUT, "Sources")))
print(f"corpus at {OUT}: {MODULES} modules, {FILES} files each, {files} files total")
