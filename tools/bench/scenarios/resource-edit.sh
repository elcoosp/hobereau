#!/bin/sh
# HM-65 A4 bench scenario "resource-edit": change one resource, then
# time the rebuild. The edit appends a marked key to the first Info.plist
# (or a marked line to any .strings file); a resource-only edit must not
# recompile a single source file — that is exactly what the row proves.
#
# Usage: tools/bench/scenarios/resource-edit.sh <app-dir> [runner]
# Prints: "<runner> wall_ms <float>" on stdout, or "skip <reason>" with
# exit 0 when the app carries no editable resource; a refusal exits 2
# (A.11).
set -eu

[ "$#" -ge 1 ] || { echo "refuse: usage: resource-edit.sh <app-dir> [runner]" >&2; exit 2; }
APP_DIR="$1"
RUNNER="${2:-hobereau}"
[ -d "$APP_DIR" ] || { echo "refuse: app dir '$APP_DIR' does not exist" >&2; exit 2; }

RESOURCE=$(find "$APP_DIR" -name 'Info.plist' -o -name '*.strings' -not -path '*/.build/*' | sort | head -n 1)
if [ -z "$RESOURCE" ]; then
    echo "skip: the app carries no Info.plist or .strings resource"
    exit 0
fi
if [ "${RESOURCE##*.}" = "plist" ]; then
    grep -v 'bench-resource-edit' "$RESOURCE" > "$RESOURCE.tmp" && mv "$RESOURCE.tmp" "$RESOURCE"
    printf '<!-- bench-resource-edit: the resource changes -->\n' >> "$RESOURCE"
else
    grep -v 'bench-resource-edit' "$RESOURCE" > "$RESOURCE.tmp" && mv "$RESOURCE.tmp" "$RESOURCE"
    printf '\n/* bench-resource-edit: the resource changes */\n' >> "$RESOURCE"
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
