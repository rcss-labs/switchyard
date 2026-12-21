#!/usr/bin/env bash
# Runs a command inside the toolchain image with the source mounted and a cargo cache volume.
# usage: scripts/dev-run.sh CMD [ARGS...]   (run from the repository root)
set -euo pipefail
if [ $# -eq 0 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  echo "usage: $0 CMD [ARGS...]   (from the repository root; builds in volume switchyard-gnome-cache)"
  exit 2
fi
exec docker run --rm \
  -v "$PWD":/src -w /src/apps/gnome \
  -v switchyard-gnome-cache:/cache \
  -e CARGO_TARGET_DIR=/cache/target -e CARGO_HOME=/cache/cargo \
  switchyard-gnome-build "$@"
