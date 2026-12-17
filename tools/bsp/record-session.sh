#!/bin/sh
# The HM-106 A5 T3 lane (nightly macOS): the REAL sourcekit-lsp
# conversation. The repository-wide spawn-seam audit (HM-07 A1,
# crates/hbr-exec/tests/repo_spawn_seam.rs) sanctions process spawns
# only inside crates/hbr-exec — so this lane lives in the workflow's
# shell step, not in Rust source. It records the live session and
# replays it against `hobereau bsp` (the corpus sample root rides
# HBR_CORPUS_ROOT; the server argv rides HBR_BSP_SERVER).
set -eu
: "${HBR_CORPUS_ROOT:?the corpus sample root must be set}"
: "${HBR_BSP_SERVER:?the hobereau bsp server argv must be set}"

command -v sourcekit-lsp >/dev/null 2>&1 || {
    echo "sourcekit-lsp is not on PATH; the T3 lane refuses honestly" >&2
    exit 1
}
python3 - "$HBR_CORPUS_ROOT" "$HBR_BSP_SERVER" << 'PYEOF'
import json, subprocess, sys, os

root, server_argv = sys.argv[1], sys.argv[2].split()
sample = os.environ.get(
    "HBR_CORPUS_SAMPLE",
    "Sources/HelloApp/Hello.swift",
)

def frame(obj):
    body = json.dumps(obj).encode()
    return f"Content-Length: {len(body)}\r\n\r\n".encode() + body

requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize",
     "params": {"displayName": "hm106-t3", "version": "1",
                "bspVersion": "2.0.0", "capabilities": {},
                "rootUri": f"file://{root}"}},
    {"jsonrpc": "2.0", "id": 2, "method": "workspace/buildTargets", "params": {}},
    {"jsonrpc": "2.0", "id": 3, "method": "buildTarget/prepare",
     "params": {"targets": [{"uri": "bsp://HelloApp/HelloApp"}]}},
    {"jsonrpc": "2.0", "id": 4, "method": "textDocument/sourceKitOptions",
     "params": {"textDocument": {"uri": f"file://{root}/{sample}"},
                "target": {"uri": "bsp://HelloApp/HelloApp"}}},
]

proc = subprocess.Popen(
    server_argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    cwd=root)
proc.stdin.write(b"".join(frame(r) for r in requests))
proc.stdin.flush()

answered = 0
buffer = b""
while answered < 4:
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
    if "result" in message:
        text = json.dumps(message["result"])
        assert "@repo" not in text and "@sdk" not in text, (
            "the live session's argv carries unresolved anchors: " + text)
    buffer = rest[length:]
proc.kill()
print(f"the live sourcekit-lsp session answered {answered} requests "
      "with resolved argv (A5)")
PYEOF
