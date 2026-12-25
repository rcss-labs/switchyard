#!/usr/bin/env bash
# Pictures of the connector and AWS cards, the form and the Inbox rows, light and dark, against the fake Core.
# usage: scripts/shoot-connectors.sh OUTPUT_FOLDER
# Needs `swift build` first. No window takes the keyboard, and nothing of an installed Switchyard is touched.
set -euo pipefail

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" || $# -ne 1 ]]; then
    sed -n '2,4p' "$0" | sed 's/^# //'
    [[ $# -eq 1 ]] && exit 0
    exit 2
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"
[[ -x "$root/.build/debug/Switchyard" && -x "$root/.build/debug/FakeCore" ]] || { echo "build first: swift build" >&2; exit 1; }

socket="/tmp/switchyard-shoot-$$.sock"
"$root/.build/debug/FakeCore" --socket "$socket" &
core_pid=$!
trap 'kill "$core_pid" 2>/dev/null || true; rm -f "$socket"' EXIT
sleep 1

for look in light dark; do
    mkdir -p "$out/$look"
    SWITCHYARD_SOCKET="$socket" SWITCHYARD_YARD="$root/fake/yard" SWITCHYARD_BACKGROUND=1 \
        SWITCHYARD_NO_NOTIFICATIONS=1 SWITCHYARD_DEFAULTS_SUITE=com.rcsslabs.switchyard.shoot \
        SWITCHYARD_SCENARIO=connectors SWITCHYARD_SNAPSHOT_DIR="$out/$look" \
        SWITCHYARD_SNAPSHOT_DARK="$([[ $look == dark ]] && echo 1 || echo 0)" \
        "$root/.build/debug/Switchyard" >"$out/$look.log" 2>&1
done
