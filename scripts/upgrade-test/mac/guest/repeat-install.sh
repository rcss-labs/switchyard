#!/usr/bin/env bash
# repeat-install.sh PKG N [GAP]: installs PKG over itself N times the way the update helper does
# (installer, empty environment), with a client subscribed to Core's events, GAP seconds (default 1)
# apart; after each one Core must answer within 30 s from a job that launchd has loaded.
set -euo pipefail
pkg=${1:?usage: repeat-install.sh PKG N [GAP]} n=${2:?} gap=${3:-1}
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bad=0
for i in $(seq 1 "$n"); do
    python3 - <<'PY' &
import json, os, socket, time
s = socket.socket(socket.AF_UNIX); s.connect(os.path.expanduser("~/Library/Application Support/Switchyard/core.sock"))
s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": "events.subscribe", "params": {}}) + "\n").encode())
time.sleep(25)
PY
    holder=$!
    sleep "$gap"
    sudo env -i /usr/sbin/installer -pkg "$pkg" -target / >/dev/null
    ok=no
    for _ in $(seq 1 30); do
        if python3 "$here/rpc.py" system.ping >/dev/null 2>&1 &&
            launchctl print "gui/$(id -u)/com.rcsslabs.switchyard.core" >/dev/null 2>&1; then ok=yes; break; fi
        sleep 1
    done
    kill "$holder" 2>/dev/null || true
    wait "$holder" 2>/dev/null || true
    echo "install $i: Core answers from launchd: $ok"
    [[ $ok == yes ]] || bad=$((bad + 1))
done
echo "failed: $bad of $n"
exit $((bad > 0))
