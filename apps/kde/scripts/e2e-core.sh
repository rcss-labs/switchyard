#!/usr/bin/env bash
# Runs the KDE app against the REAL switchyard-core, not the fake one: builds Core and yard (Rust, in a container),
# starts Core (direct terminal on) with a temporary HOME, data dir and socket and scripts/fake-agent.sh as the agent, then
# runs tests/tst_e2e_direct.cpp in the app's build container: agents start in real Konsole parts through the real
# `yard run`, typing, approvals, the diff, quit and reopen, an app crash, a killed Core. Nothing touches your real HOME,
# keychain or agents.
#
# usage: apps/kde/scripts/e2e-core.sh [--skip-core-build]     (needs docker)
set -euo pipefail

usage() { echo "usage: $0 [--skip-core-build]"; echo "Needs docker. Binaries are cached in /tmp/sy-core-bin and docker volumes sy-core-target, sy-cargo-home."; }
build=1
case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  --skip-core-build) build=0 ;;
  "") ;;
  *) usage >&2; exit 64 ;;
esac

root="$(cd "$(dirname "$0")/../../.." && pwd)"
bin_dir="${SY_CORE_BIN:-/tmp/sy-core-bin}"
mkdir -p "$bin_dir"

if [[ $build -eq 1 ]]; then
  docker volume create sy-core-target >/dev/null
  docker volume create sy-cargo-home >/dev/null
  # Same toolchain as scripts/e2e-linux.Dockerfile.
  docker run --rm -u root -v "$root":/work:ro -v sy-core-target:/target -v sy-cargo-home:/usr/local/cargo/registry \
    -v "$bin_dir":/out -w /work -e CARGO_TARGET_DIR=/target rust:1.94-bookworm \
    bash -c 'cargo build -q -p switchyard-core -p yard && cp /target/debug/switchyard-core /target/debug/yard /out/'
fi
[[ -x "$bin_dir/switchyard-core" && -x "$bin_dir/yard" ]] || { echo "no Core binaries in $bin_dir" >&2; exit 1; }

SY_DOCKER_ARGS="-v $bin_dir:/core-bin:ro" "$root/apps/kde/scripts/in-container.sh" bash scripts/e2e-direct-inner.sh
