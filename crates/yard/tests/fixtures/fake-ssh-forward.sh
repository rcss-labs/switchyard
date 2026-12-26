#!/bin/sh
# Stands in for `ssh -W` in tests/query_tls.rs. It writes down what it was given beside the
# socket of Core, runs the LocalCommand when told the login worked, and then is the other end of
# the tunnel: what comes on stdin goes back on stdout.
if [ "$1" = "-V" ]; then
    echo "OpenSSH_9.6p1, OpenSSL 3.0.13" >&2
    exit 0
fi

dir=$(dirname "$SWITCHYARD_SOCKET")
printf '%s\0' "$@" >"$dir/args"
env >"$dir/env"
echo $$ >"$dir/pid"

local=
for arg in "$@"; do
    case $arg in
        LocalCommand=*) local=${arg#LocalCommand=} ;;
    esac
done

# As `ssh -W` does: the shell of the LocalCommand has the stdin and stdout of the tunnel.
if [ -f "$dir/logs-in" ]; then
    "$SHELL" -c "$(printf '%s' "$local" | sed 's|%%|%|g')"
fi

[ -f "$dir/behave" ] && . "$dir/behave"
exec cat
