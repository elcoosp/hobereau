#!/bin/sh
# hobereau installer (HM-32 A3): fetches a release artifact, verifies its
# SHA256SUMS entry, and only then installs the binary. A tampered artifact
# is refused — the checksum check gates the install, never the other way
# round.
#
# usage: install.sh [--version TAG] [--artifact NAME] [--destination DIR]
#                   [--from DIR] [--repo OWNER/NAME]
#
#   --version TAG       the release tag to install (default: latest)
#   --artifact NAME     the artifact file (default: detected for this host)
#   --destination DIR   the install directory (default: ~/.cargo/bin)
#   --from DIR          install from a local release directory instead of
#                       downloading (offline mode; used by the HM-32 tests
#                       and mirror deployments)
#   --repo OWNER/NAME   the GitHub repository (default: elcoosp/hobereau)
#
# Exit codes: 0 installed, 1 verification or install failure, 2 usage.

set -eu

usage() {
    echo "usage: install.sh [--version TAG] [--artifact NAME] [--destination DIR] [--from DIR] [--repo OWNER/NAME]" >&2
}

version=latest
artifact=""
destination=""
from_dir=""
repo=elcoosp/hobereau

while [ $# -gt 0 ]; do
    case "$1" in
        --version)
            [ $# -ge 2 ] || { usage; exit 2; }
            version=$2; shift 2 ;;
        --artifact)
            [ $# -ge 2 ] || { usage; exit 2; }
            artifact=$2; shift 2 ;;
        --destination)
            [ $# -ge 2 ] || { usage; exit 2; }
            destination=$2; shift 2 ;;
        --from)
            [ $# -ge 2 ] || { usage; exit 2; }
            from_dir=$2; shift 2 ;;
        --repo)
            [ $# -ge 2 ] || { usage; exit 2; }
            repo=$2; shift 2 ;;
        --help|-h)
            usage; exit 0 ;;
        *)
            echo "install.sh: unknown argument: $1" >&2
            usage
            exit 2 ;;
    esac
done

# Detects the release artifact for this host (the HM-32 build matrix).
detect_artifact() {
    os=$(uname -s)
    machine=$(uname -m)
    case "$os" in
        Linux) triple_os=unknown-linux-gnu ;;
        Darwin) triple_os=apple-darwin ;;
        *)
            echo "install.sh: unsupported host OS: $os" >&2
            exit 1 ;;
    esac
    case "$machine" in
        x86_64|amd64) triple_arch=x86_64 ;;
        aarch64|arm64) triple_arch=aarch64 ;;
        *)
            echo "install.sh: unsupported host architecture: $machine" >&2
            exit 1 ;;
    esac
    echo "hobereau-${triple_arch}-${triple_os}"
}

[ -n "$artifact" ] || artifact=$(detect_artifact)
[ -n "$destination" ] || destination="${HOME}/.cargo/bin"

work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT INT TERM

# Fetches the artifact and its checksum manifest into the work directory.
if [ -n "$from_dir" ]; then
    [ -f "${from_dir}/SHA256SUMS" ] || {
        echo "install.sh: ${from_dir}/SHA256SUMS is missing — refusing to install unverified artifacts" >&2
        exit 1
    }
    [ -f "${from_dir}/${artifact}" ] || {
        echo "install.sh: ${from_dir}/${artifact} is missing" >&2
        exit 1
    }
    cp "${from_dir}/SHA256SUMS" "$work_dir/SHA256SUMS"
    cp "${from_dir}/${artifact}" "$work_dir/${artifact}"
else
    if [ "$version" = latest ]; then
        base_url="https://github.com/${repo}/releases/latest/download"
    else
        base_url="https://github.com/${repo}/releases/download/${version}"
    fi
    fetch() {
        if command -v curl >/dev/null 2>&1; then
            curl -fSL --retry 3 -o "$2" "$1"
        elif command -v wget >/dev/null 2>&1; then
            wget -q -O "$2" "$1"
        else
            echo "install.sh: need curl or wget to download releases" >&2
            exit 1
        fi
    }
    fetch "${base_url}/SHA256SUMS" "${work_dir}/SHA256SUMS"
    fetch "${base_url}/${artifact}" "${work_dir}/${artifact}"
fi

# The A3 gate: the artifact's own digest must match the SHA256SUMS entry.
digest() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        echo "install.sh: need sha256sum or shasum to verify checksums" >&2
        exit 1
    fi
}

expected=$(awk -v a="$artifact" '$2 == a { print $1; exit }' "${work_dir}/SHA256SUMS")
if [ -z "$expected" ]; then
    echo "install.sh: SHA256SUMS has no entry for ${artifact} — refusing to install" >&2
    exit 1
fi
actual=$(digest "${work_dir}/${artifact}")
if [ "$actual" != "$expected" ]; then
    echo "install.sh: checksum mismatch for ${artifact}: expected ${expected}, got ${actual} — refusing to install the tampered artifact" >&2
    exit 1
fi

mkdir -p "$destination"
cp "${work_dir}/${artifact}" "${destination}/hobereau"
chmod 755 "${destination}/hobereau"
echo "installed ${artifact} (sha256 ${actual}) to ${destination}/hobereau"
