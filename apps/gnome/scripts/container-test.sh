#!/usr/bin/env bash
# The gate for apps/gnome: formatting, clippy with warnings denied, then the tests.
# Runs inside the toolchain image; CARGO_TARGET_DIR may point at a cache volume.
set -euo pipefail

usage() { echo "usage: $0   (run from apps/gnome inside the build image)"; }
case "${1:-}" in -h|--help) usage; exit 0 ;; esac

cd "$(dirname "$0")/.."
# Nobody debugs these builds, and they are much faster without debug information.
export CARGO_PROFILE_DEV_DEBUG=0
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
