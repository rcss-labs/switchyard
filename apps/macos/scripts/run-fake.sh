#!/usr/bin/env bash
# Runs the fake Core and the app against it, without Touch ID or notification prompts.
# usage: scripts/run-fake.sh [path/to/Switchyard.app]   (default: build/Switchyard.app)
set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  sed -n '2,3p' "$0" | sed 's/^# //'; exit 0
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
app="${1:-$root/build/Switchyard.app}"
socket="${SWITCHYARD_SOCKET:-/tmp/switchyard-fake-$$.sock}"
core="$root/.build/debug/FakeCore"

[[ -x "$core" ]] || { echo "build FakeCore first: swift build" >&2; exit 1; }
[[ -d "$app" ]] || { echo "app not found at $app; run make app" >&2; exit 1; }

"$core" --socket "$socket" &
core_pid=$!
trap 'kill "$core_pid" 2>/dev/null || true; rm -f "$socket"' EXIT
sleep 1

SWITCHYARD_SOCKET="$socket" SWITCHYARD_YARD="$root/fake/yard" \
SWITCHYARD_NO_AUTH=1 SWITCHYARD_NO_NOTIFICATIONS=1 \
  "$app/Contents/MacOS/Switchyard"
