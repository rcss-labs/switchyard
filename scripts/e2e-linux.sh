#!/usr/bin/env bash
# Builds and runs scripts/e2e.sh in a Debian container (Rust, git, tmux, python3).
set -euo pipefail
case "${1:-}" in
  -h|--help) echo "usage: scripts/e2e-linux.sh   (needs docker)"; exit 0 ;;
  "") ;;
  *) echo "usage: scripts/e2e-linux.sh" >&2; exit 64 ;;
esac
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
image="switchyard-e2e-linux:local"
docker build -q -f "$repo_root/scripts/e2e-linux.Dockerfile" -t "$image" "$repo_root" >/dev/null
docker run --rm "$image"
