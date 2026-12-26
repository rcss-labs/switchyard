#!/bin/sh
# Stands in for the app: writes what it was started with, atomically, to $FAKE_SWITCHYARD_OUT.
# With FAKE_SWITCHYARD_STAY it keeps running (same process) for that many seconds.
set -eu
{
    echo "#args=$#"
    echo "#pid=$$"
    /usr/bin/env
} > "$FAKE_SWITCHYARD_OUT.tmp"
/bin/mv "$FAKE_SWITCHYARD_OUT.tmp" "$FAKE_SWITCHYARD_OUT"
if [ -n "${FAKE_SWITCHYARD_STAY:-}" ]; then
    exec /bin/sleep "$FAKE_SWITCHYARD_STAY"
fi
