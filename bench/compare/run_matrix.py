#!/usr/bin/env python3
"""Interleaved head-to-head bench: one scenario, every runner, per repeat.

Running the three runners back to back inside each repeat cancels machine
drift (thermal, background load); each sample records the load average so
a noisy run can be told apart afterwards.

Prints CSV: scenario,runner,iteration,wall_ms,load1
Usage: run_matrix.py <app-dir> <scenario> <repeats> [runner ...]
"""
import os
import shutil
import subprocess
import sys
import time

APP = os.path.abspath(sys.argv[1])
SCENARIO = sys.argv[2]
REPS = int(sys.argv[3])
RUNNERS = sys.argv[4:] or ["hobereau", "swift", "xcodebuild"]

ENV = dict(os.environ)
HBR_BIN = os.environ.get("HBR_BIN_DIR", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "target", "release"))
ENV["PATH"] = HBR_BIN + ":" + ENV["PATH"]
ENV["HBR_CACHE_DIR"] = os.path.join(APP, ".cache")

CORPUS = os.path.isdir(os.path.join(APP, "Sources", "Mod23"))
LEAF = os.path.join(APP, "Sources", "Mod23", "Mod23File3.swift" if CORPUS
                    else "main.swift")
MID = os.path.join(APP, "Sources", "Mod05", "Mod05File0.swift")


def wipe(runner):
    keep = os.path.join(APP, ".cache", "toolchain-meta")
    saved = os.path.join(APP, ".toolchain-meta.keep")
    if os.path.isdir(keep):
        shutil.rmtree(saved, ignore_errors=True)
        os.rename(keep, saved)
    for rel in (".hobereau", ".build", "build", "DerivedData", ".cache",
                "HelloPbxproj.xcodeproj/project.xcworkspace/xcuserdata"):
        shutil.rmtree(os.path.join(APP, rel), ignore_errors=True)
    if os.path.isdir(saved):
        os.makedirs(os.path.dirname(keep), exist_ok=True)
        os.rename(saved, keep)


def cmd(runner):
    if runner == "hobereau":
        return ["hobereau", "build"]
    if runner == "swift":
        return ["swift", "build"]
    if CORPUS:
        return ["xcodebuild", "-scheme", "BenchKit", "-destination",
                "platform=macOS", "-derivedDataPath", "DerivedData", "build"]
    return ["xcodebuild", "-project", "HelloPbxproj.xcodeproj", "-scheme",
            "HelloPbxproj", "-derivedDataPath", "DerivedData", "build"]


def build(runner):
    r = subprocess.run(cmd(runner), cwd=APP, env=ENV,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    if r.returncode != 0:
        sys.stderr.write(f"FAILED {runner} {SCENARIO}: "
                         f"{r.stderr.decode()[-500:]}\n")
        sys.exit(1)


def strip_marker(path, marker):
    lines = open(path).read().splitlines(True)
    open(path, "w").writelines([l for l in lines if marker not in l])


def body_edit(seed):
    strip_marker(LEAF, "benchBody")
    with open(LEAF, "a") as handle:
        handle.write(f"\nprivate func benchBody{seed}() -> Int {{ {seed} }}\n")


def interface_edit(seed):
    text = open(MID).read()
    import re
    text = re.sub(r"public let Mod05Seed = \d+", f"public let Mod05Seed = {seed}", text)
    open(MID, "w").write(text)


def load1():
    try:
        return os.getloadavg()[0]
    except OSError:
        return 0.0


for i in range(1, REPS + 1):
    seed = 3000 + i * 11
    for runner in RUNNERS:
        if SCENARIO == "clean":
            wipe(runner)
        elif SCENARIO == "no-op":
            wipe(runner)
            build(runner)
        elif SCENARIO == "body-edit":
            wipe(runner)
            build(runner)
            body_edit(seed)
        elif SCENARIO == "interface-edit":
            wipe(runner)
            build(runner)
            interface_edit(seed)
        elif SCENARIO == "link-only":
            wipe(runner)
            build(runner)
            for rel in ("build/bin/BenchApp", "build/bin/HelloPbxproj",
                        ".build/debug/BenchApp", ".build/debug/HelloPbxproj",
                        "DerivedData/Build/Products/Debug/BenchApp.app",
                        "DerivedData/Build/Products/Debug/BenchApp"):
                p = os.path.join(APP, rel)
                if os.path.isdir(p):
                    shutil.rmtree(p, ignore_errors=True)
                elif os.path.exists(p):
                    os.remove(p)
        t0 = time.perf_counter()
        build(runner)
        print(f"{SCENARIO},{runner},{i},{(time.perf_counter() - t0) * 1000:.0f},"
              f"{load1():.1f}", flush=True)
