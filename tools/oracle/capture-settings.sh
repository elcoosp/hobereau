#!/usr/bin/env bash
# The HM-39 settings-oracle capture script (macOS): records the
# `xcodebuild -showBuildSettings -json` captures for the pinned tuples
# with their Xcode/SDK stamps.
#
# The capture logic itself is the one-command refresh in `xtask` (HM-39
# A3: "Captures record Xcode version, build number and SDK version and
# refresh with one command"): this script is the macOS entry point the
# nightly job and local macOS runs call, so the recorded artifacts never
# depend on a shell variable being set correctly by hand. It refuses on a
# host without `xcodebuild` (the capture must record real xcodebuild
# output).
set -euo pipefail

if ! command -v xcodebuild >/dev/null 2>&1; then
    echo "oracle capture: no xcodebuild on PATH; run this on a macOS host" \
        "with Xcode (or let the nightly macOS job capture)" >&2
    exit 2
fi
cd "$(dirname "$0")/../.."
exec cargo xtask oracle refresh "$@"
