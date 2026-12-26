#!/bin/sh
# The HM-106 A5 T3 lane (nightly macOS): the REAL sourcekit-lsp
# conversation. The repository-wide spawn-seam audit (HM-07 A1,
# crates/hbr-exec/tests/repo_spawn_seam.rs) sanctions process spawns
# only inside crates/hbr-exec — so this lane lives in the workflow's
# shell step, not in Rust source. It drives the live sourcekit-lsp
# against `hobereau bsp` over a scratch copy of the corpus sample: the
# copy carries the `buildServer.json` discovery the server writes, an
# editor opens the sample's Swift file, and the conversation must serve
# both a semantic diagnostic and a cross-module go-to-definition from
# hobereau's real sourceKitOptions argv (A5).
set -eu
: "${HBR_CORPUS_ROOT:?the corpus sample root must be set}"
: "${HBR_BSP_SERVER:?the hobereau bsp server argv must be set}"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -n "${HBR_BSP_CAPTURE:-}" ]; then
    # Refresh the A1 real recording: the proxy forwards every frame
    # unchanged and logs both directions to $HBR_BSP_CAPTURE (normalize
    # the host roots to @repo/@sdk before checking a fixture in).
    PYTHON_BIN="$(command -v python3)"
    HBR_BSP_SERVER="$PYTHON_BIN $SCRIPT_DIR/bsp-capture-proxy.py --capture $HBR_BSP_CAPTURE $HBR_BSP_SERVER"
fi

SOURCEKIT_LSP="$(command -v sourcekit-lsp || true)"
if [ -z "$SOURCEKIT_LSP" ] && command -v xcrun >/dev/null 2>&1; then
    SOURCEKIT_LSP="$(xcrun --find sourcekit-lsp 2>/dev/null || true)"
fi
if [ -z "$SOURCEKIT_LSP" ]; then
    echo "sourcekit-lsp is not on PATH; the T3 lane refuses honestly" >&2
    exit 1
fi

WORK_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/hm106-t3.XXXXXX")"
trap 'rm -rf "$WORK_ROOT"' EXIT
cp -R "$HBR_CORPUS_ROOT/." "$WORK_ROOT/"

python3 - "$WORK_ROOT" "$SOURCEKIT_LSP" "$HBR_BSP_SERVER" << 'PYEOF'
import json, os, queue, shlex, subprocess, sys, threading, time

root, sourcekit_lsp, server_argv = sys.argv[1], sys.argv[2], sys.argv[3].split()
root = os.path.abspath(root)

# The discovery file SourceKit-LSP reads at the workspace root. Its
# `languages` array is required by SourceKit-LSP's BuildServerConfig,
# and the argv is the absolute server argv the workflow built.
server_argv = [
    argv if os.path.isabs(argv) or "/" not in argv else os.path.abspath(argv)
    for argv in server_argv
]
connection = {
    "name": "hobereau-bsp",
    "version": "0.1.0",
    "bspVersion": "2.0.0",
    "languages": ["swift", "c", "cpp", "objective-c", "objective-c++"],
    "argv": server_argv,
}
# The spawn marker: if sourcekit-lsp silently falls back to its built-in
# SwiftPM build server (a swallowed build-server spawn failure), the A5
# assertions below must not pass. The wrapper records the spawn and execs
# the real server argv.
marker_path = os.path.join(root, ".hm106-bsp-spawned")
wrapper = os.path.join(root, ".hm106-bsp-server.sh")
with open(wrapper, "w") as handle:
    handle.write("#!/bin/sh\n")
    handle.write('echo spawned >> "%s"\n' % marker_path)
    handle.write("exec " + " ".join(shlex.quote(argument) for argument in server_argv) + "\n")
os.chmod(wrapper, 0o755)
connection["argv"] = [wrapper]
os.makedirs(os.path.join(root, ".bsp"), exist_ok=True)
with open(os.path.join(root, "buildServer.json"), "w") as handle:
    json.dump(connection, handle, indent=2)
# SourceKit-LSP also reads the BSP-spec `.bsp/<server>.json`; both
# discovery files must point at the spawn-marker wrapper so the
# conversation cannot fall back to SwiftPM.
with open(os.path.join(root, ".bsp", "hobereau.json"), "w") as handle:
    json.dump(connection, handle, indent=2)
os.makedirs(os.path.join(root, ".sourcekit-lsp"), exist_ok=True)
with open(os.path.join(root, ".sourcekit-lsp", "config.json"), "w") as handle:
    json.dump({"defaultWorkspaceType": "buildServer"}, handle)

def frame(obj):
    body = json.dumps(obj).encode()
    return f"Content-Length: {len(body)}\r\n\r\n".encode() + body

# 1. The server's own answers resolve the hermeticity anchors (the A5
# assertion the harness half mirrors).
requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "build/initialize",
     "params": {"displayName": "hm106-t3", "version": "1",
                "bspVersion": "2.2.0", "capabilities": {"languageIds": ["swift"]},
                "rootUri": f"file://{root}"}},
    {"jsonrpc": "2.0", "id": 2, "method": "workspace/buildTargets", "params": {}},
    {"jsonrpc": "2.0", "id": 3, "method": "buildTarget/prepare",
     "params": {"targets": [{"uri": "bsp://HelloApp/HelloApp"}]}},
    {"jsonrpc": "2.0", "id": 4, "method": "sourcekit/textDocument/sourceKitOptions",
     "params": {"textDocument": {"uri": f"file://{root}/Sources/HelloApp/main.swift"},
                "target": {"uri": "bsp://HelloApp/HelloApp"},
                "language": "swift"}},
]
proc = subprocess.Popen(server_argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        stderr=subprocess.PIPE, cwd=root)
proc.stdin.write(b"".join(frame(r) for r in requests))
proc.stdin.flush()

answered = 0
buffer = b""
while answered < len(requests):
    chunk = proc.stdout.read(1)
    if not chunk:
        sys.exit("the live server hung up before answering every request")
    buffer += chunk
    if b"\r\n\r\n" not in buffer:
        continue
    header, rest = buffer.split(b"\r\n\r\n", 1)
    length = int(header.decode().split(":")[1].strip())
    if len(rest) < length:
        continue
    message = json.loads(rest[:length])
    answered += 1
    if "error" in message:
        sys.exit("the live server refused a harness request: " + json.dumps(message["error"]))
    result = message["result"]
    text = json.dumps(result)
    assert "@repo" not in text and "@sdk" not in text, (
        "the live session's argv carries unresolved anchors: " + text)
    if isinstance(result, dict) and "compilerArguments" in result:
        assert result["compilerArguments"][-1].endswith("Sources/HelloApp/main.swift"), (
            "the queried file must ride the options argv: " + text)
    buffer = rest[length:]
proc.kill()

# 2. The real SourceKit-LSP conversation against the same server.
lsp = subprocess.Popen([sourcekit_lsp], cwd=root, stdin=subprocess.PIPE,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
messages = queue.Queue()

def reader():
    stream = lsp.stdout
    buf = b""
    while True:
        chunk = stream.read(1)
        if not chunk:
            return
        buf += chunk
        if b"\r\n\r\n" not in buf:
            continue
        header, rest = buf.split(b"\r\n\r\n", 1)
        length = int(header.decode().split(":")[1].strip())
        while len(rest) < length:
            more = stream.read(length - len(rest))
            if not more:
                return
            rest += more
        body, buf = rest[:length], rest[length:]
        messages.put(json.loads(body))

threading.Thread(target=reader, daemon=True).start()

def send(obj):
    lsp.stdin.write(frame(obj))
    lsp.stdin.flush()

def wait_for(predicate, what, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            message = messages.get(timeout=min(1.0, max(0.05, deadline - time.time())))
        except queue.Empty:
            continue
        if message.get("method") == "window/showMessage":
            text = message.get("params", {}).get("message", "")
            if "Failed to initialize build server" in text:
                sys.exit("sourcekit-lsp refused the build server: " + text)
        if predicate(message):
            return message
    sys.exit(f"timed out waiting for {what}")

file_uri = f"file://{root}/Sources/HelloApp/main.swift"
source_path = os.path.join(root, "Sources", "HelloApp", "main.swift")
valid_source = open(source_path).read()

send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
    "processId": None, "rootUri": f"file://{root}",
    "capabilities": {"window": {"workDoneProgress": True, "showMessage": {}},
                     "textDocument": {"publishDiagnostics": {"versionSupport": True},
                                      "definition": {"linkSupport": False}}}}})
send({"jsonrpc": "2.0", "method": "initialized", "params": {}})
wait_for(lambda m: m.get("id") == 1 and "result" in m,
         "the sourcekit-lsp initialize result", 60)

send({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
    "textDocument": {"uri": file_uri, "languageId": "swift",
                     "version": 1, "text": valid_source}}})
wait_for(lambda m: m.get("method") == "textDocument/publishDiagnostics"
         and m.get("params", {}).get("uri") == file_uri,
         "publishDiagnostics for the opened sample", 120)

# Cross-module go-to-definition: the `Foundation` import resolves into the
# Foundation module's generated interface (a different module/file).
lines = valid_source.splitlines()
foundation_line, foundation_char = next(
    (index, line.index("Foundation") + 1)
    for index, line in enumerate(lines) if "import Foundation" in line)
send({"jsonrpc": "2.0", "id": 2, "method": "textDocument/definition", "params": {
    "textDocument": {"uri": file_uri},
    "position": {"line": foundation_line, "character": foundation_char}}})
definition = wait_for(lambda m: m.get("id") == 2,
                      "the cross-module definition response", 180)
locations = definition.get("result") or []
assert isinstance(locations, list) and locations, (
    "go-to-definition returned no location: " + json.dumps(definition))
definition_uri = locations[0].get("uri", "")
assert definition_uri != file_uri and definition_uri.endswith(
    (".swiftinterface", ".swift", ".swiftmodule")), (
    "go-to-definition did not cross modules: " + json.dumps(definition))

# Semantic diagnostics: an injected type error must be reported by
# sourcekitd using hobereau's argv.
broken_source = valid_source + '\nlet hm106Broken: Int = "not an integer"\n'
send({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
    "textDocument": {"uri": file_uri, "version": 2},
    "contentChanges": [{"text": broken_source}]}})
diagnostics = wait_for(
    lambda m: m.get("method") == "textDocument/publishDiagnostics"
    and m.get("params", {}).get("uri") == file_uri
    and m.get("params", {}).get("diagnostics"),
    "a semantic diagnostic for the injected type error", 180)
reported = diagnostics["params"]["diagnostics"]
assert any(item.get("severity") == 1 for item in reported), (
    "the injected error must be reported as an error: " + json.dumps(reported))

send({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": None})
send({"jsonrpc": "2.0", "method": "exit", "params": None})
try:
    lsp.wait(timeout=10)
except subprocess.TimeoutExpired:
    lsp.kill()

assert os.path.exists(marker_path), (
    "sourcekit-lsp never spawned the hobereau bsp server (fell back to its own build server?)")
print("sourcekit-lsp served diagnostics and cross-module go-to-definition "
      f"over hobereau bsp ({answered} BSP requests, definition -> "
      f"{os.path.basename(definition_uri)}, {len(reported)} diagnostic(s)) (A5)")
PYEOF
