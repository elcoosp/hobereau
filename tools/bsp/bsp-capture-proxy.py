#!/usr/bin/env python3
"""Transparent framing proxy that records a BSP conversation.

Usage: python3 bsp-capture-proxy.py --capture <file> <server argv...>
(or HBR_BSP_CAPTURE=<file> when no --capture flag is given).

Every JSON-RPC frame is forwarded unchanged and appended to the capture
file as one NDJSON line: {"dir": "client"|"server", "msg": <object>}.
Used by `tools/bsp/record-session.sh` to refresh the real sourcekit-lsp
replay fixture (HM-106 A1); the capture carries host paths verbatim, so
normalize roots to @repo/@sdk before checking it in.
"""
import json
import os
import subprocess
import sys
import threading

args = sys.argv[1:]
if args[:1] == ["--capture"]:
    log_path = args[1]
    args = args[2:]
else:
    log_path = os.environ["HBR_BSP_CAPTURE"]
log_lock = threading.Lock()
child = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE)


def record(direction, body):
    with log_lock:
        with open(log_path, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"dir": direction, "msg": json.loads(body)}) + "\n")


def pump(src, dst, direction):
    buf = b""
    try:
        while True:
            chunk = src.read(1)
            if not chunk:
                break
            buf += chunk
            if b"\r\n\r\n" not in buf:
                continue
            header, rest = buf.split(b"\r\n\r\n", 1)
            length = None
            for line in header.decode().split("\r\n"):
                if line.lower().startswith("content-length:"):
                    length = int(line.split(":", 1)[1].strip())
            if length is None:
                dst.write(header + b"\r\n\r\n")
                dst.flush()
                buf = b""
                continue
            while len(rest) < length:
                more = src.read(length - len(rest))
                if not more:
                    return
                rest += more
            body, buf = rest[:length], rest[length:]
            record(direction, body)
            dst.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
            dst.flush()
    except (BrokenPipeError, OSError):
        pass


client_to_server = threading.Thread(target=pump, args=(sys.stdin.buffer, child.stdin, "client"))
server_to_client = threading.Thread(target=pump, args=(child.stdout, sys.stdout.buffer, "server"))
client_to_server.start()
server_to_client.start()
server_to_client.join()
child.wait()
