#!/usr/bin/env bash
# Run a command inside the pinned build image with the repo mounted. Only touches the container it starts (--rm).
# usage: apps/kde/scripts/in-container.sh <command...>
set -euo pipefail
if [ $# -eq 0 ]; then echo "usage: $0 <command...>" >&2; exit 2; fi
root="$(cd "$(dirname "$0")/../../.." && pwd)"
docker run --rm -v "$root":/src -w /src/apps/kde \
  -e QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}" -e BUILD_DIR="${BUILD_DIR:-/src/apps/kde/.build}" \
  switchyard-kde-build "$@"
