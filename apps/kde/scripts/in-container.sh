#!/usr/bin/env bash
# Run a command inside the pinned build image with the repo mounted. Only touches the containers it starts (--rm).
# The build tree lives in a named volume, not the bind mount: Docker on macOS mounts a case-insensitive
# filesystem, where the QML module directory `Switchyard` collides with the executable `switchyard`.
# usage: apps/kde/scripts/in-container.sh <command...>
set -euo pipefail
if [ $# -eq 0 ]; then echo "usage: $0 <command...>" >&2; exit 2; fi
root="$(cd "$(dirname "$0")/../../.." && pwd)"
image="${SY_BUILD_IMAGE:-switchyard-kde-build}"
volume="${SY_BUILD_VOLUME:-switchyard-kde-build-cache}"
docker volume create "$volume" >/dev/null
docker run --rm -u root -v "$volume":/build "$image" chown builder:builder /build
# SY_DOCKER_ARGS: extra docker run arguments (the e2e script mounts the real Core binaries this way).
# shellcheck disable=SC2086
docker run --rm ${SY_DOCKER_ARGS:-} -v "$root":/src -v "$volume":/build -w /src/apps/kde \
  -e QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}" -e SY_SCREENSHOT_DIR="${SY_SCREENSHOT_DIR:-}" -e BUILD_DIR="${BUILD_DIR:-/build/main}" \
  "$image" "$@"
