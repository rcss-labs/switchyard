#!/bin/sh
# Stands in for FreeRDP (and for the desktop's own programs) in tests/rdp.rs. Called through a
# link in a folder of the test; what it got and what it answers are files beside that link.
if [ "$1" = /version ]; then
    cat "$0.version" 2>/dev/null || echo "This is FreeRDP version 3.15.0 (n/a)"
    exit 0
fi
printf '%s\n' "$@" >"$0.args"
env >"$0.env"
cat >"$0.stdin"
# for the desktop's own: a copy of the file it was given, as it was then
for last; do :; done
[ -f "$last" ] && cp -p "$last" "$0.file"
# what it prints, and how long it runs
cat "$0.out" 2>/dev/null
[ -f "$0.sleep" ] && sleep "$(cat "$0.sleep")"
exit "$(cat "$0.exit" 2>/dev/null || echo 0)"
