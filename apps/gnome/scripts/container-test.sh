#!/usr/bin/env bash
# The gate for apps/gnome: formatting, clippy with warnings denied, then the tests.
# Runs inside the toolchain image; CARGO_TARGET_DIR may point at a cache volume.
set -euo pipefail

usage() {
    echo "usage: $0 [--critical]   (run from apps/gnome inside the build image)"
    echo "  --critical  only what every pull request has to pass: no tests in a real window"
}
critical=false
case "${1:-}" in
    "") ;;
    --critical) critical=true ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

cd "$(dirname "$0")/.."
# Nobody debugs these builds, and they are much faster without debug information.
export CARGO_PROFILE_DEV_DEBUG=0
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
if $critical; then
    # Forms and the talk with Core. Clippy above has checked that the app compiles.
    cargo test -p switchyard-app-core
    exit 0
fi
# One test runs the real `yard run` in a real terminal against the fake Core.
yard_target="${CARGO_TARGET_DIR:-$PWD/target}-yard"
(cd ../.. && CARGO_TARGET_DIR="$yard_target" cargo build -q -p yard)
export SWITCHYARD_YARD="$yard_target/debug/yard"
# The app's terminal tests use a real VTE and real windows, so they need a display. A virtual one is enough.
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
# The test of the windows runs for about ten minutes, mostly waiting. A wait that hangs fails by itself
# after two minutes and says what it waited for, so a limit around this is only for an endless loop: 15 minutes, not less.
xvfb-run -a -s "-screen 0 1280x800x24" cargo test --workspace
