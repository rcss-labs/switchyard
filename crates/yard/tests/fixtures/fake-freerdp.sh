#!/bin/sh
# Stands in for FreeRDP (and for the desktop's own programs) in tests/rdp.rs. Called through a
# link in a folder of the test; what it got and what it answers are files beside that link.
if [ "$1" = /version ]; then
    [ -f "$0.slow-version" ] && exec sleep 30
    cat "$0.version" 2>/dev/null || echo "This is FreeRDP version 3.15.0 (n/a)"
    exit 0
fi
printf '%s\n' "$@" >"$0.args"
echo "$*" >>"$0.runs"
echo $$ >"$0.pid"
env >"$0.env"
cat >"$0.stdin"
cat "$0.stdin" >>"$0.stdins"
# a try of the login alone has an end of its own
case " $* " in
*" +auth-only "*) [ -f "$0.auth-exit" ] && exit "$(cat "$0.auth-exit")" ;;
esac
# for the desktop's own: a copy of the file it was given, as it was then
for last; do :; done
[ -f "$last" ] && cp -p "$last" "$0.file"
# what it prints, and how long it runs
cat "$0.out" 2>/dev/null
[ -f "$0.sleep" ] && sleep "$(cat "$0.sleep")"
if [ -f "$0.late" ]; then
    cat "$0.late"
    sleep 1
fi
# still here, and able to write, after whoever started it is gone
# (a closed pipe would end this shell here; a closed terminal only fails the write)
if [ -f "$0.sleep" ]; then
    echo "still here" 2>/dev/null
    echo done >"$0.done"
fi
exit "$(cat "$0.exit" 2>/dev/null || echo 0)"
