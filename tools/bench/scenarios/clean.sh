#!/bin/sh
# HM-65 A4 bench scenario "clean": wipe every build state, then time one
# full build. "Bench scenarios are scripted and reproducible from a clean
# checkout."
#
# Usage: tools/bench/scenarios/clean.sh <app-dir> [runner]
#   runner: hobereau (default) | swift | xcodebuild
# Prints: "<runner> wall_ms <float>" on stdout; a refusal exits 2 (A.11)
# with the reason on stderr. Idempotent and side-effect-bound to the app
# dir: no global state is touched.
set -eu

[ "$#" -ge 1 ] || { echo "refuse: usage: clean.sh <app-dir> [runner]" >&2; exit 2; }
APP_DIR="$1"
RUNNER="${2:-hobereau}"
[ -d "$APP_DIR" ] || { echo "refuse: app dir '$APP_DIR' does not exist" >&2; exit 2; }

# The wipe set covers every build dir the tools create under the app.
wipe() {
    rm -rf "$APP_DIR/.hobereau" "$APP_DIR/.build" "$APP_DIR/build" \
        "$APP_DIR/DerivedData" "$APP_DIR/HelloPbxproj.xcodeproj/project.xcworkspace/xcuserdata"
}

run_once() {
    if [ "$RUNNER" = "hobereau" ]; then
        command -v hobereau >/dev/null 2>&1 \
            || { echo "refuse: hobereau binary is not on PATH" >&2; exit 2; }
        (cd "$APP_DIR" && hobereau build)
    elif [ "$RUNNER" = "swift" ]; then
        command -v swift >/dev/null 2>&1 \
            || { echo "refuse: swift is not on PATH (pinned Apple Silicon runner)" >&2; exit 2; }
        (cd "$APP_DIR" && swift build)
    else
        command -v xcodebuild >/dev/null 2>&1 \
            || { echo "refuse: xcodebuild is not on PATH (pinned Apple Silicon runner)" >&2; exit 2; }
        (cd "$APP_DIR" && xcodebuild -project HelloPbxproj.xcodeproj -scheme HelloPbxproj \
            -derivedDataPath DerivedData build)
    fi
}

START=$(date +%s%N 2>/dev/null || python3 -c 'import time; print(time.monotonic_ns())')
wipe
run_once
END=$(date +%s%N 2>/dev/null || python3 -c 'import time; print(time.monotonic_ns())')
MS=$(( (END - START) / 1000000 ))
echo "$RUNNER wall_ms $MS"
