#!/bin/sh
# HM-65 A4 bench scenario "interface-edit": change the public interface
# of exactly one source file, then time the rebuild. A top-level public
# constant is appended (marked, stripped on rerun) — the module
# interface changes, so dependents rebuild too.
#
# Usage: tools/bench/scenarios/interface-edit.sh <app-dir> [runner]
# Prints: "<runner> wall_ms <float>" on stdout; a refusal exits 2 (A.11).
set -eu

[ "$#" -ge 1 ] || { echo "refuse: usage: interface-edit.sh <app-dir> [runner]" >&2; exit 2; }
APP_DIR="$1"
RUNNER="${2:-hobereau}"
[ -d "$APP_DIR" ] || { echo "refuse: app dir '$APP_DIR' does not exist" >&2; exit 2; }

SOURCE=$(find "$APP_DIR" -name '*.swift' -not -path '*/.build/*' -not -path '*/DerivedData/*' | sort | head -n 1)
[ -n "$SOURCE" ] || { echo "refuse: the app has no Swift sources to edit" >&2; exit 2; }
grep -v 'bench-interface-edit' "$SOURCE" > "$SOURCE.tmp" && mv "$SOURCE.tmp" "$SOURCE"
printf '\n// bench-interface-edit: the module interface changes\npublic let benchInterfaceEditSeed = 1\n' >> "$SOURCE"

build() {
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
build
END=$(date +%s%N 2>/dev/null || python3 -c 'import time; print(time.monotonic_ns())')
MS=$(( (END - START) / 1000000 ))
echo "$RUNNER wall_ms $MS"
