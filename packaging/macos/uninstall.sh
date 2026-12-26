#!/usr/bin/env bash
#
# Removes what Switchyard.pkg installed. Settings, agents, logs and worktrees are kept.

set -euo pipefail

readonly LABEL=com.rcsslabs.switchyard.core
readonly YARD=/Applications/Switchyard.app/Contents/Helpers/yard
readonly LINK=/usr/local/bin/yard
readonly APP=/Applications/Switchyard.app

usage() {
    cat <<'USAGE'
Usage: uninstall.sh [--dry-run] [--help]

Removes Switchyard.app, its login service, the yard link and the names it put
into your Spotlight index. Asks for your password through sudo. Your data is kept.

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
# Only the app can take its items out of your Spotlight index, so this comes before it is removed, and as
# you, not through sudo. An app without the address scheme does not know the option and would open.
if grep -q '<string>switchyard</string>' "$APP/Contents/Info.plist" 2>/dev/null; then
    if pgrep -U "$(id -u)" -x Switchyard >/dev/null 2>&1; then
        echo "uninstall.sh: Switchyard is still open; quit it, or it may put names back into Spotlight" >&2
    fi
    if ! run "$APP/Contents/MacOS/Switchyard" --clear-search-index; then
        echo "uninstall.sh: could not clear the search index; names of agents may stay in Spotlight" >&2
    fi
fi
if [[ "$(readlink "$LINK" || true)" == "$YARD" ]]; then run sudo rm -f "$LINK"; fi
run sudo rm -f "/Library/LaunchAgents/$LABEL.plist"
run sudo rm -rf "$APP"
if pkgutil --pkg-info com.rcsslabs.switchyard.pkg >/dev/null 2>&1; then
    run sudo pkgutil --forget com.rcsslabs.switchyard.pkg
fi
echo "Kept: ~/Library/Application Support/Switchyard, ~/Library/Logs/Switchyard, ~/switchyard and your worktrees."
