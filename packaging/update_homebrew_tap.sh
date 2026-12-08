#!/bin/sh
# Renders the Homebrew formula from the checked-in template with the
# release tag and the SHA-256 digests of the macOS archives, then pushes
# the formula to the `elcoosp/homebrew-hobereau` tap. HM-32; the release
# workflow calls this when HOMEBREW_TAP_TOKEN is set.
#
# usage: update_homebrew_tap.sh <tag> <dist-dir>
#   <tag>       the release tag (v0.1.0)
#   <dist-dir>  the staged release directory (SHA256SUMS + archives)

set -eu

tag=${1:?usage: update_homebrew_tap.sh <tag> <dist-dir>}
dist=${2:?usage: update_homebrew_tap.sh <tag> <dist-dir>}
tap_repo=elcoosp/homebrew-hobereau
template="$(dirname "$0")/hobereau.rb.template"

[ -f "${dist}/SHA256SUMS" ] || {
    echo "update_homebrew_tap.sh: ${dist}/SHA256SUMS is missing" >&2
    exit 1
}
[ -n "${HOMEBREW_TAP_TOKEN:-}" ] || {
    echo "update_homebrew_tap.sh: HOMEBREW_TAP_TOKEN is not set — skipping the tap update" >&2
    exit 0
}

digest_for() {
    awk -v a="$1" '$2 == a { print $1; exit }' "${dist}/SHA256SUMS"
}

sha_arm64=$(digest_for "hobereau-aarch64-apple-darwin.tar.gz")
sha_x86_64=$(digest_for "hobereau-x86_64-apple-darwin.tar.gz")
[ -n "$sha_arm64" ] && [ -n "$sha_x86_64" ] || {
    echo "update_homebrew_tap.sh: the macOS archive digests are missing from SHA256SUMS" >&2
    exit 1
}

version=${tag#v}
formula=$(sed \
    -e "s|@VERSION@|${version}|g" \
    -e "s|@SHA256_ARM64@|${sha_arm64}|g" \
    -e "s|@SHA256_X86_64@|${sha_x86_64}|g" \
    "$template")

work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT INT TERM
git clone --depth 1 "https://x-access-token:${HOMEBREW_TAP_TOKEN}@github.com/${tap_repo}.git" "${work_dir}/tap"
mkdir -p "${work_dir}/tap/Formula"
printf '%s\n' "$formula" > "${work_dir}/tap/Formula/hobereau.rb"
cd "${work_dir}/tap"
git config user.name "hobereau-release-bot"
git config user.email "release@hobereau.invalid"
git add Formula/hobereau.rb
if git diff --cached --quiet; then
    echo "update_homebrew_tap.sh: the tap formula is already current"
    exit 0
fi
git commit -m "chore: hobereau ${tag}"
git push origin HEAD
echo "update_homebrew_tap.sh: pushed the formula for ${tag}"
