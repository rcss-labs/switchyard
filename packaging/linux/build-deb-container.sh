#!/usr/bin/env bash
#
# Builds and install-tests the .deb in containers. Works on macOS and Linux.

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: build-deb-container.sh --desktop gnome|kde [--version X.Y.Z] [--arch amd64|arm64]
                              [--output DIR]

Writes switchyard-<desktop>_<version>_<arch>.deb to DIR (default: <repo>/target/deb).
gnome is for Ubuntu 24.04+ and Debian 13+, kde for Kubuntu 26.04+.
SWITCHYARD_UPDATE_URL and SWITCHYARD_UPDATE_PUBLIC_KEY, if set, replace the built-in place and key
for updates (tests and forks).
--arch defaults to this machine; another architecture is emulated and slow.

Exit codes: 0 success, 1 build or install test failure, 2 usage error
USAGE
}

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
output_dir="$repo_root/target/deb" desktop='' version='' arch=''
while [[ $# -gt 0 ]]; do
    case "$1" in
        --desktop) desktop="${2:?--desktop needs a value}"; shift 2 ;;
        --version) version="${2:?--version needs a value}"; shift 2 ;;
        --arch) arch="${2:?--arch needs a value}"; shift 2 ;;
        --output) output_dir="${2:?--output needs a value}"; shift 2 ;;
        --help | -h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
if [[ -z $arch ]]; then
    case "$(uname -m)" in
        arm64 | aarch64) arch=arm64 ;;
        *) arch=amd64 ;;
    esac
fi
if [[ $arch != amd64 && $arch != arm64 ]]; then usage >&2; exit 2; fi

if [[ $desktop != gnome && $desktop != kde ]]; then usage >&2; exit 2; fi

toolchain="switchyard-$desktop-toolchain:$arch"
docker build --platform "linux/$arch" --target toolchain --tag "$toolchain" \
    --file "$repo_root/apps/$desktop/Dockerfile.build" "$repo_root"
docker build --platform "linux/$arch" --target "artifact-$desktop" \
    --build-arg "TOOLCHAIN=$toolchain" --build-arg "VERSION=$version" \
    ${SWITCHYARD_UPDATE_URL:+--build-arg SWITCHYARD_UPDATE_URL} \
    ${SWITCHYARD_UPDATE_PUBLIC_KEY:+--build-arg SWITCHYARD_UPDATE_PUBLIC_KEY} \
    --file "$repo_root/packaging/linux/Dockerfile.deb" --output "$output_dir" "$repo_root"
ls -l "$output_dir"
