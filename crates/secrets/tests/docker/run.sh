#!/usr/bin/env bash
# Repeatable real-store test for the Linux secret stores. Needs only Docker.
# Usage: crates/secrets/tests/docker/run.sh
set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  sed -n '2,3p' "$0"
  exit 0
fi
command -v docker >/dev/null || { echo "docker not found" >&2; exit 2; }

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"
tag="switchyard-secrets-real-store:local"

# Tracked and untracked (non-ignored) files only, so target/ is not sent as context.
git ls-files -z -co --exclude-standard | tar --null -T - -cf - \
  | docker build -t "$tag" -f crates/secrets/tests/docker/Dockerfile -
docker run --rm "$tag"
