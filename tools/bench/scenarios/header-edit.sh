#!/bin/sh
# HM-65 A4 bench scenario "header-edit": touch the module's public
# "header" — for the SwiftPM sample that is the package's root source
# (Swift has no headers; the interface-carrying file is the stand-in),
# for the Xcode project any Objective-C header if one exists.
#
# Usage: tools/bench/scenarios/header-edit.sh <app-dir> [runner]
# Prints: "<runner> wall_ms <float>" on stdout; a refusal exits 2 (A.11).
set -eu

[ "$#" -ge 1 ] || { echo "refuse: usage: header-edit.sh <app-dir> [runner]" >&2; exit 2; }
APP_DIR="$1"
RUNNER="${2:-hobereau}"
[ -d "$APP_DIR" ] || { echo "refuse: app dir '$APP_DIR' does not exist" >&2; exit 2; }

# Prefer a real header; fall back to the alphabetically-first Swift
# interface file (documented stand-in, recorded in the ledger row).
HEADER=$(find "$APP_DIR" -name '*.h' -not -path '*/.build/*' -not -path '*/DerivedData/*' | sort | head -n 1)
if [ -n "$HEADER" ]; then
    grep -v 'bench-header-edit' "$HEADER" > "$HEADER.tmp" && mv "$HEADER.tmp" "$HEADER"
    printf '\n// bench-header-edit: the header interface changes\nstatic const int benchHeaderEditSeed = 1;\n' >> "$HEADER"
else
    SOURCE=$(find "$APP_DIR" -name '*.swift' -not -path '*/.build/*' -not -path '*/DerivedData/*' | sort | head -n 1)
    [ -n "$SOURCE" ] || { echo "refuse: the app has no header or Swift interface file" >&2; exit 2; }
    grep -v 'bench-header-edit' "$SOURCE" > "$SOURCE.tmp" && mv "$SOURCE.tmp" "$SOURCE"
    printf '\n// bench-header-edit: Swift interface stand-in (no C headers in this app)\n' >> "$SOURCE"
fi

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
