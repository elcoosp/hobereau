// The Swift reference plugin (HM-112 Scope: "Rust and Swift examples").
//
// Compile on a macOS host (the Linux session sandbox has no swiftc; the
// Swift lane rides the macOS CI):
//
//     swiftc crates/hbr-plugin-sdk/examples/swift/ref_plugin.swift -o ref-plugin-swift
//
// The binary answers the same one-request-per-spawn contract as
// `ref_echo`: `initialize` with protocolVersion 1, `plugin/perform` with
// every declared output echoed.

import Foundation

let input = FileHandle.standardInput.readDataToEndOfFile()
guard
    let request = try? JSONSerialization.jsonObject(with: input) as? [String: Any],
    let method = request["method"] as? String
else {
    exit(1)
}

let id = request["id"] ?? 0

func reply(_ result: [String: Any]) -> Never {
    let response: [String: Any] = ["jsonrpc": "2.0", "id": id, "result": result]
    if let data = try? JSONSerialization.data(withJSONObject: response),
       let line = String(data: data, encoding: .utf8) {
        FileHandle.standardOutput.write(Data((line + "\n").utf8))
    }
    exit(0)
}

switch method {
case "initialize":
    let capabilities = (request as NSDictionary).value(forKeyPath: "params.capabilities") as? [String] ?? []
    reply([
        "protocolVersion": 1,
        "pluginVersion": "ref-plugin-swift-0.1.0",
        "capabilities": capabilities,
    ])
case "plugin/perform":
    let outputs = ((request as NSDictionary).value(forKeyPath: "params.outputs") as? [String] ?? [])
        .map { ["path": $0, "content": "ref-plugin-swift-v1: \($0)"] }
    reply(["stdout": "ref-plugin-swift performed", "outputs": outputs])
default:
    let response: [String: Any] = [
        "jsonrpc": "2.0",
        "id": id,
        "error": ["code": -32601, "message": "the method is not part of the plugin protocol"],
    ]
    if let data = try? JSONSerialization.data(withJSONObject: response),
       let line = String(data: data, encoding: .utf8) {
        FileHandle.standardOutput.write(Data((line + "\n").utf8))
    }
    exit(0)
}
