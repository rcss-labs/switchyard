#!/usr/bin/env bash
#
# Removes what Switchyard.pkg installed. Settings, agents, logs and worktrees are kept.

set -euo pipefail

readonly LABEL=com.rcsslabs.switchyard.core
readonly YARD=/Applications/Switchyard.app/Contents/Helpers/yard
readonly LINK=/usr/local/bin/yard

usage() {
    cat <<'USAGE'
Usage: uninstall.sh [--dry-run] [--help]

Removes Switchyard.app, its login service and the yard link. Asks for your
password through sudo. Your data is kept.

Exit codes: 0 success, 1 failure, 2 usage error
USAGE
}

dry_run=0
case "${1:-}" in
    "") ;;
    --dry-run) dry_run=1 ;;
    --help | -h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

run() {
    if [[ $dry_run -eq 1 ]]; then printf '[dry-run] %s\n' "$*"; else "$@"; fi
}

if [[ $EUID -eq 0 ]]; then
    echo "uninstall.sh: run as your own user; it calls sudo itself" >&2
    exit 1
fi

if launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; then
    run launchctl bootout "gui/$(id -u)/$LABEL"
fi
if [[ "$(readlink "$LINK" || true)" == "$YARD" ]]; then run sudo rm -f "$LINK"; fi
run sudo rm -f "/Library/LaunchAgents/$LABEL.plist"
run sudo rm -rf /Applications/Switchyard.app
if pkgutil --pkg-info com.rcsslabs.switchyard.pkg >/dev/null 2>&1; then
    run sudo pkgutil --forget com.rcsslabs.switchyard.pkg
fi
echo "Kept: ~/Library/Application Support/Switchyard, ~/Library/Logs/Switchyard, ~/switchyard and your worktrees."
