#!/usr/bin/env bash
#
# Builds and install-tests the .deb in containers. Works on macOS and Linux.

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: build-deb-container.sh [--version X.Y.Z] [--arch amd64|arm64] [--output DIR]

Writes switchyard_<version>_<arch>.deb to DIR (default: <repo>/target/deb).
--arch defaults to this machine; another architecture is emulated and slow.

Exit codes: 0 success, 1 build or install test failure, 2 usage error
USAGE
}

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
output_dir="$repo_root/target/deb" version='' arch=''
while [[ $# -gt 0 ]]; do
    case "$1" in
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

toolchain="switchyard-kde-toolchain:$arch"
docker build --platform "linux/$arch" --target toolchain --tag "$toolchain" \
    --file "$repo_root/apps/kde/Dockerfile.build" "$repo_root"
docker build --platform "linux/$arch" --target artifact \
    --build-arg "KDE_TOOLCHAIN=$toolchain" --build-arg "VERSION=$version" \
    --file "$repo_root/packaging/linux/Dockerfile.deb" --output "$output_dir" "$repo_root"
ls -l "$output_dir"
