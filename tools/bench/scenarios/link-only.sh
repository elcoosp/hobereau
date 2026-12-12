#!/bin/sh
# HM-65 A4 bench scenario "link-only": leave every object in place,
# remove only the final binary, and time the rebuild — the row measures
# the link (and the incremental machinery's ability to skip compilation).
#
# Usage: tools/bench/scenarios/link-only.sh <app-dir> [runner]
# Prints: "<runner> wall_ms <float>" on stdout; a refusal exits 2 (A.11).
set -eu

[ "$#" -ge 1 ] || { echo "refuse: usage: link-only.sh <app-dir> [runner]" >&2; exit 2; }
APP_DIR="$1"
RUNNER="${2:-hobereau}"
[ -d "$APP_DIR" ] || { echo "refuse: app dir '$APP_DIR' does not exist" >&2; exit 2; }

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

# Warm build produces the objects.
build

# Remove only the linked products (executables), keeping every object
# and every intermediate.
find "$APP_DIR" -type f \( -path '*/.build/debug/*' -o -path '*/.hobereau/*' \
    -o -path '*/DerivedData/Build/Products/*' \) -perm -111 -type f \
    ! -name '*.o' ! -name '*.a' -delete 2>/dev/null || true

START=$(date +%s%N 2>/dev/null || python3 -c 'import time; print(time.monotonic_ns())')
build
END=$(date +%s%N 2>/dev/null || python3 -c 'import time; print(time.monotonic_ns())')
MS=$(( (END - START) / 1000000 ))
echo "$RUNNER wall_ms $MS"
